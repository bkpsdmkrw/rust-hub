mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use hub::actions::connection_test::{
    MockTlsVerifier, test_integration_connection_with_deps,
};
use hub::actions::credentials::{rotate_credential, store_credential};
use hub::crypto::CredentialBox;
use hub::integrations::{
    AdapterContext, AdapterError, AdapterRegistry, CanonicalRecord, ConnectionStage, Cursor,
    GenericRestAdapter, IntegrationAdapter, SecretBag, SiAsnAdapter, TteAdapter,
};
use hub::integrations::custom::sim_asn::default_employee_field_mappings;
use hub::models::credential;
use hub::models::field_mapping;
use hub::models::integration::{self, Integration, NewIntegration};
use hub::models::integration_endpoint::{self, IntegrationEndpoint, NewIntegrationEndpoint};
use hub::models::integration_log;
use hub::security::ssrf::{
    MockDnsResolver, SsrfError, SsrfPolicy, is_forbidden_ip, validate_outgoing_url,
};
use laravel::Application;
use laravel::http::client::{self, Client, Request};
use laravel::testing::InteractsWithDatabase;
use serde_json::json;
use uuid::Uuid;

#[laravel::test]
async fn ssrf_guard_rejects_at_least_12_forbidden_ips_and_schemes() {
    let resolver = MockDnsResolver::new();
    resolver.insert_host(
        "rebind-private.example.com",
        vec![IpAddr::V4(Ipv4Addr::new(10, 10, 10, 10))],
    );
    resolver.insert_host(
        "rebind-metadata.example.com",
        vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))],
    );
    resolver.insert_host(
        "rebind-v6-mapped.example.com",
        vec![IpAddr::V6("::ffff:192.168.1.50".parse::<Ipv6Addr>().unwrap())],
    );

    let strict = SsrfPolicy::strict();

    // 1. Minimal 12 alamat IP terlarang (total 18 kasus) + URL skema/rebinding terlarang.
    let forbidden_urls = [
        "https://10.0.0.1/api",
        "https://10.255.255.254/api",
        "https://172.16.0.1/api",
        "https://172.31.255.254/api",
        "https://192.168.1.10/api",
        "https://127.0.0.1/api",
        "https://127.0.1.1/api",
        "https://169.254.169.254/latest/meta-data/",
        "https://100.64.0.1/api",
        "https://0.0.0.0/api",
        "https://224.0.0.1/api",
        "https://[::1]/api",
        "https://[fc00::1]/api",
        "https://[fd12:3456::1]/api",
        "https://[fe80::1]/api",
        "https://[::ffff:127.0.0.1]/api",
        "https://[::ffff:169.254.169.254]/api",
        "https://[ff02::1]/api",
        "https://rebind-private.example.com/api",
        "https://rebind-metadata.example.com/api",
        "https://rebind-v6-mapped.example.com/api",
        "http://api.sim-asn.bkpsdm.karawangkab.go.id/api",
        "http://localhost:8080/api",
        "https://user:secret@api.example.com/api",
        "ftp://api.example.com/file",
        "https://source.bkpsdm.test/api",
    ];

    for url in forbidden_urls {
        let err = validate_outgoing_url(url, &resolver, &strict)
            .await
            .expect_err(&format!("URL terlarang `{url}` wajib ditolak"));
        assert!(
            !err.safe_message().contains("169.254") && !err.safe_message().contains("10.10.10.10"),
            "pesan SSRF tidak boleh membocorkan IP internal: {}",
            err.safe_message()
        );
    }

    assert!(is_forbidden_ip(IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254))));
    assert!(!is_forbidden_ip(IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1))));
    assert!(!is_forbidden_ip(IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1))));

    // Mode local-dev eksplisit mengizinkan http://localhost & http://127.0.0.1 saja.
    let local_dev = SsrfPolicy::strict().with_local_dev(true);
    assert!(
        validate_outgoing_url("http://127.0.0.1:8080/api", &resolver, &local_dev)
            .await
            .is_ok()
    );
    assert!(
        validate_outgoing_url("https://169.254.169.254/latest", &resolver, &local_dev)
            .await
            .is_err()
    );

    // Opsi kompatibilitas .test untuk http::client::fake.
    let test_mode = SsrfPolicy::strict().with_test_domains(true);
    let test_target = validate_outgoing_url("https://source.bkpsdm.test/api", &resolver, &test_mode)
        .await
        .expect("domain .test diizinkan bila allow_test_domains=true");
    assert!(test_target.used_test_domain);
}

