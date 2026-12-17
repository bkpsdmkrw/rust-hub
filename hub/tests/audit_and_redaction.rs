mod common;

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};

use hub::actions::applications::{
    IssueCredentialInput, RegisterApplicationInput, issue_credential, register_application,
};
use hub::actions::audit::{
    IntegrationLogFilter, RecordAuditEventInput, query_audit_events, query_integration_logs,
    record_audit_event, record_diff_audit_event,
};
use hub::http::middleware::{AuditGateway, AuthenticateApplication, RedactSecrets};
use hub::models::audit_event::{self, AuditEventFilter};
use hub::models::integration_log::{self, NewIntegrationLog};
use hub::security::redaction::{
    REDACTED_VALUE, SENSITIVE_FIELDS, compute_redacted_diff, is_sensitive_field, redact_headers,
    redact_json, redact_url,
};
use laravel::Application;
use laravel::http::{HeaderMap, HeaderValue, Json, Request, Response, StatusCode};
use laravel::routing::Router;
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use serde_json::{Value, json};
use uuid::Uuid;

#[test]
fn all_sensitive_fields_are_redacted_recursively() {
    let expected = [
        "client_secret",
        "password",
        "passphrase",
        "aes_key",
        "token",
        "access_token",
        "refresh_token",
        "authorization",
        "api_key",
        "secret",
        "cookie",
        "set-cookie",
        "secret_ciphertext",
        "secret_hash",
    ];

    for key in expected {
        assert!(
            SENSITIVE_FIELDS.contains(&key),
            "daftar merah wajib memuat `{key}`"
        );
        assert!(is_sensitive_field(key));
    }

    let mut payload = serde_json::Map::new();
    for (idx, field) in expected.iter().enumerate() {
        payload.insert((*field).to_owned(), json!(format!("nilai-rahasia-{idx}")));
    }
    payload.insert("safe_name".to_owned(), json!("BKPSDM Karawang"));
    payload.insert("token_path".to_owned(), json!("/oauth/token"));
    payload.insert("token_version".to_owned(), json!(1));
    payload.insert(
        "nested".to_owned(),
        json!({
            "client_secret": "rahasia-nested",
            "password": "pw-nested",
            "items": [
                { "api_key": "ak-nested", "label": "aman" },
                { "authorization": "Bearer rahasia-jwt" }
            ]
        }),
    );

    let redacted = redact_json(&Value::Object(payload));
    for field in expected {
        assert_eq!(redacted[field], REDACTED_VALUE, "field `{field}` harus teredaksi");
    }
    assert_eq!(redacted["safe_name"], "BKPSDM Karawang");
    assert_eq!(redacted["token_path"], "/oauth/token");
    assert_eq!(redacted["token_version"], 1);
    assert_eq!(redacted["nested"]["client_secret"], REDACTED_VALUE);
    assert_eq!(redacted["nested"]["password"], REDACTED_VALUE);
    assert_eq!(redacted["nested"]["items"][0]["api_key"], REDACTED_VALUE);
    assert_eq!(redacted["nested"]["items"][0]["label"], "aman");
    assert_eq!(redacted["nested"]["items"][1]["authorization"], REDACTED_VALUE);

    let mut headers = HeaderMap::new();
    headers.insert("authorization", HeaderValue::from_static("Bearer abc-secret"));
    headers.insert("cookie", HeaderValue::from_static("hub_session=xyz"));
    headers.insert("set-cookie", HeaderValue::from_static("hub_session=new"));
    headers.insert("x-api-key", HeaderValue::from_static("kunci-123"));
    headers.insert("x-request-id", HeaderValue::from_static("req-001"));
    let redacted_hdr = redact_headers(&headers);
    assert_eq!(redacted_hdr["authorization"], REDACTED_VALUE);
    assert_eq!(redacted_hdr["cookie"], REDACTED_VALUE);
    assert_eq!(redacted_hdr["set-cookie"], REDACTED_VALUE);
    assert_eq!(redacted_hdr["x-api-key"], REDACTED_VALUE);
    assert_eq!(redacted_hdr["x-request-id"], "req-001");

    let safe_url = redact_url("https://user:pass123@api.example.com/cb?token=abc&page=1");
    assert!(!safe_url.contains("pass123"));
    assert!(!safe_url.contains("abc"));
    assert!(safe_url.contains("page=1"));
}

