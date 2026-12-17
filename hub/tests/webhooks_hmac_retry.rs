mod common;

use hub::actions::applications::{
    IssueCredentialInput, RegisterApplicationInput, issue_credential, register_application,
};
use hub::actions::credentials::store_credential;
use hub::actions::webhooks::{
    sign_webhook_payload, trigger_integration_degraded, trigger_sync_completed,
    trigger_sync_failed, verify_webhook_signature,
};
use hub::crypto::CredentialBox;
use hub::jobs::deliver_webhook::DeliverWebhookJob;
use hub::jobs::rotate_credential::check_expiring_and_retire_transitions;
use hub::models::field_mapping::{self, NewFieldMapping};
use hub::models::integration::{self, NewIntegration};
use hub::models::integration_endpoint::{self, NewIntegrationEndpoint};
use hub::models::sync_job::{self, NewSyncJob};
use hub::models::{integration_log, webhook_delivery, webhook_subscription};
use laravel::Application;
use laravel::db;
use laravel::http::{Method, StatusCode};
use laravel::http::client::{self, Request};
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests, RunsJobs};
use laravel::time::{Timestamp, ToSpan as _};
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
async fn webhook_subscription_crud_and_isolation_404(app: Application) -> laravel::Result<()> {
    let (_app_a_id, token_a) = issue_app_token(&app, "corpu", &["webhooks:manage"]).await;
    let (_app_b_id, token_b) = issue_app_token(&app, "mutasi", &["webhooks:manage"]).await;

    let secret = "rahasia-webhook-corpu-2026";
    let create_res = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token_a}"))
        .json(json!({
            "event": "sync.completed",
            "target_url": "https://corpu.bkpsdm.test/hooks/hub",
            "secret": secret,
            "active": true
        }))
        .await;
    create_res
        .assert_status(StatusCode::CREATED)
        .assert_dont_see(secret);

    let sub_id: Uuid = create_res.json()["data"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(create_res.json()["data"]["event"], "sync.completed");
    assert!(create_res.json()["data"].get("secret_ciphertext").is_none());

    // Pastikan secret tersimpan terenkripsi di DB, bukan plaintext
    let stored = webhook_subscription::find_by_id(sub_id).await?.unwrap();
    assert_ne!(
        String::from_utf8_lossy(&stored.secret_ciphertext),
        secret
    );

    // Aplikasi A bisa baca & ubah miliknya sendiri
    app.get(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_a}"))
        .await
        .assert_ok()
        .assert_dont_see(secret);

    let upd_res = app
        .put(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_a}"))
        .json(json!({
            "active": false,
            "target_url": "https://corpu.bkpsdm.test/hooks/v2"
        }))
        .await;
    upd_res.assert_ok().assert_dont_see(secret);
    assert_eq!(upd_res.json()["data"]["active"], false);

    // Isolasi aplikasi: Aplikasi B mendapat 404 pada setiap endpoint milik Aplikasi A
    app.get(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    app.put(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_b}"))
        .json(json!({ "active": true }))
        .await
        .assert_not_found();

    app.get(format!("/api/v1/webhooks/{sub_id}/deliveries"))
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    app.delete(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_b}"))
        .await
        .assert_not_found();

    // Aplikasi A menghapus miliknya -> 204, lalu GET -> 404
    app.delete(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_a}"))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    app.get(format!("/api/v1/webhooks/{sub_id}"))
        .header("Authorization", format!("Bearer {token_a}"))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = common::app)]
