mod common;

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Instant;

use hub::actions::credentials::store_credential;
use hub::actions::sync::{TriggerSyncInput, dispatch_due_scheduled_syncs, enqueue_sync_job};
use hub::crypto::CredentialBox;
use hub::integrations::custom::sim_asn::default_employee_field_mappings;
use hub::integrations::{AdapterError, AdapterRegistry, Cursor};
use hub::jobs::run_sync::RunSyncJob;
use hub::models::field_mapping::{self, NewFieldMapping};
use hub::models::integration::{self, Integration, NewIntegration};
use hub::models::integration_endpoint::{self, IntegrationEndpoint, NewIntegrationEndpoint};
use hub::models::integration_log;
use hub::models::resource_record;
use hub::models::sync_job::{self, NewSyncJob, SyncCounts};
use hub::models::sync_job_item;
use hub::sync::engine::{SyncEngine, SyncError, SyncOptions};
use laravel::Application;
use laravel::db;
use laravel::http::client::{self, Client, Request};
use laravel::testing::{InteractsWithDatabase, MakesConsoleRequests, RunsJobs};
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::{Value, json};
use uuid::Uuid;

const FIXTURE_TOKEN_OK: &str = include_str!("fixtures/sim_asn/token_ok.json");
const FIXTURE_TOKEN_INVALID: &str = include_str!("fixtures/sim_asn/token_invalid.json");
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

async fn setup_sim_asn_integration(
    code: &str,
    config: Value,
) -> laravel::Result<(Integration, IntegrationEndpoint)> {
    let sim_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: code.to_owned(),
        name: format!("SIM-ASN ({code})"),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.karawangkab.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config,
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

    Ok((sim_int, ep))
}

async fn setup_generic_rest_integration(
    code: &str,
    per_page: u32,
    cache_ttl_seconds: Option<i64>,
) -> laravel::Result<(Integration, IntegrationEndpoint)> {
    let mut config = json!({
        "api_key_in": "header",
        "api_key_name": "X-API-Key"
    });
    if let Some(ttl) = cache_ttl_seconds {
        config["cache_ttl_seconds"] = json!(ttl);
    }

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: code.to_owned(),
        name: format!("Generic REST ({code})"),
        category: "directory".to_owned(),
        base_url: Some("https://source.bkpsdm.test".to_owned()),
        auth_type: "api_key".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config,
    })
    .await?;

    let ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        code: "employees.list".to_owned(),
        method: "GET".to_owned(),
        path: "/api/employees".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: Some(json!({
            "style": "page",
            "page_param": "page",
            "per_page_param": "per_page",
            "size": per_page,
            "last_page_path": "last_page",
            "total_path": "total",
            "data_path": "data"
        })),
        request_schema: None,
        response_schema: None,
    })
    .await?;

    let mappings = [
        ("id", "external_id", None, true, None),
        ("nama", "full_name", Some("trim"), true, None),
        ("nip", "employee_number", None, false, None),
        ("jenis", "employee_type", Some("lower"), true, None),
    ];
    for (source, target, transform, required, default_val) in mappings {
        field_mapping::insert(&NewFieldMapping {
            id: Uuid::now_v7(),
            endpoint_id: ep.id,
            source_path: source.to_owned(),
            target_path: target.to_owned(),
            transform: transform.map(str::to_owned),
            is_required: required,
            default_value: default_val.map(str::to_owned),
        })
        .await?;
    }

    let crypto_box = CredentialBox::from_config().unwrap();
    store_credential(&crypto_box, integ.id, "api_key", "super-secret-api-key", None)
        .await
        .unwrap();

    Ok((integ, ep))
}

