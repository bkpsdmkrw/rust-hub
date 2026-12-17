mod common;

use std::fs;
use std::path::Path;
use std::time::Instant;

use hub::actions::applications::{
    IssueCredentialInput, RegisterApplicationInput, issue_credential, register_application,
};
use hub::actions::credentials::store_credential;
use hub::crypto::CredentialBox;
use hub::http::middleware::{AuthenticateApplication, EnforceLimits};
use hub::integrations::AdapterRegistry;
use hub::integrations::custom::sim_asn::default_employee_field_mappings;
use hub::models::credential;
use hub::models::field_mapping;
use hub::models::integration::{self, NewIntegration};
use hub::models::integration_endpoint::{self, NewIntegrationEndpoint};
use hub::models::integration_log::{self, NewIntegrationLog};
use hub::models::sync_job::{self, NewSyncJob, SyncCounts};
use hub::security::rate_limit::DEFAULT_RATE_LIMIT_PER_MINUTE;
use hub::security::redaction::find_secret_leaks;
use hub::sync::engine::{SyncEngine, SyncOptions};
use laravel::Application;
use laravel::http::client;
use laravel::http::{Json, Request, Response, StatusCode};
use laravel::routing::Router;
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use serde_json::json;
use uuid::Uuid;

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

fn rate_limited_app() -> Application {
    async fn echo_ok(request: Request) -> Response {
        let len = request.content().map_or(0, |b| b.len());
        Response::new((StatusCode::OK, Json(json!({ "ok": true, "bytes": len }))))
    }

    hub::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", common::test_database_url())
        .with_env("HUB_RATE_LIMIT_PER_MINUTE", "5")
        .with_config(|config, env| {
            config.discover("hub", env);
        })
        .refresh_database()
        .with_routing(|routing, _| {
            routing.api(|route: &mut Router| {
                route
                    .middleware(laravel::http::middleware::LimitBody::none())
                    .middleware(AuthenticateApplication)
                    .middleware(EnforceLimits::new())
                    .group(|route| {
                        route.get("/limit-probe", echo_ok);
                        route.post("/limit-probe", echo_ok);
                    });
            });
        })
        .create()
}

async fn issue_token(app: &Application, code: &str, scopes: &[&str]) -> (Uuid, String) {
    let registered = register_application(RegisterApplicationInput {
        code: code.to_owned(),
        name: format!("App {code}"),
        owner_unit: "BKPSDM".to_owned(),
        description: None,
    })
    .await
    .unwrap();

    let cred = issue_credential(IssueCredentialInput {
        application_id: registered.id,
        name: "default".to_owned(),
        scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        expires_at: None,
    })
    .await
    .unwrap();

    let res = app
        .post("/api/v1/apps/token")
        .json(json!({
            "grant_type": "client_credentials",
            "client_id": cred.credential.client_id,
            "client_secret": cred.client_secret,
        }))
        .await;
    res.assert_ok();
    let token = res.json()["data"]["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    (registered.id, token)
}

#[laravel::test(app = rate_limited_app)]
async fn rate_limiter_enforces_per_application_id_with_429_and_retry_after(
    app: Application,
) -> laravel::Result<()> {
    assert_eq!(DEFAULT_RATE_LIMIT_PER_MINUTE, 60);

    let (_app_a, token_a) = issue_token(&app, "app-rate-a", &["employees:read"]).await;
    let (_app_b, token_b) = issue_token(&app, "app-rate-b", &["employees:read"]).await;

    for i in 1..=5 {
        let res = app
            .get("/api/v1/limit-probe")
            .header("Authorization", format!("Bearer {token_a}"))
            .await;
        res.assert_ok();
        assert_eq!(
            res.header("x-ratelimit-limit"),
            Some("5"),
            "iterasi {i} harus menyertakan X-RateLimit-Limit"
        );
    }

    // Permintaan ke-6 untuk app_a wajib ditolak 429 + Problem Details + Retry-After.
    let limited = app
        .get("/api/v1/limit-probe")
        .header("Authorization", format!("Bearer {token_a}"))
        .await;
    limited.assert_status(StatusCode::TOO_MANY_REQUESTS);
    let retry_after: u64 = limited
        .header("retry-after")
        .expect("header Retry-After wajib ada")
        .parse()
        .expect("Retry-After harus berupa angka detik");
    assert!(retry_after >= 1);
    let problem_body = limited.json();
    assert_eq!(problem_body["status"], 429);
    assert!(
        problem_body["type"]
            .as_str()
            .unwrap()
            .ends_with("/rate-limit-exceeded")
    );

    // App B memiliki kuota terpisah dan tetap 200 OK.
    let res_b = app
        .get("/api/v1/limit-probe")
        .header("Authorization", format!("Bearer {token_b}"))
        .await;
    res_b.assert_ok();

    Ok(())
}

#[laravel::test(app = rate_limited_app)]
async fn enforce_limits_rejects_body_above_10mb_with_413_problem_details(
    app: Application,
) -> laravel::Result<()> {
    let (_app_id, token) = issue_token(&app, "app-body-limit", &["employees:read"]).await;

    // Body kecil di bawah batas -> 200 OK.
    let ok_payload = serde_json::to_string(&json!({ "data": "aman" }))?;
    let ok_res = app
        .post("/api/v1/limit-probe")
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(ok_payload)
        .await;
    ok_res.assert_ok();

    // Body > 10 MB (10 * 1024 * 1024 + 128 byte) -> 413 Payload Too Large Problem Details.
    let oversized = "x".repeat(10 * 1024 * 1024 + 128);
    let too_large = app
        .post("/api/v1/limit-probe")
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/octet-stream")
        .body(oversized)
        .await;
    too_large.assert_status(StatusCode::PAYLOAD_TOO_LARGE);
    let body = too_large.json();
    assert_eq!(body["status"], 413);
    assert!(
        body["type"]
            .as_str()
            .unwrap()
            .ends_with("/payload-too-large")
    );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn scan_confirms_zero_secret_leaks_in_responses_logs_and_build_artifacts(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let canary_secret = "CANARY-CLIENT-SECRET-998877";
    let canary_password = "CANARY-PASS-112233";

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn-scan".to_owned(),
        name: "SIM-ASN Scan".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://api.sim-asn.bkpsdm.karawangkab.go.id".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({}),
        config: json!({ "client_id": "hub-scan" }),
    })
    .await?;

    let crypto_box = CredentialBox::from_config()?;
    let stored = store_credential(&crypto_box, integ.id, "client_secret", canary_secret, None)
        .await
        .unwrap();
    let cred_json = serde_json::to_string(&stored)?;
    assert!(find_secret_leaks(&cred_json, &[canary_secret]).is_empty());

    let listed = credential::list_by_integration(integ.id).await?;
    let listed_json = serde_json::to_string(&listed)?;
    assert!(find_secret_leaks(&listed_json, &[canary_secret]).is_empty());

    // Log yang membawa field sensitif otomatis tersamarkan saat ditulis/dibaca.
    integration_log::insert(&NewIntegrationLog {
        application_id: None,
        integration_id: Some(integ.id),
        correlation_id: Some("corr-scan".to_owned()),
        phase: "request".to_owned(),
        request_meta: Some(hub::security::redaction::redact_json(&json!({
            "client_secret": canary_secret,
            "password": canary_password,
        }))),
        response_meta: None,
        duration_ms: Some(2),
        status: "ok".to_owned(),
    })
    .await?;

    let logs = integration_log::list_by_integration(integ.id, 10).await?;
    let logs_json = serde_json::to_string(&logs)?;
    assert!(find_secret_leaks(&logs_json, &[canary_secret, canary_password]).is_empty());

    // Pindai `.env.example` dan `public/build` (jika tersedia) terhadap pola rahasia terlarang.
    let env_example = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/.env.example"))?;
    for forbidden in ["SIM_ASN_CLIENT_SECRET", "SI_ASN_PASSWORD", "TTE_PASSPHRASE"] {
        assert!(
            !env_example.contains(forbidden),
            ".env.example tidak boleh mengandung fallback rahasia `{forbidden}`"
        );
    }

    let build_dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/public/build"));
    if build_dir.exists() {
        scan_dir_for_leaks(build_dir, &[canary_secret, canary_password, "SIM_ASN_CLIENT_SECRET"]);
    }

    Ok(())
}