#[laravel::test]
async fn ssrf_guard_accepts_at_least_6_valid_public_urls() {
    let resolver = MockDnsResolver::new();
    resolver.insert_host(
        "api.sim-asn.bkpsdm.karawangkab.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(103, 10, 10, 10))],
    );
    resolver.insert_host(
        "siasn-instansi.bkn.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(103, 20, 20, 20))],
    );
    resolver.insert_host(
        "esign.karawangkab.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(202, 50, 50, 50))],
    );
    resolver.insert_host(
        "api.example.com",
        vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
    );
    resolver.insert_host(
        "ipv6.example.org",
        vec![IpAddr::V6(
            "2606:2800:220:1:248:1893:25c8:1946"
                .parse::<Ipv6Addr>()
                .unwrap(),
        )],
    );
    resolver.insert_host(
        "edge.partner.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(172, 32, 0, 5))],
    );

    let strict = SsrfPolicy::strict();
    let valid_urls = [
        "https://api.sim-asn.bkpsdm.karawangkab.go.id",
        "https://siasn-instansi.bkn.go.id/apisiasn/1.0",
        "https://esign.karawangkab.go.id/api/v1/sign",
        "https://api.example.com:8443/v1/employees",
        "https://ipv6.example.org/data",
        "https://edge.partner.go.id/sync",
        "https://100.128.0.1/public-endpoint",
    ];

    for url in valid_urls {
        let validated = validate_outgoing_url(url, &resolver, &strict)
            .await
            .unwrap_or_else(|err| panic!("URL publik `{url}` harus diterima: {err}"));
        assert!(!validated.pinned_addrs.is_empty());
        let _pinned_client = validated.build_pinned_client(&strict);
    }

    // Pastikan `Err` resolusi DNS terdeteksi bersih.
    resolver.insert_failure("missing.example.id", "NXDOMAIN");
    let nx = validate_outgoing_url("https://missing.example.id", &resolver, &strict)
        .await
        .unwrap_err();
    assert!(matches!(nx, SsrfError::DnsResolutionFailed(_)));
}

async fn seed_sim_asn_draft(
    code: &str,
    base_url: &str,
) -> laravel::Result<(Integration, IntegrationEndpoint)> {
    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: code.to_owned(),
        name: format!("SIM-ASN {code}"),
        category: "directory".to_owned(),
        base_url: Some(base_url.to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "draft".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({
            "client_id": "hub-simasn-client",
            "token_path": "/oauth/token",
            "scope": "*",
            "page_size": 100
        }),
    })
    .await?;

    let ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/pegawai".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for mapping in default_employee_field_mappings(ep.id) {
        field_mapping::insert(&mapping).await?;
    }

    let crypto_box = CredentialBox::from_config().unwrap();
    store_credential(&crypto_box, integ.id, "client_secret", "rahasia-uji-koneksi", None)
        .await
        .unwrap();

    Ok((integ, ep))
}