async fn webhook_hmac_signature_5xx_429_retry_and_4xx_no_retry(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (app_id, token) = issue_app_token(&app, "corpu-wh", &["webhooks:manage"]).await;

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: Some(app_id),
        adapter_key: "generic_rest".to_owned(),
        code: "sim-asn-wh".to_owned(),
        name: "SIM ASN Webhook Test".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://sim-asn.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;

    let job = sync_job::insert(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integ.id,
        endpoint_code: "employees.list".to_owned(),
        direction: "inbound".to_owned(),
        priority: 0,
        idempotency_key: None,
        requested_by: Some(app_id),
        params: json!({}),
    })
    .await?;

    let secret_completed = "secret-sync-completed-2026";
    let sub_ok = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "event": "sync.completed",
            "target_url": "https://receiver.corpu.test/hooks/completed",
            "secret": secret_completed,
            "active": true
        }))
        .await;
    sub_ok.assert_status(StatusCode::CREATED);

    let sub_fail = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "event": "sync.failed",
            "target_url": "https://receiver.corpu.test/hooks/failed",
            "secret": "secret-sync-failed-2026",
            "active": true
        }))
        .await;
    sub_fail.assert_status(StatusCode::CREATED);

    let queue = laravel::queue::fake();
    let delivery_ids = trigger_sync_completed(&integ, &job, "employees").await.unwrap();
    assert_eq!(delivery_ids.len(), 1);
    let delivery_id = delivery_ids[0];
    queue.assert_pushed_times::<DeliverWebhookJob>(1);
    drop(queue);

    // Uji retry 503 -> 429 -> 408 -> 200 dengan verifikasi header HMAC-SHA256
    let fake = client::fake().prevent_stray_requests().with(
        "https://receiver.corpu.test/hooks/completed",
        client::sequence()
            .push(503)
            .push(429)
            .push(408)
            .push(200),
    );

    app.job(DeliverWebhookJob { delivery_id })
        .attempt(1)
        .await
        .assert_released_after(1.seconds());
    let d1 = webhook_delivery::find_by_id(delivery_id).await?.unwrap();
    assert_eq!(d1.status, "pending");
    assert_eq!(d1.attempts, 1);
    assert_eq!(d1.response_code, Some(503));

    app.job(DeliverWebhookJob { delivery_id })
        .attempt(2)
        .await
        .assert_released_after(5.seconds());
    let d2 = webhook_delivery::find_by_id(delivery_id).await?.unwrap();
    assert_eq!(d2.attempts, 2);
    assert_eq!(d2.response_code, Some(429));

    app.job(DeliverWebhookJob { delivery_id })
        .attempt(3)
        .await
        .assert_released_after(30.seconds());
    let d3 = webhook_delivery::find_by_id(delivery_id).await?.unwrap();
    assert_eq!(d3.attempts, 3);
    assert_eq!(d3.response_code, Some(408));

    app.job(DeliverWebhookJob { delivery_id })
        .attempt(4)
        .await
        .assert_succeeded();
    let d4 = webhook_delivery::find_by_id(delivery_id).await?.unwrap();
    assert_eq!(d4.status, "delivered");
    assert_eq!(d4.attempts, 4);
    assert_eq!(d4.response_code, Some(200));
    assert!(d4.delivered_at.is_some());

    fake.assert_sent(|req: &Request| {
        if *req.method() != Method::POST {
            return false;
        }
        let Some(event_hdr) = req.header("x-hub-event") else {
            return false;
        };
        let Some(delivery_hdr) = req.header("x-hub-delivery") else {
            return false;
        };
        let Some(ts_hdr) = req.header("x-hub-timestamp") else {
            return false;
        };
        let Some(sig_hdr) = req.header("x-hub-signature-256") else {
            return false;
        };
        let Ok(ts) = ts_hdr.parse::<i64>() else {
            return false;
        };

        let body_json: serde_json::Value = req.json().unwrap_or_default();
        event_hdr == "sync.completed"
            && delivery_hdr == delivery_id.to_string()
            && body_json["event"] == "sync.completed"
            && body_json["application_code"] == "corpu-wh"
            && body_json["integration_code"] == "sim-asn-wh"
            && body_json["job_id"] == job.id.to_string()
            && verify_webhook_signature(secret_completed, ts, req.body(), sig_hdr)
    });
    drop(fake);

    // Uji 4xx (selain 408/429) TIDAK boleh di-retry -> langsung failed pada attempt 1
    let queue2 = laravel::queue::fake();
    let failed_ids = trigger_sync_failed(&integ, &job, "adapter_http_error", "Bad payload")
        .await
        .unwrap();
    assert_eq!(failed_ids.len(), 1);
    let failed_delivery_id = failed_ids[0];
    drop(queue2);

    let _fake_400 = client::fake()
        .prevent_stray_requests()
        .with("https://receiver.corpu.test/hooks/failed", 422);

    app.job(DeliverWebhookJob {
        delivery_id: failed_delivery_id,
    })
    .attempt(1)
    .await
    .assert_failed();

    let df = webhook_delivery::find_by_id(failed_delivery_id)
        .await?
        .unwrap();
    assert_eq!(df.status, "failed");
    assert_eq!(df.attempts, 1);
    assert_eq!(df.response_code, Some(422));

    // Pastikan `integration.degraded` juga terpicu bersih ke antrean
    let queue3 = laravel::queue::fake();
    let sub_deg = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "event": "integration.degraded",
            "target_url": "https://receiver.corpu.test/hooks/degraded",
            "secret": "secret-degraded-2026",
            "active": true
        }))
        .await;
    sub_deg.assert_status(StatusCode::CREATED);
    let deg_ids = trigger_integration_degraded(&integ, 0.5, 4, 2, 15)
        .await
        .unwrap();
    assert_eq!(deg_ids.len(), 1);
    queue3.assert_pushed::<DeliverWebhookJob>();

    Ok(())
}