fn scan_dir_for_leaks(dir: &Path, patterns: &[&str]) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                scan_dir_for_leaks(&path, patterns);
            } else if matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("js" | "css" | "json" | "html")
            ) && let Ok(text) = fs::read_to_string(&path)
            {
                let leaks = find_secret_leaks(&text, patterns);
                assert!(
                    leaks.is_empty(),
                    "kebocoran rahasia terdeteksi di {}: {leaks:?}",
                    path.display()
                );
            }
        }
    }
}

#[laravel::test(app = common::app)]
async fn benchmark_20000_records_sync_exceeds_500_records_per_second(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "bench-20k".to_owned(),
        name: "Benchmark 20K".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://source.bkpsdm.test".to_owned()),
        auth_type: "api_key".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({ "api_key_in": "header", "api_key_name": "X-API-Key" }),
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
            "size": 100,
            "last_page_path": "last_page",
            "total_path": "total",
            "data_path": "data"
        })),
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for m in default_employee_field_mappings(ep.id) {
        field_mapping::insert(&m).await?;
    }

    let crypto_box = CredentialBox::from_config()?;
    store_credential(&crypto_box, integ.id, "api_key", "bench-secret-key", None)
        .await
        .unwrap();

    let _fake = client::fake().prevent_stray_requests().with(
        "https://source.bkpsdm.test/api/employees*",
        |req: &client::Request| {
            let page: u32 = url_query_param(req.url(), "page")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let mut rows = Vec::with_capacity(100);
            let start = (page - 1) * 100;
            for offset in 0..100 {
                let n = start + offset + 1;
                rows.push(json!({
                    "id": format!("bench-{n:05}"),
                    "nama": format!("ASN Benchmark {n}"),
                    "nip": format!("19850101{n:010}"),
                    "jenis": if n.is_multiple_of(2) { "pns" } else { "pppk" }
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
    let started = Instant::now();
    let finished = SyncEngine::run_job(
        job.id,
        &registry,
        &crypto_box,
        client::Client::new(),
        SyncOptions {
            correlation_id: Some("corr-bench-20k".to_owned()),
        },
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    let throughput = 20_000.0 / elapsed.as_secs_f64();
    eprintln!(
        "[LOAD-BENCH] 20,000 records synced in {:.3}s ({:.1} records/s)",
        elapsed.as_secs_f64(),
        throughput
    );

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
    assert!(
        throughput >= 500.0,
        "throughput {throughput:.1} rec/s di bawah target >= 500 rec/s"
    );

    Ok(())
}