#[laravel::test(app = common::app)]
async fn sim_asn_multi_page_sync_and_idempotent_rerun(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (sim_int, ep) = setup_sim_asn_integration(
        "sim-asn-sync",
        json!({
            "client_id": "hub-simasn-client",
            "token_path": "/oauth/token",
            "scope": "*",
            "page_size": 100
        }),
    )
    .await?;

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

    let job1 = sync_job::insert(&NewSyncJob {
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

    app.job(RunSyncJob {
        sync_job_id: job1.id,
        correlation_id: Some("corr-sync-1".to_owned()),
    })
    .await
    .assert_succeeded();

    let finished1 = sync_job::find_by_id(job1.id).await?.unwrap();
    assert_eq!(finished1.status, "succeeded");
    assert_eq!(finished1.attempt, 1);
    assert_eq!(
        finished1.parsed_counts(),
        SyncCounts {
            read: 4,
            created: 4,
            updated: 0,
            skipped: 0,
            failed: 0,
        }
    );
    assert!(finished1.cursor.is_none());

    let stored = resource_record::list_by_resource(sim_int.id, "employees", None).await?;
    assert_eq!(stored.len(), 4);

    let politisi = resource_record::find_by_external_id(
        sim_int.id,
        "employees",
        "934cf6d8-e244-4e17-9555-f67a4dbd64f7",
    )
    .await?
    .unwrap();
    assert_eq!(politisi.payload["employee_type"], "politisi");
    assert_eq!(politisi.payload["employee_number"], Value::Null);
    assert_eq!(politisi.payload["custom_fields"], json!([]));

    let logs = integration_log::list_by_integration(sim_int.id, 10).await?;
    assert!(
        logs.iter()
            .any(|l| l.phase == "sync.started" && l.correlation_id.as_deref() == Some("corr-sync-1"))
    );
    assert!(logs.iter().any(|l| {
        l.phase == "sync.completed"
            && l.correlation_id.as_deref() == Some("corr-sync-1")
            && l.status == "succeeded"
    }));
    let serialized_logs = serde_json::to_string(&logs).unwrap();
    assert!(!serialized_logs.contains("sim-asn-fixture-secret"));
    assert!(!serialized_logs.contains("sim-asn-fixture-access-token"));

    // Job kedua dengan data sama persis -> seluruhnya skipped (idempoten).
    let job2 = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: sim_int.id,
        endpoint_code: ep.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    app.job(RunSyncJob {
        sync_job_id: job2.id,
        correlation_id: Some("corr-sync-2".to_owned()),
    })
    .await
    .assert_succeeded();

    let finished2 = sync_job::find_by_id(job2.id).await?.unwrap();
    assert_eq!(finished2.status, "succeeded");
    assert_eq!(
        finished2.parsed_counts(),
        SyncCounts {
            read: 4,
            created: 0,
            updated: 0,
            skipped: 4,
            failed: 0,
        }
    );
    app.assert_database_count("resource_records", 4).await;

    Ok(())
}

#[laravel::test(app = common::app)]
async fn partial_failure_records_failed_items_without_aborting_job(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (integ, ep) = setup_generic_rest_integration("rest-partial", 10, None).await?;

    let _fake = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        |_: &Request| {
            client::response().json(json!({
                "current_page": 1,
                "last_page": 1,
                "total": 3,
                "data": [
                    { "id": "emp-1", "nama": "Andi", "nip": "111", "jenis": "PNS" },
                    { "id": "emp-bad", "nama": "   ", "nip": "222", "jenis": "PNS" },
                    { "id": "emp-3", "nama": "Citra", "nip": "333", "jenis": "PPPK" }
                ]
            }))
        },
    );

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        endpoint_code: ep.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    app.job(RunSyncJob {
        sync_job_id: job.id,
        correlation_id: Some("corr-partial".to_owned()),
    })
    .await
    .assert_succeeded();

    let finished = sync_job::find_by_id(job.id).await?.unwrap();
    assert_eq!(finished.status, "partial");
    assert_eq!(
        finished.parsed_counts(),
        SyncCounts {
            read: 3,
            created: 2,
            updated: 0,
            skipped: 0,
            failed: 1,
        }
    );

    let valid_rows = resource_record::list_by_resource(integ.id, "employees", None).await?;
    assert_eq!(valid_rows.len(), 2);

    let failed_items = sync_job_item::list_by_job(job.id, Some("failed")).await?;
    assert_eq!(failed_items.len(), 1);
    assert_eq!(failed_items[0].external_id, "emp-bad");
    assert!(
        failed_items[0]
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("full_name")
    );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn resumable_sync_continues_from_saved_cursor_after_mid_run_failure(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (integ, ep) = setup_generic_rest_integration("rest-resume", 2, None).await?;

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        endpoint_code: ep.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    // Percobaan 1: halaman 1 sukses (2 record), halaman 2 gagal 503.
    {
        let _fake_attempt_1 = client::fake().prevent_stray_requests().with(
            "https://source.bkpsdm.test/api/employees*",
            |req: &Request| match url_query_param(req.url(), "page").as_deref() {
                Some("1") => client::response().json(json!({
                    "current_page": 1,
                    "last_page": 3,
                    "total": 6,
                    "data": [
                        { "id": "r1", "nama": "Satu", "nip": "01", "jenis": "PNS" },
                        { "id": "r2", "nama": "Dua", "nip": "02", "jenis": "PNS" }
                    ]
                })),
                Some("2") => client::response().status(503),
                _ => client::response().status(404),
            },
        );

        app.job(RunSyncJob {
            sync_job_id: job.id,
            correlation_id: Some("corr-resume-1".to_owned()),
        })
        .await
        .assert_released_after(1.seconds());
    }

    let failed_job = sync_job::find_by_id(job.id).await?.unwrap();
    assert_eq!(failed_job.status, "failed");
    assert_eq!(failed_job.attempt, 1);
    assert_eq!(failed_job.error_code.as_deref(), Some("adapter_http_error"));
    assert_eq!(
        failed_job.parsed_counts(),
        SyncCounts {
            read: 2,
            created: 2,
            updated: 0,
            skipped: 0,
            failed: 0,
        }
    );
    assert_eq!(
        failed_job.parsed_cursor().unwrap(),
        Some(Cursor::Page {
            page: 2,
            per_page: 2,
        })
    );
    app.assert_database_count("resource_records", 2).await;

    // Percobaan 2: halaman 1 TIDAK boleh diminta lagi; mulai langsung dari page=2 ke page=3.
    let page1_calls = Arc::new(AtomicUsize::new(0));
    let page1_calls_clone = Arc::clone(&page1_calls);

    let fake_attempt_2 = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        move |req: &Request| match url_query_param(req.url(), "page").as_deref() {
            Some("1") => {
                page1_calls_clone.fetch_add(1, Ordering::SeqCst);
                client::response().status(500)
            }
            Some("2") => client::response().json(json!({
                "current_page": 2,
                "last_page": 3,
                "total": 6,
                "data": [
                    { "id": "r3", "nama": "Tiga", "nip": "03", "jenis": "PNS" },
                    { "id": "r4", "nama": "Empat", "nip": "04", "jenis": "PPPK" }
                ]
            })),
            Some("3") => client::response().json(json!({
                "current_page": 3,
                "last_page": 3,
                "total": 6,
                "data": [
                    { "id": "r5", "nama": "Lima", "nip": "05", "jenis": "PNS" },
                    { "id": "r6", "nama": "Enam", "nip": "06", "jenis": "PPPK" }
                ]
            })),
            _ => client::response().status(404),
        },
    );

    app.job(RunSyncJob {
        sync_job_id: job.id,
        correlation_id: Some("corr-resume-2".to_owned()),
    })
    .attempt(2)
    .await
    .assert_succeeded();

    assert_eq!(page1_calls.load(Ordering::SeqCst), 0);
    let pages_requested: Vec<Option<String>> = fake_attempt_2
        .sent()
        .into_iter()
        .map(|r| url_query_param(r.url(), "page"))
        .collect();
    assert_eq!(
        pages_requested,
        vec![Some("2".to_owned()), Some("3".to_owned())]
    );

    let resumed = sync_job::find_by_id(job.id).await?.unwrap();
    assert_eq!(resumed.status, "succeeded");
    assert_eq!(resumed.attempt, 2);
    assert!(resumed.cursor.is_none());
    assert!(resumed.error_code.is_none());
    assert_eq!(
        resumed.parsed_counts(),
        SyncCounts {
            read: 6,
            created: 6,
            updated: 0,
            skipped: 0,
            failed: 0,
        }
    );
    app.assert_database_count("resource_records", 6).await;

    Ok(())
}

#[laravel::test(app = common::app)]
async fn non_retryable_error_marks_job_failed_without_retrying(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (sim_int, ep) = setup_sim_asn_integration(
        "sim-asn-401",
        json!({
            "client_id": "hub-simasn-client",
            "token_path": "/oauth/token",
            "scope": "*",
            "page_size": 100
        }),
    )
    .await?;

    let token_invalid: Value = serde_json::from_str(FIXTURE_TOKEN_INVALID)?;
    let _fake = client::fake().prevent_stray_requests().with(
        "https://api.sim-asn.bkpsdm.karawangkab.go.id/oauth/token",
        move |_: &Request| client::response().status(401).json(token_invalid.clone()),
    );

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: sim_int.id,
        endpoint_code: ep.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    app.job(RunSyncJob {
        sync_job_id: job.id,
        correlation_id: Some("corr-401".to_owned()),
    })
    .await
    .assert_failed();

    let failed = sync_job::find_by_id(job.id).await?.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error_code.as_deref(), Some("adapter_auth_failed"));
    assert!(!SyncError::Adapter(AdapterError::AuthFailed("x".to_owned())).is_retryable());

    Ok(())
}