#[laravel::test(app = common::app)]
async fn credential_expiring_h30_h7_h1_and_transition_retirement(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let (app_id, token) = issue_app_token(&app, "corpu-rot", &["webhooks:manage"]).await;

    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: Some(app_id),
        adapter_key: "generic_rest".to_owned(),
        code: "sim-asn-exp".to_owned(),
        name: "SIM ASN Expiry".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://exp.bkpsdm.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({}),
    })
    .await?;

    let sub = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "event": "credential.expiring",
            "target_url": "https://receiver.corpu.test/hooks/expiring",
            "secret": "secret-expiring-2026",
            "active": true
        }))
        .await;
    sub.assert_status(StatusCode::CREATED);

    let now: Timestamp = laravel::now().into();
    let crypto_box = CredentialBox::from_config().unwrap();

    // Active credentials pada H-30, H-7, dan H-1
    let exp_30 = Timestamp::from_second(now.as_second() + 29 * 86_400).unwrap();
    let exp_7 = Timestamp::from_second(now.as_second() + 6 * 86_400).unwrap();
    let exp_1 = Timestamp::from_second(now.as_second() + 12 * 3_600).unwrap();

    store_credential(&crypto_box, integ.id, "slot_h30", "sec-30", Some(exp_30))
        .await
        .unwrap();
    store_credential(&crypto_box, integ.id, "slot_h7", "sec-7", Some(exp_7))
        .await
        .unwrap();
    store_credential(&crypto_box, integ.id, "slot_h1", "sec-1", Some(exp_1))
        .await
        .unwrap();

    // Kredensial transition lama (> 24 jam) dan baru (< 24 jam)
    let trans_old_id = Uuid::now_v7();
    let trans_new_id = Uuid::now_v7();
    let sealed_old = crypto_box.seal("old-trans").unwrap();
    let sealed_new = crypto_box.seal("new-trans").unwrap();
    let old_ts = Timestamp::from_second(now.as_second() - 26 * 3_600).unwrap();
    let recent_ts = Timestamp::from_second(now.as_second() - 2 * 3_600).unwrap();

    let ct_old = &sealed_old.ciphertext;
    let kv_old = &sealed_old.key_version;
    let integ_id = integ.id;
    db::query!(
        "INSERT INTO credentials (id, integration_id, slot, ciphertext, key_version, status, rotated_at)
         VALUES ({trans_old_id}, {integ_id}, 'client_secret', {ct_old}, {kv_old}, 'transition', {old_ts})"
    )
    .insert()
    .await?;

    let ct_new = &sealed_new.ciphertext;
    let kv_new = &sealed_new.key_version;
    db::query!(
        "INSERT INTO credentials (id, integration_id, slot, ciphertext, key_version, status, rotated_at)
         VALUES ({trans_new_id}, {integ_id}, 'api_key', {ct_new}, {kv_new}, 'transition', {recent_ts})"
    )
    .insert()
    .await?;

    let queue = laravel::queue::fake();
    let report = check_expiring_and_retire_transitions(now).await?;
    assert_eq!(report.expiring_notified, 3);
    assert_eq!(report.transitions_retired, 1);
    queue.assert_pushed_times::<DeliverWebhookJob>(3);

    // Jalankan ulang langsung -> idempoten, tidak mengirim duplikat milestone yang sama
    let second_report = check_expiring_and_retire_transitions(now).await?;
    assert_eq!(second_report.expiring_notified, 0);
    assert_eq!(second_report.transitions_retired, 0);

    let old_row = db::query!("SELECT status FROM credentials WHERE id = {trans_old_id}")
        .select_one()
        .await?
        .unwrap();
    let old_status: String = old_row.try_get("status")?;
    assert_eq!(old_status, "retired");

    let new_row = db::query!("SELECT status FROM credentials WHERE id = {trans_new_id}")
        .select_one()
        .await?
        .unwrap();
    let new_status: String = new_row.try_get("status")?;
    assert_eq!(new_status, "transition");

    Ok(())
}