#[laravel::test(app = common::app)]
async fn four_stage_connection_test_transitions_to_active_only_when_all_pass(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let registry = app.resolve::<AdapterRegistry>().await;
    let crypto_box = CredentialBox::from_config()?;

    let resolver = MockDnsResolver::new();
    resolver.insert_host(
        "api.sim-asn.bkpsdm.karawangkab.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(103, 10, 10, 10))],
    );
    resolver.insert_host(
        "evil-internal.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))],
    );

    // 1. Gagal di tahap DNS (SSRF) -> tetap draft, tidak membocorkan IP internal.
    let (ssrf_int, _) = seed_sim_asn_draft("sim-ssrf", "https://evil-internal.go.id").await?;
    let ssrf_out = test_integration_connection_with_deps(
        ssrf_int.clone(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("ok"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-ssrf".to_owned()),
    )
    .await
    .unwrap();
    assert!(!ssrf_out.ok);
    assert_eq!(ssrf_out.status, "draft");
    assert_eq!(ssrf_out.stages.len(), 1);
    assert_eq!(ssrf_out.stages[0].stage, ConnectionStage::Dns);
    assert!(!ssrf_out.stages[0].ok);
    assert!(!ssrf_out.stages[0].detail.contains("169.254.169.254"));

    // 2. Gagal di tahap TLS -> tetap draft.
    let (tls_fail_int, _) =
        seed_sim_asn_draft("sim-tls-fail", "https://api.sim-asn.bkpsdm.karawangkab.go.id")
            .await?;
    let tls_out = test_integration_connection_with_deps(
        tls_fail_int.clone(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::fail("sertifikat TLS kedaluwarsa"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-tls-fail".to_owned()),
    )
    .await
    .unwrap();
    assert!(!tls_out.ok);
    assert_eq!(tls_out.status, "draft");
    assert_eq!(tls_out.stages.len(), 2);
    assert!(tls_out.stages[0].ok);
    assert!(!tls_out.stages[1].ok);

    // 3. Gagal di tahap Auth (HTTP 401) -> tetap draft.
    let _fake_auth_fail = client::fake()
        .prevent_stray_requests()
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
            |_: &Request| client::response().status(401),
        );
    let auth_out = test_integration_connection_with_deps(
        tls_fail_int.clone(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 valid"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-auth-fail".to_owned()),
    )
    .await
    .unwrap();
    assert!(!auth_out.ok);
    assert_eq!(auth_out.status, "draft");
    assert_eq!(auth_out.stages.len(), 3);
    assert_eq!(auth_out.stages[2].stage, ConnectionStage::Auth);
    assert!(!auth_out.stages[2].ok);
    drop(_fake_auth_fail);

    // 4. Ke-4 tahap lulus -> status berubah menjadi `active` dan 4 log tersimpan di `integration_logs`.
    let _fake_ok = client::fake()
        .prevent_stray_requests()
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
            |_: &Request| {
                client::response().json(json!({
                    "access_token": "tok-sukses-4-tahap",
                    "expires_in": 3600
                }))
            },
        )
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/api/pegawai*",
            |_: &Request| client::response().json(json!({ "data": [] })),
        );

    let pass_out = test_integration_connection_with_deps(
        tls_fail_int.clone(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 valid"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-pass-4".to_owned()),
    )
    .await
    .unwrap();

    assert!(pass_out.ok);
    assert_eq!(pass_out.status, "active");
    assert_eq!(pass_out.stages.len(), 4);
    assert_eq!(pass_out.stages[0].stage, ConnectionStage::Dns);
    assert_eq!(pass_out.stages[1].stage, ConnectionStage::Tls);
    assert_eq!(pass_out.stages[2].stage, ConnectionStage::Auth);
    assert_eq!(pass_out.stages[3].stage, ConnectionStage::Sample);
    assert!(pass_out.stages.iter().all(|s| s.ok));

    let logs = integration_log::list_by_integration(tls_fail_int.id, 50).await?;
    let phases: Vec<&str> = logs
        .iter()
        .filter(|l| l.correlation_id.as_deref() == Some("corr-pass-4"))
        .map(|l| l.phase.as_str())
        .collect();
    assert!(phases.contains(&"connection_test.dns"));
    assert!(phases.contains(&"connection_test.tls"));
    assert!(phases.contains(&"connection_test.auth"));
    assert!(phases.contains(&"connection_test.sample"));
    let dumped_logs = serde_json::to_string(&logs)?;
    assert!(!dumped_logs.contains("rahasia-uji-koneksi"));
    assert!(!dumped_logs.contains("tok-sukses-4-tahap"));

    Ok(())
}

#[laravel::test(app = common::app)]
async fn si_asn_and_tte_adapters_work_via_registry(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let registry = app.resolve::<AdapterRegistry>().await;

    let si_asn = registry.get("si_asn").expect("adapter si_asn harus terdaftar");
    assert_eq!(si_asn.key(), SiAsnAdapter::KEY);

    let tte = registry.get("tte").expect("adapter tte harus terdaftar");
    assert_eq!(tte.key(), TteAdapter::KEY);

    let _fake = client::fake()
        .prevent_stray_requests()
        .with("https://siasn.example.go.id/oauth/token", |_: &Request| {
            client::response().json(json!({ "access_token": "siasn-tok", "expires_in": 3600 }))
        })
        .with("https://siasn.example.go.id/api/pns*", |req: &Request| {
            if !req.has_header("authorization", "Bearer siasn-tok") {
                return client::response().status(401);
            }
            client::response().json(json!({
                "current_page": 1,
                "last_page": 1,
                "total": 1,
                "data": [{ "id": "pns-1", "nipBaru": "198001012005011001", "nama": "Rina" }]
            }))
        })
        .with("https://tte.example.go.id/api/v1/health", |_: &Request| {
            client::response().json(json!({ "status": "ok" }))
        })
        .with("https://tte.example.go.id/api/v1/sign", |req: &Request| {
            if req.data()["passphrase"] != "pass-rahasia" {
                return client::response().status(422);
            }
            client::response().json(json!({ "signed": true, "doc_id": "dok-1" }))
        });

    let si_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "si_asn".to_owned(),
        code: "si-asn-test".to_owned(),
        name: "SI-ASN BKN".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://siasn.example.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({}),
        config: json!({ "client_id": "hub-siasn", "token_path": "/oauth/token" }),
    })
    .await?;

    let si_ep = IntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: si_int.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/pns".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    };

    let mut si_secrets = SecretBag::new();
    si_secrets.insert("client_secret", "siasn-secret");

    let fetched = si_asn
        .fetch(AdapterContext {
            integration: si_int,
            secrets: si_secrets,
            endpoint: si_ep,
            params: json!({}),
            pagination: Some(Cursor::Page {
                page: 1,
                per_page: 10,
            }),
            http: Client::new(),
        })
        .await
        .unwrap();
    assert_eq!(fetched.records.len(), 1);
    assert_eq!(fetched.records[0].external_id.as_deref(), Some("pns-1"));
    assert!(fetched.exhausted);

    let tte_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "tte".to_owned(),
        code: "tte-test".to_owned(),
        name: "TTE Karawang".to_owned(),
        category: "signature".to_owned(),
        base_url: Some("https://tte.example.go.id".to_owned()),
        auth_type: "basic".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({}),
        config: json!({ "username": "hub-tte" }),
    })
    .await?;

    let tte_ep = IntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: tte_int.id,
        code: "sign".to_owned(),
        method: "POST".to_owned(),
        path: "/api/v1/sign".to_owned(),
        direction: "outbound".to_owned(),
        resource: Some("signatures".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    };

    let mut tte_secrets = SecretBag::new();
    tte_secrets.insert("password", "tte-pw");
    tte_secrets.insert("passphrase", "pass-rahasia");

    let tte_test = tte
        .test(&AdapterContext {
            integration: tte_int.clone(),
            secrets: tte_secrets.clone(),
            endpoint: tte_ep.clone(),
            params: json!({}),
            pagination: None,
            http: Client::new(),
        })
        .await;
    assert!(tte_test.ok);

    let pushed = tte
        .push(
            AdapterContext {
                integration: tte_int,
                secrets: tte_secrets,
                endpoint: tte_ep,
                params: json!({}),
                pagination: None,
                http: Client::new(),
            },
            vec![CanonicalRecord {
                resource: "signatures".to_owned(),
                external_id: "dok-1".to_owned(),
                payload: json!({ "nik": "3215010101800001" }),
            }],
        )
        .await
        .unwrap();
    assert_eq!(pushed.accepted, 1);
    assert_eq!(pushed.failed, 0);

    let fetch_err = tte
        .fetch(AdapterContext {
            integration: integration::find_by_code("tte-test").await?.unwrap(),
            secrets: SecretBag::new(),
            endpoint: IntegrationEndpoint {
                id: Uuid::now_v7(),
                integration_id: Uuid::now_v7(),
                code: "x".to_owned(),
                method: "GET".to_owned(),
                path: "/".to_owned(),
                direction: "inbound".to_owned(),
                resource: None,
                pagination: None,
                request_schema: None,
                response_schema: None,
            },
            params: json!({}),
            pagination: None,
            http: Client::new(),
        })
        .await
        .unwrap_err();
    assert!(matches!(fetch_err, AdapterError::UnsupportedOperation(_)));

    Ok(())
}

