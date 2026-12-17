mod common;

use hub::actions::applications::{
    IssueCredentialInput, RegisterApplicationInput, issue_credential, register_application,
};
use hub::actions::connection_test::{MockTlsVerifier, test_integration_connection_with_deps};
use hub::crypto::CredentialBox;
use hub::integrations::AdapterRegistry;
use hub::models::integration::{self, NewIntegration};
use hub::models::sync_job::{self, NewSyncJob};
use hub::security::ssrf::{MockDnsResolver, SsrfPolicy};
use laravel::Application;
use laravel::db;
use laravel::http::StatusCode;
use laravel::http::client::{self, Client};
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use serde_json::json;
use uuid::Uuid;

async fn issue_app_token(app: &Application, code: &str, scopes: &[&str]) -> (Uuid, String) {
    let registered = register_application(RegisterApplicationInput {
        code: code.to_owned(),
        name: format!("Aplikasi {code}"),
        owner_unit: "BKPSDM".to_owned(),
        description: None,
    })
    .await
    .unwrap();

    let issued = issue_credential(IssueCredentialInput {
        application_id: registered.id,
        name: format!("{code}-cred"),
        scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        expires_at: None,
    })
    .await
    .unwrap();

    let res = app
        .post("/api/v1/apps/token")
        .json(json!({
            "grant_type": "client_credentials",
            "client_id": issued.credential.client_id,
            "client_secret": issued.client_secret,
        }))
        .await;
    res.assert_ok();
    let token = res.json()["data"]["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    (registered.id, token)
}

#[laravel::test(app = common::app)]
async fn config_schema_validation_rejects_secrets_and_page_size_over_100(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (_app_id, token) = issue_app_token(
        &app,
        "corpu-schema",
        &["integration:read", "integration:write"],
    )
    .await;

    // 1. Tolak field rahasia masuk ke integrations.config
    let secret_leak = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "adapter_key": "sim_asn",
            "code": "sim-bad-secret",
            "name": "Bad Secret Config",
            "category": "directory",
            "base_url": "https://sim-asn.bkpsdm.test",
            "auth_type": "oauth2_cc",
            "config": {
                "token_path": "/oauth/token",
                "scope": "*",
                "page_size": 50,
                "client_secret": "tidak-boleh-di-config"
            }
        }))
        .await;
    secret_leak.assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Tolak page_size > 100
    let page_too_big = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "adapter_key": "sim_asn",
            "code": "sim-bad-page",
            "name": "Bad Page Size",
            "category": "directory",
            "base_url": "https://sim-asn.bkpsdm.test",
            "auth_type": "oauth2_cc",
            "config": {
                "token_path": "/oauth/token",
                "scope": "*",
                "page_size": 101
            }
        }))
        .await;
    page_too_big.assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 3. Tolak enum / minimum / required yang salah
    let bad_enum = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "adapter_key": "generic_rest",
            "code": "rest-bad-enum",
            "name": "Bad Enum",
            "category": "directory",
            "base_url": "https://rest.bkpsdm.test",
            "auth_type": "api_key",
            "config": {
                "api_key_in": "cookie",
                "timeout_ms": 200
            }
        }))
        .await;
    bad_enum.assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 4. Konfigurasi valid -> 201 Created berstatus draft
    let ok_res = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "adapter_key": "sim_asn",
            "code": "sim-asn-app",
            "name": "SIM-ASN Aplikasi",
            "category": "directory",
            "base_url": "https://sim-asn.bkpsdm.test",
            "auth_type": "oauth2_cc",
            "config": {
                "client_id": "corpu-client",
                "token_path": "/oauth/token",
                "scope": "*",
                "page_size": 100
            }
        }))
        .await;
    ok_res.assert_status(StatusCode::CREATED);
    assert_eq!(ok_res.json()["data"]["status"], "draft");

    Ok(())
}