#[laravel::test(app = common::app)]
async fn enqueue_sync_job_respects_idempotency_key_and_dispatches_once(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (integ, ep) = setup_generic_rest_integration("rest-idem", 100, None).await?;

    let queue = laravel::queue::fake();

    let (first, created1) = enqueue_sync_job(TriggerSyncInput {
        integration_id: integ.id,
        endpoint_code: ep.code.clone(),
        requested_by: None,
        idempotency_key: Some("idem-corpu-001".to_owned()),
        params: json!({ "updated_since": "2026-12-01T00:00:00Z" }),
        priority: 5,
        correlation_id: Some("corr-idem-1".to_owned()),
    })
    .await
    .unwrap();

    let (second, created2) = enqueue_sync_job(TriggerSyncInput {
        integration_id: integ.id,
        endpoint_code: ep.code,
        requested_by: None,
        idempotency_key: Some("idem-corpu-001".to_owned()),
        params: json!({ "updated_since": "2026-12-01T00:00:00Z" }),
        priority: 5,
        correlation_id: Some("corr-idem-2".to_owned()),
    })
    .await
    .unwrap();

    assert!(created1);
    assert!(!created2);
    assert_eq!(first.id, second.id);
    queue.assert_pushed_times::<RunSyncJob>(1);
    app.assert_database_count("sync_jobs", 1).await;

    Ok(())
}