#[laravel::test(app = common::app)]
async fn missing_mappings_blocks_active_status_and_failed_rotation_rolls_back(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let registry = app.resolve::<AdapterRegistry>().await;
    let crypto_box = CredentialBox::from_config()?;

    let resolver = MockDnsResolver::new();
    resolver.insert_host(
        "api.sim-asn.bkpsdm.karawangkab.go.id",
        vec![IpAddr::V4(Ipv4Addr::new(103, 10, 10, 10))],
    );

    // 1. Seed integrasi SIM-ASN tanpa field_mappings sama sekali.
    let unmapped_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-unmapped".to_owned(),
        name: "SIM-ASN Unmapped".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.karawangkab.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "draft".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({
            "client_id": "hub-simasn-client",
            "token_path": "/oauth/token",
            "scope": "*",
            "page_size": 100
        }),
    })
    .await?;
    let ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: unmapped_int.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/pegawai".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;
    store_credential(&crypto_box, unmapped_int.id, "client_secret", "rahasia-lama", None)
        .await
        .unwrap();

    let _fake = client::fake()
        .prevent_stray_requests()
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
            |req: &Request| {
                let text = std::str::from_utf8(req.body()).unwrap_or("");
                if text.contains("rahasia-salah") {
                    client::response().status(401)
                } else {
                    client::response().json(json!({
                        "access_token": "tok-valid",
                        "expires_in": 3600
                    }))
                }
            },
        )
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/api/pegawai*",
            |_: &Request| {
                client::response().json(json!({
                    "current_page": 1,
                    "last_page": 1,
                    "data": [{ "id": "uuid-1", "nama": "Budi", "jenis": "pns" }]
                }))
            },
        );

    // Ke-4 tahap lulus, namun karena belum ada mapping wajib, status tertahan di `testing` (HUB-FR-42).
    let testing_out = test_integration_connection_with_deps(
        unmapped_int.clone(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 valid"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-unmapped".to_owned()),
    )
    .await
    .unwrap();
    assert!(testing_out.ok);
    assert_eq!(testing_out.status, "testing");

    // Setelah mapping lengkap, test koneksi mempromosikan ke `active`.
    for mapping in default_employee_field_mappings(ep.id) {
        field_mapping::insert(&mapping).await?;
    }
    let active_out = test_integration_connection_with_deps(
        integration::find_by_id(unmapped_int.id).await?.unwrap(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 valid"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-mapped".to_owned()),
    )
    .await
    .unwrap();
    assert!(active_out.ok);
    assert_eq!(active_out.status, "active");

    // 2. Rotasi ke secret salah -> uji koneksi gagal Auth -> otomatis rollback ke `rahasia-lama` (PRD §6.4).
    rotate_credential(&crypto_box, unmapped_int.id, "client_secret", "rahasia-salah", None)
        .await
        .unwrap();

    let fail_rot = test_integration_connection_with_deps(
        integration::find_by_id(unmapped_int.id).await?.unwrap(),
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 valid"),
        SsrfPolicy::strict(),
        Some(Client::new()),
        Some("corr-rot-fail".to_owned()),
    )
    .await
    .unwrap();
    assert!(!fail_rot.ok);

    let creds = credential::list_by_integration(unmapped_int.id).await?;
    let statuses: Vec<&str> = creds.iter().map(|c| c.status.as_str()).collect();
    assert!(statuses.contains(&"active"));
    assert!(statuses.contains(&"failed"));
    assert!(!statuses.contains(&"transition"));

    let restored_plain =
        hub::actions::credentials::open_active_credential(&crypto_box, unmapped_int.id, "client_secret")
            .await
            .unwrap();
    assert_eq!(restored_plain, "rahasia-lama");

    Ok(())
}