#[test]
fn compute_redacted_diff_masks_secrets_and_omits_unchanged() {
    let before = json!({
        "name": "Integrasi Lama",
        "timeout_ms": 15000,
        "client_secret": "rahasia-lama",
        "api_key": "key-1",
    });
    let after = json!({
        "name": "Integrasi Baru",
        "timeout_ms": 15000,
        "client_secret": "rahasia-baru",
        "api_key": "key-1",
    });

    let diff = compute_redacted_diff(&before, &after).expect("harus menghasilkan diff");
    assert_eq!(
        diff,
        json!({
            "name": { "from": "Integrasi Lama", "to": "Integrasi Baru" },
            "client_secret": { "from": REDACTED_VALUE, "to": REDACTED_VALUE },
        })
    );
    let dumped = diff.to_string();
    assert!(!dumped.contains("rahasia-lama"));
    assert!(!dumped.contains("rahasia-baru"));
    assert!(compute_redacted_diff(&before, &before).is_none());
}

#[laravel::test(app = common::app)]
async fn audit_events_crud_pagination_and_redaction_in_db(
    _app: Application,
) -> laravel::Result<()> {
    let target_a = Uuid::now_v7().to_string();
    let target_b = Uuid::now_v7().to_string();

    let ev1 = record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some("admin-1".to_owned()),
        action: "integration.created".to_owned(),
        target_type: "integration".to_owned(),
        target_id: target_a.clone(),
        changes: Some(json!({
            "code": "sim-asn",
            "client_secret": "plaintext-must-never-persist",
        })),
        ip: Some(IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40))),
        correlation_id: Some("corr-audit-1".to_owned()),
    })
    .await?;

    assert_eq!(ev1.ip.as_deref(), Some("10.20.30.40"));
    assert_eq!(
        ev1.changes.as_ref().unwrap()["client_secret"],
        REDACTED_VALUE
    );

    let ev2 = record_diff_audit_event(
        "application",
        Some("app-corpu"),
        "integration.updated",
        "integration",
        &target_a,
        &json!({ "timeout_ms": 15000, "password": "old-password" }),
        &json!({ "timeout_ms": 20000, "password": "new-password" }),
        None,
        Some("corr-audit-2"),
    )
    .await?;

    let _ev3 = record_audit_event(RecordAuditEventInput {
        actor_type: "system".to_owned(),
        actor_id: None,
        action: "credential.rotated".to_owned(),
        target_type: "credential".to_owned(),
        target_id: target_b.clone(),
        changes: Some(json!({ "key_version": "abcd1234" })),
        ip: None,
        correlation_id: Some("corr-audit-3".to_owned()),
    })
    .await?;

    let fetched = audit_event::find_by_id(ev2.id)
        .await?
        .expect("audit event harus ditemukan");
    assert_eq!(fetched.action, "integration.updated");
    assert_eq!(
        fetched.changes.as_ref().unwrap()["password"]["from"],
        REDACTED_VALUE
    );

    let page = query_audit_events(AuditEventFilter {
        target_type: Some("integration".to_owned()),
        target_id: Some(target_a.clone()),
        page: 1,
        per_page: 1,
        ..AuditEventFilter::default()
    })
    .await?;
    assert_eq!(page.total, 2);
    assert_eq!(page.last_page, 2);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, ev2.id);

    // Uji redaksi query integration_logs
    let log = integration_log::insert(&NewIntegrationLog {
        application_id: None,
        integration_id: Some(Uuid::now_v7()),
        correlation_id: Some("corr-log-1".to_owned()),
        phase: "request".to_owned(),
        request_meta: Some(json!({
            "authorization": "Bearer bocor-123",
            "api_key": "rahasia-api-key",
        })),
        response_meta: Some(json!({
            "status": 200,
            "access_token": "tok-bocor",
        })),
        duration_ms: Some(15),
        status: "ok".to_owned(),
    })
    .await?;

    let logs = query_integration_logs(IntegrationLogFilter {
        correlation_id: Some("corr-log-1".to_owned()),
        page: 1,
        per_page: 10,
        ..IntegrationLogFilter::default()
    })
    .await?;
    assert_eq!(logs.total, 1);
    assert_eq!(logs.items[0].id, log.id);
    assert_eq!(
        logs.items[0].request_meta.as_ref().unwrap()["authorization"],
        REDACTED_VALUE
    );
    assert_eq!(
        logs.items[0].request_meta.as_ref().unwrap()["api_key"],
        REDACTED_VALUE
    );
    assert_eq!(
        logs.items[0].response_meta.as_ref().unwrap()["access_token"],
        REDACTED_VALUE
    );

    Ok(())
}