#[laravel::test(app = common::app)]
async fn volume_20000_records_sync_completes_accurately_and_fast(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (integ, ep) = setup_generic_rest_integration("rest-20k", 100, Some(3600)).await?;

    let _fake = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        |req: &Request| {
            let page: u32 = url_query_param(req.url(), "page")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let mut rows = Vec::with_capacity(100);
            let start = (page - 1) * 100;
            for offset in 0..100 {
                let n = start + offset + 1;
                rows.push(json!({
                    "id": format!("emp-{n:05}"),
                    "nama": format!("ASN Karawang {n}"),
                    "nip": format!("19800101{n:010}"),
                    "jenis": if n.is_multiple_of(2) { "PNS" } else { "PPPK" }
                }));
            }
            client::response().json(json!({
                "current_page": page,
                "last_page": 200,
                "total": 20_000,
                "data": rows
            }))
        },
    );

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        endpoint_code: ep.code,
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    let registry = app.resolve::<AdapterRegistry>().await;
    let crypto_box = CredentialBox::from_config()?;

    let started = Instant::now();
    let finished = SyncEngine::run_job(
        job.id,
        &registry,
        &crypto_box,
        Client::new(),
        SyncOptions {
            correlation_id: Some("corr-20k".to_owned()),
        },
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();

    assert_eq!(finished.status, "succeeded");
    assert_eq!(
        finished.parsed_counts(),
        SyncCounts {
            read: 20_000,
            created: 20_000,
            updated: 0,
            skipped: 0,
            failed: 0,
        }
    );
    assert!(finished.cursor.is_none());
    assert!(
        elapsed.as_secs_f64() < 40.0,
        "sinkronisasi 20.000 baris terlalu lambat: {:.2}s (target < 40s / >= 500 rec/s)",
        elapsed.as_secs_f64()
    );

    let integration_id = integ.id;
    let count_row = db::query!(
        "SELECT COUNT(*) AS total, COUNT(*) FILTER (WHERE expires_at IS NOT NULL) AS with_ttl
         FROM resource_records
         WHERE integration_id = {integration_id}"
    )
    .select_one()
    .await?
    .unwrap();
    let total: i64 = count_row.try_get("total")?;
    let with_ttl: i64 = count_row.try_get("with_ttl")?;
    assert_eq!(total, 20_000);
    assert_eq!(with_ttl, 20_000);

    Ok(())
}