#[laravel::test(app = common::app)]
async fn zero_downtime_transition_fallback_works_during_adapter_fetch(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let crypto_box = CredentialBox::from_config()?;

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "rest-zd".to_owned(),
        name: "REST Zero Downtime".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://zd.bkpsdm.test".to_owned()),
        auth_type: "bearer".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000] }),
        config: json!({}),
    })
    .await?;
    let ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        code: "items.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/items".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    store_credential(&crypto_box, integ.id, "bearer_token", "token-transisi-lama", None)
        .await
        .unwrap();
    rotate_credential(&crypto_box, integ.id, "bearer_token", "token-baru-belum-aktif", None)
        .await
        .unwrap();

    let _fake = client::fake().prevent_stray_requests().with(
        "https://zd.bkpsdm.test/api/items*",
        |req: &Request| {
            let auth = req.header("authorization").unwrap_or("");
            if auth.contains("token-transisi-lama") {
                client::response().json(json!({
                    "data": [{ "id": "zd-1", "nama": "ASN Transisi" }]
                }))
            } else {
                client::response().status(401)
            }
        },
    );

    let secrets = hub::actions::credentials::load_secret_bag(&crypto_box, integ.id)
        .await
        .unwrap();
    assert_eq!(secrets.get_fallback("bearer_token"), Some("token-transisi-lama"));

    let adapter = GenericRestAdapter::new();
    let out = adapter
        .fetch(AdapterContext {
            integration: integ,
            secrets,
            endpoint: ep,
            params: json!({}),
            pagination: None,
            http: Client::new(),
        })
        .await
        .unwrap();
    assert_eq!(out.records.len(), 1);
    assert_eq!(out.records[0].external_id.as_deref(), Some("zd-1"));

    Ok(())
}