#[laravel::test(app = common::app)]
async fn activation_blocked_until_mappings_credentials_and_test_pass_and_preview_max_5(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (_app_id, token) = issue_app_token(
        &app,
        "corpu-act",
        &[
            "integration:read",
            "integration:write",
            "integration:test",
            "credential:write",
        ],
    )
    .await;

    let create_res = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "adapter_key": "generic_rest",
            "code": "hris-app",
            "name": "HRIS Aplikasi",
            "category": "directory",
            "base_url": "https://hris.bkpsdm.test",
            "auth_type": "bearer",
            "config": {
                "timeout_ms": 5000
            }
        }))
        .await;
    create_res.assert_status(StatusCode::CREATED);
    let mut etag = create_res.json()["etag"].as_str().unwrap().to_owned();

    // 1. Belum ada endpoint -> aktivasi ditolak
    app.put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Tambah endpoint inbound employees.list
    app.put("/api/v1/integrations/hris-app/endpoints")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "code": "employees.list",
            "method": "GET",
            "path": "/api/employees",
            "direction": "inbound",
            "resource": "employees"
        }))
        .await
        .assert_ok();

    // 3. Mapping tanpa `external_id` -> aktivasi ditolak
    app.put("/api/v1/integrations/hris-app/endpoints/employees.list/mappings")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "mappings": [
                { "source_path": "nama", "target_path": "full_name", "is_required": true }
            ]
        }))
        .await
        .assert_ok();

    app.put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 4. Mapping tanpa `full_name` untuk resource `employees` -> aktivasi ditolak
    app.put("/api/v1/integrations/hris-app/endpoints/employees.list/mappings")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "mappings": [
                { "source_path": "id", "target_path": "external_id", "is_required": true }
            ]
        }))
        .await
        .assert_ok();

    app.put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 5. Lengkapi mapping (`external_id` + `full_name` + lookup), tetapi kredensial bearer belum ada -> tetap ditolak
    app.put("/api/v1/integrations/hris-app/lookups")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "name": "jenis_asn",
            "mapping": { "PNS": "pns", "PPPK": "pppk" }
        }))
        .await
        .assert_ok();

    app.put("/api/v1/integrations/hris-app/endpoints/employees.list/mappings")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "mappings": [
                { "source_path": "id", "target_path": "external_id", "is_required": true },
                { "source_path": "nama", "target_path": "full_name", "transform": "trim", "is_required": true },
                { "source_path": "nip", "target_path": "employee_number", "is_required": false },
                { "source_path": "jenis", "target_path": "employee_type", "transform": "trim|lookup:jenis_asn", "is_required": true }
            ]
        }))
        .await
        .assert_ok();

    app.put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 6. Simpan kredensial write-only (tanpa plaintext di respons)
    let secret_bearer = "bearer-rahasia-hris-2026";
    let cred_res = app
        .put("/api/v1/integrations/hris-app/credentials")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "slot": "token",
            "value": secret_bearer
        }))
        .await;
    cred_res
        .assert_ok()
        .assert_dont_see(secret_bearer);
    assert_eq!(cred_res.json()["data"]["slot"], "token");
    assert_eq!(cred_res.json()["data"]["status"], "active");

    // 7. Pratinjau mapping: kirim 7 sampel -> dibatasi maks 5 baris, NIP disamarkan, error per baris dilaporkan
    let preview_res = app
        .post("/api/v1/integrations/hris-app/preview")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "endpoint": "employees.list",
            "samples": [
                { "id": "u-1", "nama": " Budi ", "nip": "198001012005011001", "jenis": "PNS" },
                { "id": "u-2", "nama": "   ", "nip": "198001012005011002", "jenis": "PNS" },
                { "id": "u-3", "nama": "Siti", "nip": null, "jenis": "PPPK" },
                { "id": "u-4", "nama": "Andi", "nip": "198001012005011004", "jenis": "PNS" },
                { "id": "u-5", "nama": "Dewi", "nip": "198001012005011005", "jenis": "PNS" },
                { "id": "u-6", "nama": "Extra 6", "nip": "198001012005011006", "jenis": "PNS" },
                { "id": "u-7", "nama": "Extra 7", "nip": "198001012005011007", "jenis": "PNS" }
            ]
        }))
        .await;
    preview_res
        .assert_ok()
        .assert_dont_see("198001012005011001")
        .assert_dont_see("198001012005011004");
    let pv = preview_res.json();
    assert_eq!(pv["data"]["total_sampled"], 5);
    assert_eq!(pv["data"]["rows"].as_array().unwrap().len(), 5);
    assert_eq!(pv["data"]["rows"][0]["ok"], true);
    assert_eq!(pv["data"]["rows"][0]["mapped"]["full_name"], "Budi");
    assert_eq!(pv["data"]["rows"][0]["mapped"]["employee_type"], "pns");
    assert_eq!(pv["data"]["rows"][1]["ok"], false);
    assert!(pv["data"]["rows"][1]["error"].is_string());

    // 8. Belum uji koneksi -> aktivasi tetap ditolak
    app.put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);

    // 9. Jalankan uji koneksi 4 tahap lewat API (memastikan endpoint /test berfungsi)
    let test_http_res = app
        .post("/api/v1/integrations/hris-app/test")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    test_http_res.assert_ok();

    // Simulasikan 4 tahap lulus deterministik tanpa DNS eksternal via MockDnsResolver + MockTlsVerifier
    let _fake = client::fake()
        .prevent_stray_requests()
        .with("https://hris.bkpsdm.test/api/employees*", json!({ "data": [] }));

    let integ_rec = integration::find_by_code("hris-app").await?.unwrap();
    let registry = app.resolve::<AdapterRegistry>().await;
    let crypto_box = CredentialBox::from_config().unwrap();
    let resolver = MockDnsResolver::new();
    let outcome = test_integration_connection_with_deps(
        integ_rec,
        &registry,
        &crypto_box,
        &resolver,
        &MockTlsVerifier::pass("TLS 1.3 OK"),
        SsrfPolicy::strict().with_test_domains(true),
        Some(Client::new()),
        Some("corr-test-hris".to_owned()),
    )
    .await
    .unwrap();
    assert!(outcome.ok);

    // Transisikan ke `testing` lalu aktifkan kembali via PUT + If-Match untuk membuktikan gate aktivasi lolos
    let detail_res = app
        .get("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    detail_res.assert_ok();
    etag = detail_res.json()["data"]["etag"]
        .as_str()
        .unwrap()
        .to_owned();

    let testing_res = app
        .put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "testing" }))
        .await;
    testing_res.assert_ok();
    etag = testing_res.json()["etag"].as_str().unwrap().to_owned();

    let act_res = app
        .put("/api/v1/integrations/hris-app")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &etag)
        .json(json!({ "status": "active" }))
        .await;
    act_res.assert_ok();
    assert_eq!(act_res.json()["data"]["status"], "active");

    Ok(())
}

