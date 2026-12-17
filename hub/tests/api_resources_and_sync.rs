mod common;

use std::collections::HashSet;

use hub::actions::applications::{
    IssueCredentialInput, RegisterApplicationInput, issue_credential, register_application,
};
use hub::actions::credentials::store_credential;
use hub::crypto::CredentialBox;
use hub::integrations::AdapterRegistry;
use hub::integrations::custom::sim_asn::default_employee_field_mappings;
use hub::jobs::run_sync::RunSyncJob;
use hub::models::field_mapping::{self, NewFieldMapping};
use hub::models::integration::{self, Integration, NewIntegration};
use hub::models::integration_endpoint::{self, IntegrationEndpoint, NewIntegrationEndpoint};
use hub::models::sync_job::{self, NewSyncJob};
use hub::sync::engine::{SyncEngine, SyncOptions};
use laravel::Application;
use laravel::db;
use laravel::http::StatusCode;
use laravel::http::client::{self, Client, Request};
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests, RunsJobs};
use laravel::time::ToSpan as _;
use serde_json::{Value, json};
use uuid::Uuid;

const FIXTURE_TOKEN_OK: &str = include_str!("fixtures/sim_asn/token_ok.json");
const FIXTURE_PEGAWAI_PAGE_1: &str = include_str!("fixtures/sim_asn/pegawai_page_1.json");
const FIXTURE_PEGAWAI_PAGE_LAST: &str = include_str!("fixtures/sim_asn/pegawai_page_last.json");

fn url_query_param(url: &str, key: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v.to_owned());
        }
    }
    None
}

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

async fn seed_sim_asn_records(app: &Application) -> laravel::Result<(Integration, IntegrationEndpoint)> {
    let sim_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN Karawang".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.karawangkab.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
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
        integration_id: sim_int.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/pegawai".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: Some(json!({
            "style": "page",
            "page_param": "page",
            "per_page_param": "per_page",
            "size": 100,
            "last_page_path": "last_page",
            "total_path": "total",
            "data_path": "data"
        })),
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for mapping in default_employee_field_mappings(ep.id) {
        field_mapping::insert(&mapping).await?;
    }

    let crypto_box = CredentialBox::from_config().unwrap();
    store_credential(
        &crypto_box,
        sim_int.id,
        "client_secret",
        "sim-asn-fixture-secret",
        None,
    )
    .await
    .unwrap();

    let token_ok: Value = serde_json::from_str(FIXTURE_TOKEN_OK)?;
    let page_1: Value = serde_json::from_str(FIXTURE_PEGAWAI_PAGE_1)?;
    let page_last: Value = serde_json::from_str(FIXTURE_PEGAWAI_PAGE_LAST)?;

    let _fake = client::fake()
        .prevent_stray_requests()
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
            move |_: &Request| client::response().json(token_ok.clone()),
        )
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/api/pegawai*",
            move |req: &Request| match url_query_param(req.url(), "page").as_deref() {
                Some("1") => client::response().json(page_1.clone()),
                Some("2") => client::response().json(page_last.clone()),
                _ => client::response().status(404),
            },
        );

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: sim_int.id,
        endpoint_code: ep.code.clone(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    let registry = app.resolve::<AdapterRegistry>().await;
    SyncEngine::run_job(
        job.id,
        &registry,
        &crypto_box,
        Client::new(),
        SyncOptions::default(),
    )
    .await
    .unwrap();

    Ok((sim_int, ep))
}