#[laravel::test(app = common::app)]
async fn inbound_webhook_optional_write_hmac_and_webhook_scope_aliases(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;
    let crypto_box = CredentialBox::from_config()?;

    let (app_id, token) = issue_app_token(
        &app,
        "corpu-wh-alias",
        &[
            "webhook:read",
            "webhook:write",
            "integration:read",
            "integration:write",
        ],
    )
    .await;

    // 1. Scope alias webhook:read & webhook:write diterima pada /api/v1/webhooks
    let create_sub = app
        .post("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({
            "event": "sync.completed",
            "target_url": "https://hooks.corpu.test/events",
            "secret": "webhook-secret-corpu-16",
            "active": true
        }))
        .await;
    create_sub.assert_status(StatusCode::CREATED);

    app.get("/api/v1/webhooks")
        .header("Authorization", format!("Bearer {token}"))
        .await
        .assert_ok();

    // 2. Siapkan integrasi dengan slot `webhook_secret` terenkripsi & endpoint inbound
    let integ = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: Some(app_id),
        adapter_key: "generic_rest".to_owned(),
        code: "mitra-inbound-wh".to_owned(),
        name: "Mitra Webhook".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://mitra-wh.bkpsdm.test".to_owned()),
        auth_type: "none".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3 }),
        config: json!({}),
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
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    for (src, tgt) in [("id", "external_id"), ("nama", "full_name")] {
        field_mapping::insert(&NewFieldMapping {
            id: Uuid::now_v7(),
            endpoint_id: ep.id,
            source_path: src.to_owned(),
            target_path: tgt.to_owned(),
            transform: None,
            is_required: true,
            default_value: None,
        })
        .await?;
    }

    let wh_secret = "rahasia-webhook-masuk-2026-kuat";
    store_credential(&crypto_box, integ.id, "webhook_secret", wh_secret, None)
        .await
        .unwrap();

    // 3. Uji endpoint inbound webhook (`POST /api/v1/webhooks/inbound/{code}`)
    let inbound_body = serde_json::to_vec(&json!({
        "event": "employee.updated",
        "trigger_sync": true,
        "idempotency_key": "wh-evt-001"
    }))?;
    let now_ts = Timestamp::from(laravel::now()).as_second();
    let valid_sig = sign_webhook_payload(wh_secret, now_ts, &inbound_body);

    // Signature salah -> 401
    app.post("/api/v1/webhooks/inbound/mitra-inbound-wh")
        .header("Content-Type", "application/json")
        .header("X-Hub-Timestamp", now_ts.to_string())
        .header("X-Hub-Signature-256", "sha256=deadbeef")
        .json(json!({ "event": "employee.updated" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    // Timestamp kedaluwarsa (> 300 detik) -> 401
    let stale_ts = now_ts - 600;
    let stale_sig = sign_webhook_payload(wh_secret, stale_ts, &inbound_body);
    app.post("/api/v1/webhooks/inbound/mitra-inbound-wh")
        .header("Content-Type", "application/json")
        .header("X-Hub-Timestamp", stale_ts.to_string())
        .header("X-Hub-Signature-256", stale_sig)
        .json(json!({
            "event": "employee.updated",
            "trigger_sync": true,
            "idempotency_key": "wh-evt-001"
        }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    // Signature valid -> 202 Accepted dan antrekan sync_job
    let queue = laravel::queue::fake();
    let accepted = app
        .post("/api/v1/webhooks/inbound/mitra-inbound-wh")
        .header("Content-Type", "application/json")
        .header("X-Hub-Timestamp", now_ts.to_string())
        .header("X-Hub-Signature-256", &valid_sig)
        .json(json!({
            "event": "employee.updated",
            "trigger_sync": true,
            "idempotency_key": "wh-evt-001"
        }))
        .await;
    accepted.assert_status(StatusCode::ACCEPTED);
    assert_eq!(accepted.json()["data"]["accepted"], true);
    assert!(accepted.json()["data"]["sync_job_id"].as_str().is_some());
    drop(queue);

    let wh_logs = integration_log::list_by_integration(integ.id, 10).await?;
    assert!(wh_logs.iter().any(|l| l.phase == "webhook.inbound" && l.status == "accepted"));

    // 4. Verifikasi HMAC tulis opsional pada PUT /api/v1/integrations/{code} (PRD §7.1)
    let update_payload = json!({ "name": "Mitra Webhook Updated" });
    let update_bytes = serde_json::to_vec(&update_payload)?;

    // Tanpa header HMAC -> berjalan normal (opsional)
    let no_hmac = app
        .put("/api/v1/integrations/mitra-inbound-wh")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", integ.updated_at.to_string())
        .json(update_payload.clone())
        .await;
    no_hmac.assert_ok();
    let new_etag = no_hmac.json()["etag"].as_str().unwrap().to_owned();

    // Header HMAC tidak valid -> 401 invalid-signature
    app.put("/api/v1/integrations/mitra-inbound-wh")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &new_etag)
        .header("X-Hub-Timestamp", now_ts.to_string())
        .header("X-Hub-Signature-256", "sha256=0000")
        .json(update_payload.clone())
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    // Header HMAC valid -> 200 OK
    let valid_write_sig = sign_webhook_payload(wh_secret, now_ts, &update_bytes);
    app.put("/api/v1/integrations/mitra-inbound-wh")
        .header("Authorization", format!("Bearer {token}"))
        .header("If-Match", &new_etag)
        .header("X-Hub-Timestamp", now_ts.to_string())
        .header("X-Hub-Signature-256", valid_write_sig)
        .json(update_payload)
        .await
        .assert_ok();

    Ok(())
}