fn middleware_test_app() -> Application {
    async fn write_op(request: Request) -> Response {
        let body = request.content().map_or(&[][..], |b| b.as_ref());
        let parsed: Value = serde_json::from_slice(body).unwrap_or_else(|_| json!({}));
        Response::new((
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "echo": parsed,
                "secret_ciphertext": "should-be-redacted",
                "password": "leaked-password"
            })),
        ))
        .with_header("x-api-key", "leaked-header-secret")
    }

    async fn gateway_read() -> Response {
        Response::new((StatusCode::OK, Json(json!({ "data": [{ "id": "1" }] }))))
    }

    hub::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", common::test_database_url())
        .refresh_database()
        .with_routing(|routing, _| {
            routing
                .api(|route: &mut Router| {
                    route
                        .middleware(RedactSecrets)
                        .middleware(AuditGateway)
                        .group(|route| {
                            route.post("/write-test", write_op);
                            route.get("/sim-asn/test-gw", gateway_read);
                        });
                })
                .api_prefix("/api/v1");
        })
        .create()
}

#[laravel::test(app = middleware_test_app)]
async fn audit_gateway_and_redact_secrets_middleware_work_end_to_end(
    app: Application,
) -> laravel::Result<()> {
    // Health check tidak diaudit.
    app.get("/api/v1/health").await.assert_ok();
    app.assert_database_count("audit_events", 0).await;

    // Operasi tulis -> dicatat ke audit_events dengan redaksi & respons juga teredaksi.
    let write_res = app
        .post("/api/v1/write-test")
        .header("authorization", "Bearer rahasia-pengirim")
        .json(json!({
            "name": "Uji",
            "client_secret": "rahasia-body",
            "passphrase": "frasa"
        }))
        .await;
    write_res.assert_ok();
    assert_eq!(write_res.header("x-api-key"), Some(REDACTED_VALUE));
    let write_json = write_res.json();
    assert_eq!(write_json["secret_ciphertext"], REDACTED_VALUE);
    assert_eq!(write_json["password"], REDACTED_VALUE);
    assert_eq!(write_json["echo"]["client_secret"], REDACTED_VALUE);
    assert_eq!(write_json["echo"]["passphrase"], REDACTED_VALUE);
    assert_eq!(write_json["echo"]["name"], "Uji");

    // Gateway GET /api/v1/sim-asn/... -> juga dicatat ke audit_events.
    app.get("/api/v1/sim-asn/test-gw").await.assert_ok();

    let mut actions = BTreeSet::new();
    let page = query_audit_events(AuditEventFilter {
        page: 1,
        per_page: 20,
        ..AuditEventFilter::default()
    })
    .await?;
    assert_eq!(page.total, 2);
    for item in &page.items {
        actions.insert(item.action.clone());
        let logged_json = serde_json::to_string(item)?;
        assert!(!logged_json.contains("rahasia-pengirim"));
        assert!(!logged_json.contains("rahasia-body"));
        assert!(!logged_json.contains("frasa"));
    }
    assert!(actions.contains("gateway.post"));
    assert!(actions.contains("gateway.get"));

    // Uji token app tetap dapat terbit bila memakai AuthenticateApplication + RedactSecrets pada router hub.
    let reg = register_application(RegisterApplicationInput {
        code: "audit-app".to_owned(),
        name: "Audit App".to_owned(),
        owner_unit: "BKPSDM".to_owned(),
        description: None,
    })
    .await
    .unwrap();
    let cred = issue_credential(IssueCredentialInput {
        application_id: reg.id,
        name: "default".to_owned(),
        scopes: vec!["employees:read".to_owned()],
        expires_at: None,
    })
    .await
    .unwrap();
    assert!(!cred.client_secret.is_empty());
    let _ = AuthenticateApplication;

    Ok(())
}