#[laravel::test(app = common::app)]
async fn canonical_resources_pagination_employee_type_filter_and_updated_since(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (_sim_int, _ep) = seed_sim_asn_records(&app).await?;
    let (_app_id, token) = issue_app_token(&app, "corpu", &["employees:read"]).await;

    // Filter wajib Corpu (O-08): hanya pns, pppk, pppk_pw -> 2 record, politisi tidak dikembalikan.
    let res = app
        .get("/api/v1/resources/employees?employee_type=pns,pppk,pppk_pw&page=1&per_page=500")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    res.assert_ok();
    let body = res.json();

    assert_eq!(body["meta"]["page"], 1);
    assert_eq!(body["meta"]["current_page"], 1);
    assert_eq!(body["meta"]["per_page"], 100);
    assert_eq!(body["meta"]["total"], 2);
    assert_eq!(body["meta"]["last_page"], 1);
    assert_eq!(body["meta"]["stale"], false);
    assert!(body["meta"]["synced_at"].is_string());
    assert!(
        body["meta"]["checksum"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );

    let rows = body["data"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let emp_types: HashSet<&str> = rows
        .iter()
        .map(|r| r["employee_type"].as_str().unwrap())
        .collect();
    assert!(!emp_types.contains("politisi"));
    assert!(emp_types.contains("pns"));
    assert!(emp_types.contains("pppk"));

    // Satu pegawai by external_id
    let pns_id = "4500bb74-4924-40f2-b8e5-e6cbdbee4f13";
    let single = app
        .get(format!("/api/v1/resources/employees/{pns_id}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    single.assert_ok();
    let single_body = single.json();
    assert_eq!(single_body["data"]["external_id"], pns_id);
    assert_eq!(single_body["data"]["employee_type"], "pns");
    assert_eq!(single_body["meta"]["stale"], false);
    assert_eq!(single_body["meta"]["integration"], "sim-asn");

    // External ID tidak ada -> 404
    app.get("/api/v1/resources/employees/tidak-ada")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_not_found();

    // Filter updated_since di masa depan -> 0 data; invalid -> 400 Problem Details
    let future_res = app
        .get("/api/v1/resources/employees?updated_since=2099-01-01T00:00:00Z")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    future_res.assert_ok();
    assert_eq!(future_res.json()["meta"]["total"], 0);
    assert_eq!(future_res.json()["data"].as_array().unwrap().len(), 0);

    let bad_since = app
        .get("/api/v1/resources/employees?updated_since=bukan-tanggal")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    bad_since.assert_status(StatusCode::BAD_REQUEST);
    assert!(
        bad_since.json()["type"]
            .as_str()
            .unwrap()
            .ends_with("/invalid-query")
    );

    // Scope tidak cocok (`organizations:read`) -> 403 scope-denied
    let denied = app
        .get("/api/v1/resources/organizations")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    denied.assert_forbidden();
    assert!(
        denied.json()["type"]
            .as_str()
            .unwrap()
            .ends_with("/scope-denied")
    );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn expired_resource_records_return_meta_stale_true_without_failing(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (sim_int, _ep) = seed_sim_asn_records(&app).await?;
    let (_app_id, token) = issue_app_token(&app, "corpu-stale", &["employees:read"]).await;

    let sim_id = sim_int.id;
    db::query!(
        "UPDATE resource_records
         SET expires_at = now() - interval '1 hour'
         WHERE integration_id = {sim_id}"
    )
    .update()
    .await?;

    let list_res = app
        .get("/api/v1/resources/employees?employee_type=pns,pppk,pppk_pw")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    list_res.assert_ok();
    let list_json = list_res.json();
    assert_eq!(list_json["meta"]["stale"], true);
    assert_eq!(list_json["meta"]["total"], 2);
    assert_eq!(list_json["data"].as_array().unwrap().len(), 2);

    let single_res = app
        .get("/api/v1/resources/employees/5500bb74-4924-40f2-b8e5-e6cbdbee4f99")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    single_res.assert_ok();
    assert_eq!(single_res.json()["meta"]["stale"], true);

    Ok(())
}

#[laravel::test(app = common::app)]
async fn v1_compatibility_aliases_emit_deprecation_headers_and_share_adapter(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (_sim_int, _ep) = seed_sim_asn_records(&app).await?;

    // Integrasi SI-ASN untuk alias `/api/v1/si-asn/pegawai/{nip}`
    let si_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "si-asn".to_owned(),
        name: "SI-ASN BKN".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://siasn.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 10_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;
    let nip_target = "198801012015011001";
    let si_rec_id = Uuid::now_v7();
    let si_int_id = si_int.id;
    let si_payload = json!({
        "employee_number": nip_target,
        "full_name": "pegawai SI-ASN",
        "employee_type": "pns"
    });
    db::query!(
        "INSERT INTO resource_records (id, integration_id, resource, external_id, payload, checksum)
         VALUES ({si_rec_id}, {si_int_id}, 'employees', {nip_target}, {si_payload}, 'sha256:siasn-test')"
    )
    .insert()
    .await?;

    // Integrasi TTE outbound untuk `/api/v1/tte/sign` dan `/api/v1/integrations/tte/sign`
    let tte_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "tte".to_owned(),
        name: "TTE BSrE".to_owned(),
        category: "signature".to_owned(),
        base_url: Some("https://tte.bkpsdm.test".to_owned()),
        auth_type: "bearer".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 10_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;
    integration_endpoint::insert(&NewIntegrationEndpoint {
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
    })
    .await?;
    let crypto_box = CredentialBox::from_config().unwrap();
    store_credential(&crypto_box, tte_int.id, "token", "tte-bearer-secret", None)
        .await
        .unwrap();

    let (_app_id, token) = issue_app_token(
        &app,
        "legacy-consumer",
        &["sim-asn:read", "si-asn:read", "tte:sign"],
    )
    .await;

    // 1. Alias `/api/v1/sim-asn/pegawai/{id}`
    let pns_id = "4500bb74-4924-40f2-b8e5-e6cbdbee4f13";
    let sim_alias = app
        .get(format!("/api/v1/sim-asn/pegawai/{pns_id}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    sim_alias.assert_ok();
    assert_eq!(sim_alias.header("deprecation"), Some("true"));
    assert!(
        sim_alias
            .header("link")
            .unwrap()
            .contains(&format!("/api/v1/resources/employees/{pns_id}"))
    );
    assert_eq!(sim_alias.json()["data"]["external_id"], pns_id);

    // 2. Alias `/api/v1/si-asn/pegawai/{nip}`
    let si_alias = app
        .get(format!("/api/v1/si-asn/pegawai/{nip_target}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    si_alias.assert_ok();
    assert_eq!(si_alias.header("deprecation"), Some("true"));
    assert_eq!(si_alias.json()["data"]["employee_number"], nip_target);

    // 3. Canonical TTE sign & deprecated alias `/api/v1/tte/sign` memakai GenericRestAdapter yang sama
    let tte_fake = client::fake()
        .prevent_stray_requests()
        .with("https://tte.bkpsdm.test/api/v1/sign", |req: &Request| {
            if req.has_header("authorization", "Bearer tte-bearer-secret") {
                client::response().json(json!({ "accepted": 1, "failed": 0 }))
            } else {
                client::response().status(401)
            }
        });

    let tte_payload = json!({
        "document_id": "doc-001",
        "nik": "3215010101900001"
    });

    let tte_canonical = app
        .post("/api/v1/integrations/tte/sign")
        .header("Authorization", format!("Bearer {token}"))
        .json(tte_payload.clone())
        .await;
    tte_canonical.assert_ok();
    assert_eq!(tte_canonical.header("deprecation"), None);
    assert_eq!(tte_canonical.json()["data"]["accepted"], 1);

    let tte_alias = app
        .post("/api/v1/tte/sign")
        .header("Authorization", format!("Bearer {token}"))
        .json(tte_payload)
        .await;
    tte_alias.assert_ok();
    assert_eq!(tte_alias.header("deprecation"), Some("true"));
    assert!(
        tte_alias
            .header("link")
            .unwrap()
            .contains("/api/v1/integrations/tte/sign")
    );
    assert_eq!(tte_alias.json()["data"]["accepted"], 1);
    assert_eq!(tte_fake.sent().len(), 2);

    Ok(())
}

#[laravel::test(app = common::app)]
async fn application_isolation_returns_404_across_resources_integrations_and_sync_jobs(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let (app_a_id, _token_a) = issue_app_token(
        &app,
        "app-a",
        &["documents:read", "integration:sync", "sync:read"],
    )
    .await;
    let (_app_b_id, token_b) = issue_app_token(
        &app,
        "app-b",
        &["documents:read", "integration:sync", "sync:read"],
    )
    .await;

    let priv_a = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: Some(app_a_id),
        adapter_key: "generic_rest".to_owned(),
        code: "int-private-a".to_owned(),
        name: "Private Integration A".to_owned(),
        category: "documents".to_owned(),
        base_url: Some("https://a.internal.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 10_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;

    integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: priv_a.id,
        code: "documents.list".to_owned(),
        method: "GET".to_owned(),
        path: "/docs".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("documents".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    let priv_rec_id = Uuid::now_v7();
    let priv_int_id = priv_a.id;
    let priv_payload = json!({ "title": "Rahasia A" });
    db::query!(
        "INSERT INTO resource_records (id, integration_id, resource, external_id, payload, checksum)
         VALUES ({priv_rec_id}, {priv_int_id}, 'documents', 'doc-secret-a', {priv_payload}, 'sha256:priv-a')"
    )
    .insert()
    .await?;

    let job_a = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: priv_a.id,
        endpoint_code: "documents.list".to_owned(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: Some(app_a_id),
        params: json!({}),
    })
    .await?;

    // Aplikasi B mencoba mengakses semua artefak milik A -> wajib 404 (ADR-004)
    app.get("/api/v1/resources/documents/doc-secret-a")
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    app.get("/api/v1/resources/documents?integration=int-private-a")
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    app.post("/api/v1/integrations/int-private-a/sync")
        .header("Authorization", format!("Bearer {token_b}"))
        .json(json!({ "endpoint": "documents.list" }))
        .await
        .assert_not_found();

    app.get(format!("/api/v1/sync-jobs/{}", job_a.id))
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    let list_b = app
        .get("/api/v1/sync-jobs")
        .header("Authorization", format!("Bearer {token_b}"))
        .await;
    list_b.assert_ok();
    assert_eq!(list_b.json()["meta"]["total"], 0);

    Ok(())
}

#[laravel::test(app = common::app)]
async fn http_sync_trigger_idempotency_and_sync_job_status_endpoints(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.karawangkab.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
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
        pagination: Some(json!({
            "style": "page",
            "page_param": "page",
            "per_page_param": "per_page",
            "size": 100,
            "last_page_path": "last_page",
            "total_path": "total",
            "data_path": "data"
        })),
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for mapping in default_employee_field_mappings(ep.id) {
        field_mapping::insert(&mapping).await?;
    }

    let crypto_box = CredentialBox::from_config().unwrap();
    store_credential(
        &crypto_box,
        integ.id,
        "client_secret",
        "sim-asn-fixture-secret",
        None,
    )
    .await
    .unwrap();

    let (_app_id, token) =
        issue_app_token(&app, "corpu-trigger", &["integration:sync", "sync:read"]).await;

    let queue = laravel::queue::fake();

    let res1 = app
        .post("/api/v1/integrations/sim-asn/sync")
        .header("Authorization", format!("Bearer {token}"))
        .header("Idempotency-Key", "7f3c-corpu-2026-12-09")
        .json(json!({
            "endpoint": "employees.list",
            "params": { "updated_since": "2026-12-01T00:00:00Z" }
        }))
        .await;
    res1.assert_status(StatusCode::ACCEPTED);
    let body1 = res1.json();
    assert_eq!(body1["data"]["status"], "pending");
    assert_eq!(body1["data"]["created"], true);

    let res2 = app
        .post("/api/v1/integrations/sim-asn/sync")
        .header("Authorization", format!("Bearer {token}"))
        .header("Idempotency-Key", "7f3c-corpu-2026-12-09")
        .json(json!({
            "endpoint": "employees.list",
            "params": { "updated_since": "2026-12-01T00:00:00Z" }
        }))
        .await;
    res2.assert_status(StatusCode::ACCEPTED);
    let body2 = res2.json();
    assert_eq!(body2["data"]["job_id"], body1["data"]["job_id"]);
    assert_eq!(body2["data"]["created"], false);
    queue.assert_pushed_times::<RunSyncJob>(1);
    drop(queue);

    let job_id: Uuid = body1["data"]["job_id"].as_str().unwrap().parse().unwrap();

    // Jalankan job terhadap fixture lalu periksa GET /sync-jobs dan GET /sync-jobs/{id}
    let token_ok: Value = serde_json::from_str(FIXTURE_TOKEN_OK)?;
    let page_1: Value = serde_json::from_str(FIXTURE_PEGAWAI_PAGE_1)?;
    let page_last: Value = serde_json::from_str(FIXTURE_PEGAWAI_PAGE_LAST)?;

    let _fake = client::fake()
        .prevent_stray_requests()
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
            move |_: &Request| client::response().json(token_ok.clone()),
        )
        .with(
            "https://api.sim-asn.bkpsdm.karawangkab.go.id/api/pegawai*",
            move |req: &Request| match url_query_param(req.url(), "page").as_deref() {
                Some("1") => client::response().json(page_1.clone()),
                Some("2") => client::response().json(page_last.clone()),
                _ => client::response().status(404),
            },
        );

    app.job(RunSyncJob {
        sync_job_id: job_id,
        correlation_id: Some("corr-trigger".to_owned()),
    })
    .await
    .assert_succeeded();

    let show_res = app
        .get(format!("/api/v1/sync-jobs/{job_id}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    show_res.assert_ok();
    let show_json = show_res.json();
    assert_eq!(show_json["data"]["status"], "succeeded");
    assert_eq!(show_json["data"]["counts"]["read"], 4);
    assert_eq!(show_json["data"]["counts"]["created"], 4);

    let list_res = app
        .get("/api/v1/sync-jobs?status=succeeded&integration=sim-asn")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    list_res.assert_ok();
    let list_json = list_res.json();
    assert_eq!(list_json["meta"]["total"], 1);
    assert_eq!(list_json["data"][0]["id"], job_id.to_string());

    Ok(())
}

#[laravel::test(app = common::app)]
async fn retry_policy_three_failures_then_success_and_exhaustion_via_sequence(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    // 1. Default retry_policy: max=3, backoff_ms=[1000, 5000, 30000] -> 3 gagal lalu sukses attempt 4
    let integ_3 = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "rest-retry-3".to_owned(),
        name: "REST Retry 3".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://retry.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 10_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;
    let ep_3 = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: integ_3.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/employees".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;
    for (source, target, required) in [
        ("id", "external_id", true),
        ("nama", "full_name", true),
        ("jenis", "employee_type", true),
    ] {
        field_mapping::insert(&NewFieldMapping {
            id: Uuid::now_v7(),
            endpoint_id: ep_3.id,
            source_path: source.to_owned(),
            target_path: target.to_owned(),
            transform: None,
            is_required: required,
            default_value: None,
        })
        .await?;
    }

    let job_3 = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ_3.id,
        endpoint_code: ep_3.code.clone(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    let _seq_fake = client::fake().prevent_stray_requests().with(
        "https://retry.bkpsdm.test/api/employees*",
        client::sequence()
            .push(503)
            .push(502)
            .push(429)
            .push(client::response().json(json!({
                "current_page": 1,
                "last_page": 1,
                "total": 1,
                "data": [
                    { "id": "ok-4", "nama": "Selesai Attempt 4", "jenis": "pns" }
                ]
            }))),
    );

    app.job(RunSyncJob {
        sync_job_id: job_3.id,
        correlation_id: Some("corr-seq-1".to_owned()),
    })
    .attempt(1)
    .await
    .assert_released_after(1.seconds());

    app.job(RunSyncJob {
        sync_job_id: job_3.id,
        correlation_id: Some("corr-seq-2".to_owned()),
    })
    .attempt(2)
    .await
    .assert_released_after(5.seconds());

    app.job(RunSyncJob {
        sync_job_id: job_3.id,
        correlation_id: Some("corr-seq-3".to_owned()),
    })
    .attempt(3)
    .await
    .assert_released_after(30.seconds());

    app.job(RunSyncJob {
        sync_job_id: job_3.id,
        correlation_id: Some("corr-seq-4".to_owned()),
    })
    .attempt(4)
    .await
    .assert_succeeded();

    let done_3 = sync_job::find_by_id(job_3.id).await?.unwrap();
    assert_eq!(done_3.status, "succeeded");
    assert_eq!(done_3.attempt, 4);
    assert_eq!(done_3.parsed_counts().created, 1);
    drop(_seq_fake);

    // 2. Kebijakan `max: 1, backoff_ms: [2000]` yang terus gagal -> attempt 1 release 2s, attempt 2 failed
    let integ_1 = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "rest-retry-1".to_owned(),
        name: "REST Retry 1".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://always-fail.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 10_000,
        retry_policy: json!({ "max": 1, "backoff_ms": [2000] }),
        config: json!({}),
    })
    .await?;
    let ep_1 = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: integ_1.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/employees".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;
    let job_1 = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ_1.id,
        endpoint_code: ep_1.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    let _always_fail = client::fake()
        .prevent_stray_requests()
        .with("https://always-fail.bkpsdm.test/api/employees*", 503);

    app.job(RunSyncJob {
        sync_job_id: job_1.id,
        correlation_id: Some("corr-max1-1".to_owned()),
    })
    .attempt(1)
    .await
    .assert_released_after(2.seconds());

    app.job(RunSyncJob {
        sync_job_id: job_1.id,
        correlation_id: Some("corr-max1-2".to_owned()),
    })
    .attempt(2)
    .await
    .assert_failed();

    Ok(())
}

#[laravel::test(app = common::app)]
async fn resources_endpoint_reports_full_sync_required_when_source_updated_at_missing(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let (app_id, token) = issue_app_token(&app, "corpu-fsr", &["employees:read"]).await;
    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: Some(app_id),
        adapter_key: "generic_rest".to_owned(),
        code: "src-no-ts".to_owned(),
        name: "Sumber Tanpa Timestamp".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://nots.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3 }),
        config: json!({}),
    })
    .await?;

    // Baris tanpa source_updated_at -> updated_since harus menandai full_sync_required = true.
    let rec_id = Uuid::now_v7();
    let integ_id = integ.id;
    let payload_val = json!({"full_name": "Rina", "employee_type": "pns"});
    db::query!(
        "INSERT INTO resource_records (id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at)
         VALUES ({rec_id}, {integ_id}, 'employees', 'ext-fsr-1', {payload_val}, 'sha256:abc', NULL, now())"
    )
    .insert()
    .await?;

    let res_missing = app
        .get("/api/v1/resources/employees?updated_since=2026-12-01T00:00:00Z")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    res_missing.assert_ok();
    assert_eq!(res_missing.json()["meta"]["full_sync_required"], true);

    // Isi source_updated_at -> full_sync_required kembali false.
    db::query!("UPDATE resource_records SET source_updated_at = now() WHERE id = {rec_id}")
        .update()
        .await?;

    let res_present = app
        .get("/api/v1/resources/employees?updated_since=2026-12-01T00:00:00Z")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    res_present.assert_ok();
    assert_eq!(res_present.json()["meta"]["full_sync_required"], false);

    Ok(())
}