#[laravel::test(app = common::app)]
async fn isolation_404_platform_edit_if_match_409_audit_and_403_delete_plus_usage_report(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let (app_a_id, token_a) = issue_app_token(
        &app,
        "corpu-plat",
        &[
            "integration:read",
            "integration:write",
            "webhooks:manage",
            "usage:read",
        ],
    )
    .await;
    let (app_b_id, token_b) = issue_app_token(
        &app,
        "mutasi-plat",
        &["integration:read", "integration:write", "usage:read"],
    )
    .await;

    // Integrasi milik Aplikasi A -> Aplikasi B harus mendapat 404
    let app_a_integ = app
        .post("/api/v1/integrations")
        .header("Authorization", format!("Bearer {token_a}"))
        .json(json!({
            "adapter_key": "generic_rest",
            "code": "private-corpu",
            "name": "Private Corpu",
            "category": "directory",
            "base_url": "https://private.corpu.test",
            "auth_type": "none",
            "config": {}
        }))
        .await;
    app_a_integ.assert_status(StatusCode::CREATED);

    app.get("/api/v1/integrations/private-corpu")
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    app.delete("/api/v1/integrations/private-corpu")
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    // Integrasi milik platform (application_id IS NULL)
    let platform = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN Platform".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "draft".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({
            "client_id": "hub-platform",
            "token_path": "/oauth/token",
            "scope": "*",
            "page_size": 100
        }),
    })
    .await?;

    // Aplikasi A berlangganan `integration.updated`
    app.post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token_a}"))
        .json(json!({
            "event": "integration.updated",
            "target_url": "https://corpu.bkpsdm.test/hooks/integ-updated",
            "secret": "secret-integ-updated-2026",
            "active": true
        }))
        .await
        .assert_status(StatusCode::CREATED);

    // Aplikasi B membaca detail platform -> mendapat etag (updated_at)
    let detail_b = app
        .get("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .await;
    detail_b.assert_ok();
    let etag_1 = detail_b.json()["data"]["etag"].as_str().unwrap().to_owned();

    // Tanpa If-Match -> 428 Precondition Required
    app.put("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .json(json!({ "name": "Tanpa If-Match" }))
        .await
        .assert_status(StatusCode::PRECONDITION_REQUIRED);

    // If-Match salah/usang -> 409 Conflict
    app.put("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .header("If-Match", "2020-01-01T00:00:00Z")
        .json(json!({ "name": "Konflik If-Match" }))
        .await
        .assert_status(StatusCode::CONFLICT);

    // If-Match cocok -> 200 OK, mencatat audit_events (`actor_type = 'application'`), dan memicu webhook `integration.updated`
    let queue = laravel::queue::fake();
    let edit_ok = app
        .put("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .header("If-Match", &etag_1)
        .json(json!({ "name": "SIM-ASN Platform (Diperbarui)" }))
        .await;
    edit_ok.assert_ok();
    let etag_2 = edit_ok.json()["etag"].as_str().unwrap().to_owned();
    assert_ne!(etag_1, etag_2);
    drop(queue);

    // Gunakan etag_1 lagi -> 409 Conflict
    app.put("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .header("If-Match", &etag_1)
        .json(json!({ "name": "Tabrakan Bersamaan" }))
        .await
        .assert_status(StatusCode::CONFLICT);

    // Pastikan audit_events mencatat actor_type='application' dan actor_id=app_b_id
    let app_b_str = app_b_id.to_string();
    let plat_id_str = platform.id.to_string();
    let audit_row = db::query!(
        "SELECT actor_type, actor_id, action, changes
         FROM audit_events
         WHERE target_type = 'integration'
           AND target_id = {plat_id_str}
           AND action = 'integration.updated'
         ORDER BY id DESC
         LIMIT 1"
    )
    .select_one()
    .await?
    .expect("audit_events harus mencatat edit integrasi platform");
    let actor_type: String = audit_row.try_get("actor_type")?;
    let actor_id: String = audit_row.try_get("actor_id")?;
    assert_eq!(actor_type, "application");
    assert_eq!(actor_id, app_b_str);

    // Pastikan webhook delivery `integration.updated` dibuat untuk Aplikasi A
    let wh_row = db::query!(
        "SELECT d.event
         FROM webhook_deliveries d
         JOIN webhook_subscriptions s ON s.id = d.subscription_id
         WHERE s.application_id = {app_a_id}
           AND d.event = 'integration.updated'
         LIMIT 1"
    )
    .select_one()
    .await?;
    assert!(wh_row.is_some());

    // Larangan hapus integrasi platform oleh aplikasi -> 403 Problem Details
    app.delete("/api/v1/integrations/sim-asn")
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    // Aplikasi A boleh menghapus integrasi miliknya sendiri -> 204
    app.delete("/api/v1/integrations/private-corpu")
        .header("Authorization", format!("Bearer {token_a}"))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Uji laporan usage per aplikasi (`GET /api/v1/reports/usage`)
    sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: platform.id,
        endpoint_code: "employees.list".to_owned(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: Some(app_a_id),
        params: json!({}),
    })
    .await?;

    let usage_a = app
        .get("/api/v1/reports/usage")
        .header("Authorization", format!("Bearer {token_a}"))
        .await;
    usage_a.assert_ok();
    assert_eq!(usage_a.json()["data"]["application_id"], app_a_id.to_string());
    assert_eq!(usage_a.json()["data"]["sync_jobs"]["total"], 1);

    let usage_b = app
        .get("/api/v1/reports/usage")
        .header("Authorization", format!("Bearer {token_b}"))
        .await;
    usage_b.assert_ok();
    assert_eq!(usage_b.json()["data"]["sync_jobs"]["total"], 0);

    Ok(())
}