#[laravel::test(app = common::app)]
async fn console_sync_run_executes_inbound_sync(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (_integ, _ep) = setup_generic_rest_integration("rest-cli", 10, None).await?;

    let _fake = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        |_: &Request| {
            client::response().json(json!({
                "current_page": 1,
                "last_page": 1,
                "total": 2,
                "data": [
                    { "id": "cli-1", "nama": "Dewi", "nip": "901", "jenis": "PNS" },
                    { "id": "cli-2", "nama": "Eko", "nip": "902", "jenis": "PPPK" }
                ]
            }))
        },
    );

    app.command("sync:run rest-cli employees.list")
        .await
        .assert_successful()
        .assert_error_output_contains("status `succeeded`: read=2, created=2, updated=0, skipped=0, failed=0");

    app.assert_database_count("resource_records", 2).await;

    Ok(())
}

#[laravel::test(app = common::app)]
async fn sync_engine_detects_total_reported_mismatch_and_runs_outbound_and_scheduler(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let registry = app.resolve::<AdapterRegistry>().await;
    let crypto_box = CredentialBox::from_config()?;

    // 1. Pemeriksaan total_reported mismatch (HUB-FR-75 / HUB-AC-13)
    let (integ_tot, ep_tot) = setup_generic_rest_integration("rest-total", 10, None).await?;
    let _fake_tot = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        |_: &Request| {
            client::response().json(json!({
                "current_page": 1,
                "last_page": 1,
                "total": 5,
                "data": [
                    { "id": "t-1", "nama": "A", "jenis": "PNS" },
                    { "id": "t-2", "nama": "B", "jenis": "PNS" },
                    { "id": "t-3", "nama": "C", "jenis": "PNS" }
                ]
            }))
        },
    );

    let job_tot = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ_tot.id,
        endpoint_code: ep_tot.code.clone(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: None,
        params: json!({}),
    })
    .await?;

    let done_tot = SyncEngine::run_job(
        job_tot.id,
        &registry,
        &crypto_box,
        Client::new(),
        SyncOptions {
            correlation_id: Some("corr-tot-mismatch".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(done_tot.source_total(), Some(5));
    assert!(done_tot.pages_skipped_detected());
    assert_eq!(done_tot.counts["total_discrepancy"], -2);

    let logs = integration_log::list_by_integration(integ_tot.id, 20).await?;
    assert!(
        logs.iter()
            .any(|l| l.phase == "sync.total_mismatch" && l.status == "warning")
    );
    drop(_fake_tot);

    // 2. Sinkronisasi Outbound (PRD §2 / HUB-FR-40)
    let out_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "rest-outbound".to_owned(),
        name: "REST Outbound".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://outbound.bkpsdm.test".to_owned()),
        auth_type: "bearer".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 1, "backoff_ms": [100] }),
        config: json!({
            "page_size": 50,
            "schedule_enabled": true,
            "schedule_interval_minutes": 15
        }),
    })
    .await?;
    store_credential(&crypto_box, out_int.id, "bearer_token", "out-tok", None)
        .await
        .unwrap();

    let out_ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: out_int.id,
        code: "employees.push".to_owned(),
        method: "POST".to_owned(),
        path: "/api/push".to_owned(),
        direction: "outbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for (src, tgt, req) in [
        ("id_ext", "external_id", true),
        ("nama_lengkap", "full_name", true),
    ] {
        field_mapping::insert(&NewFieldMapping {
            id: Uuid::now_v7(),
            endpoint_id: out_ep.id,
            source_path: src.to_owned(),
            target_path: tgt.to_owned(),
            transform: None,
            is_required: req,
            default_value: None,
        })
        .await?;
    }

    let push_hits = Arc::new(AtomicUsize::new(0));
    let push_hits_c = Arc::clone(&push_hits);
    let _fake_out = client::fake().prevent_stray_requests().with(
        "https://outbound.bkpsdm.test/api/push",
        move |req: &Request| {
            let txt = std::str::from_utf8(req.body()).unwrap_or("");
            assert!(txt.contains("\"id_ext\""));
            assert!(txt.contains("\"nama_lengkap\""));
            push_hits_c.fetch_add(1, Ordering::SeqCst);
            client::response().json(json!({ "ok": true }))
        },
    );

    let (out_job, created) = enqueue_sync_job(TriggerSyncInput {
        integration_id: out_int.id,
        endpoint_code: "employees.push".to_owned(),
        requested_by: None,
        idempotency_key: Some("out-push-1".to_owned()),
        params: json!({
            "records": [
                { "external_id": "e-1", "full_name": "Siti Aminah" },
                { "external_id": "e-2", "full_name": "Ahmad Fauzi" }
            ]
        }),
        priority: 0,
        correlation_id: Some("corr-out".to_owned()),
    })
    .await
    .unwrap();
    assert!(created);

    let done_out = SyncEngine::run_job(
        out_job.id,
        &registry,
        &crypto_box,
        Client::new(),
        SyncOptions {
            correlation_id: Some("corr-out".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(done_out.status, "succeeded");
    assert_eq!(done_out.parsed_counts().read, 2);
    assert_eq!(done_out.parsed_counts().updated, 2);
    assert_eq!(push_hits.load(Ordering::SeqCst), 2);
    drop(_fake_out);

    // 3. Scheduler dispatch idempoten per bucket interval (HUB-FR-31)
    let _sched_ep = integration_endpoint::insert(&NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: out_int.id,
        code: "employees.pull".to_owned(),
        method: "GET".to_owned(),
        path: "/api/pull".to_owned(),
        direction: "inbound".to_owned(),
        resource: Some("employees".to_owned()),
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    let queue = laravel::queue::fake();
    let t0 = Timestamp::from_second(1_765_400_400).unwrap();
    let d1 = dispatch_due_scheduled_syncs(t0).await.unwrap();
    let d2 = dispatch_due_scheduled_syncs(t0 + 60.seconds()).await.unwrap();
    let d3 = dispatch_due_scheduled_syncs(t0 + 16.minutes()).await.unwrap();
    assert_eq!(d1, 1);
    assert_eq!(d2, 0);
    assert_eq!(d3, 1);
    queue.assert_pushed_times::<RunSyncJob>(2);

    Ok(())
}
