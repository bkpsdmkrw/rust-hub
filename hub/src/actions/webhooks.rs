//! Use case langganan webhook keluar, penandatanganan HMAC-SHA256, dan pemicuan event (Bagian D, H.3, T15).

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::net::IpAddr;

use hmac::{Hmac, KeyInit as _, Mac as _};
use laravel::http::client::{Client, reqwest::redirect::Policy};
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use uuid::Uuid;

use crate::actions::audit::{self, RecordAuditEventInput};
use crate::actions::credentials::{self, CredentialActionError};
use crate::actions::sync::{self, TriggerSyncInput};
use crate::crypto::{CredentialBox, CryptError};
use crate::jobs::deliver_webhook::DeliverWebhookJob;
use crate::models::integration::{self, Integration};
use crate::models::integration_log::{self, NewIntegrationLog};
use crate::models::resource_record::{self, UpsertResourceInput};
use crate::models::sync_job::SyncJob;
use crate::models::webhook_delivery::{self, NewWebhookDelivery, WebhookDelivery};
use crate::models::webhook_subscription::{
    self, ActiveSubscriptionTarget, NewWebhookSubscription, WebhookSubscription,
};
use crate::models::{field_mapping, integration_endpoint, value_lookup};
use crate::sync::mapper;

type HmacSha256 = Hmac<Sha256>;

/// Event webhook resmi yang didukung HUB (PRD §7.4 & H.3).
pub const SUPPORTED_WEBHOOK_EVENTS: &[&str] = &[
    "sync.completed",
    "sync.failed",
    "integration.updated",
    "integration.degraded",
    "credential.expiring",
];

/// Maksimum total percobaan pengiriman (1 percobaan awal + 4 retry).
pub const MAX_WEBHOOK_ATTEMPTS: i32 = 5;

/// Jadwal backoff retry webhook dalam milidetik.
pub const WEBHOOK_BACKOFF_MS: &[u64] = &[1_000, 5_000, 30_000, 120_000];

/// Ambang tingkat keberhasilan 15 menit terakhir sebelum `integration.degraded` dipicu (90%).
pub const DEGRADED_SUCCESS_RATE_THRESHOLD: f64 = 0.90;

/// Toleransi selisih waktu header `X-Hub-Timestamp` terhadap waktu server (±300 detik).
pub const WEBHOOK_TIMESTAMP_TOLERANCE_SECS: i64 = 300;

#[derive(Debug)]
pub enum WebhookError {
    Validation(String),
    NotFound,
    Conflict(String),
    Crypto(CryptError),
    Internal(laravel::Error),
}

impl fmt::Display for WebhookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("Langganan atau pengiriman webhook tidak ditemukan."),
            Self::Conflict(msg) => f.write_str(msg),
            Self::Crypto(err) => write!(f, "kesalahan enkripsi secret webhook: {err}"),
            Self::Internal(err) => write!(f, "kesalahan internal webhook: {err}"),
        }
    }
}

impl std::error::Error for WebhookError {}

impl From<CryptError> for WebhookError {
    fn from(err: CryptError) -> Self {
        Self::Crypto(err)
    }
}

impl From<laravel::Error> for WebhookError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Delivered {
        attempts: i32,
        response_code: i32,
    },
    RetryScheduled {
        attempts: i32,
        response_code: Option<i32>,
        delay_ms: u64,
    },
    FailedPermanent {
        attempts: i32,
        response_code: Option<i32>,
        reason: String,
    },
    AlreadyFinalized {
        status: String,
    },
}

/// Format header `X-Hub-Signature-256` menggunakan HMAC-SHA256 atas `"{timestamp}.{body}"`.
#[must_use]
pub fn sign_webhook_payload(secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC-SHA256 menerima panjang kunci sembarang");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let bytes = mac.finalize().into_bytes();

    let mut hex = String::with_capacity(7 + bytes.len() * 2);
    hex.push_str("sha256=");
    for b in bytes {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Verifikasi header `X-Hub-Signature-256` secara constant-time atas `"{timestamp}.{body}"`.
#[must_use]
pub fn verify_webhook_signature(
    secret: &str,
    timestamp: i64,
    body: &[u8],
    signature_header: &str,
) -> bool {
    let Some(hex_part) = signature_header.trim().strip_prefix("sha256=") else {
        return false;
    };
    let Ok(sig_bytes) = decode_hex(hex_part) else {
        return false;
    };

    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC-SHA256 menerima panjang kunci sembarang");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&sig_bytes).is_ok()
}

fn decode_hex(raw: &str) -> Result<Vec<u8>, ()> {
    if !raw.len().is_multiple_of(2) || raw.is_empty() {
        return Err(());
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (chunks, _) = bytes.as_chunks::<2>();
    for pair in chunks {
        let hi = hex_nibble(pair[0]).ok_or(())?;
        let lo = hex_nibble(pair[1]).ok_or(())?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn allows_local_http() -> bool {
    matches!(
        std::env::var("APP_ENV")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "local" | "development" | "testing"
    ) || matches!(
        std::env::var("HUB_ALLOW_LOCALHOST_WEBHOOK")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    )
}

fn is_forbidden_literal_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_literal_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Validasi nama event webhook.
pub fn validate_event_name(event: &str) -> Result<String, WebhookError> {
    let trimmed = event.trim();
    if !SUPPORTED_WEBHOOK_EVENTS.contains(&trimmed) {
        return Err(WebhookError::Validation(format!(
            "Event webhook `{trimmed}` tidak didukung. Pilihan valid: {}.",
            SUPPORTED_WEBHOOK_EVENTS.join(", ")
        )));
    }
    Ok(trimmed.to_owned())
}

/// Validasi URL tujuan webhook (wajib HTTPS, kecuali `http://localhost` pada mode pengembangan).
pub fn validate_target_url(target_url: &str) -> Result<String, WebhookError> {
    let trimmed = target_url.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(WebhookError::Validation(
            "URL tujuan webhook wajib diisi (maks 2048 karakter).".to_owned(),
        ));
    }

    let parsed = laravel::http::client::reqwest::Url::parse(trimmed)
        .map_err(|_| WebhookError::Validation("Format URL tujuan webhook tidak valid.".to_owned()))?;

    let host = parsed
        .host_str()
        .ok_or_else(|| WebhookError::Validation("URL tujuan webhook harus memiliki host.".to_owned()))?;

    match parsed.scheme() {
        "https" => {}
        "http" if allows_local_http() && (host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1") => {}
        "http" => {
            return Err(WebhookError::Validation(
                "URL tujuan webhook wajib menggunakan skema https://.".to_owned(),
            ));
        }
        _ => {
            return Err(WebhookError::Validation(
                "Skema URL tujuan webhook harus https://.".to_owned(),
            ));
        }
    }

    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        let local_dev_loopback = allows_local_http() && ip.is_loopback();
        if !local_dev_loopback && is_forbidden_literal_ip(ip) {
            return Err(WebhookError::Validation(
                "Alamat IP privat/internal tidak diizinkan sebagai URL tujuan webhook.".to_owned(),
            ));
        }
    }

    if host.eq_ignore_ascii_case("localhost") && !allows_local_http() {
        return Err(WebhookError::Validation(
            "Host localhost tidak diizinkan sebagai URL tujuan webhook.".to_owned(),
        ));
    }

    Ok(trimmed.to_owned())
}

fn validate_secret(secret: &str) -> Result<String, WebhookError> {
    if secret.trim().len() < 16 {
        return Err(WebhookError::Validation(
            "Secret webhook minimal 16 karakter.".to_owned(),
        ));
    }
    Ok(secret.to_owned())
}

fn is_unique_violation(err: &laravel::Error) -> bool {
    let msg = err.to_string();
    msg.contains("23505") || msg.to_ascii_lowercase().contains("duplicate key")
}

/// Daftarkan langganan webhook baru milik `application_id` dengan secret terenkripsi `CredentialBox`.
pub async fn create_subscription(
    application_id: Uuid,
    event: &str,
    target_url: &str,
    secret: &str,
    active: bool,
    crypto_box: &CredentialBox,
) -> Result<WebhookSubscription, WebhookError> {
    let event = validate_event_name(event)?;
    let target_url = validate_target_url(target_url)?;
    let secret = validate_secret(secret)?;
    let sealed = crypto_box.seal(&secret)?;

    webhook_subscription::insert(&NewWebhookSubscription {
        id: Uuid::now_v7(),
        application_id,
        event,
        target_url,
        secret_ciphertext: sealed.ciphertext,
        active,
    })
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            WebhookError::Conflict(
                "Langganan webhook untuk kombinasi event dan target_url tersebut sudah terdaftar."
                    .to_owned(),
            )
        } else {
            WebhookError::Internal(err)
        }
    })
}

pub async fn list_subscriptions(
    application_id: Uuid,
) -> Result<Vec<WebhookSubscription>, WebhookError> {
    Ok(webhook_subscription::list_by_application(application_id).await?)
}

pub async fn get_subscription(
    application_id: Uuid,
    id: Uuid,
) -> Result<Option<WebhookSubscription>, WebhookError> {
    Ok(webhook_subscription::find_by_id_for_application(application_id, id).await?)
}

pub async fn update_subscription(
    application_id: Uuid,
    id: Uuid,
    event: Option<&str>,
    target_url: Option<&str>,
    secret: Option<&str>,
    active: Option<bool>,
    crypto_box: &CredentialBox,
) -> Result<Option<WebhookSubscription>, WebhookError> {
    let Some(existing) =
        webhook_subscription::find_by_id_for_application(application_id, id).await?
    else {
        return Ok(None);
    };

    let next_event = match event {
        Some(ev) => validate_event_name(ev)?,
        None => existing.event,
    };
    let next_url = match target_url {
        Some(url) => validate_target_url(url)?,
        None => existing.target_url,
    };
    let next_active = active.unwrap_or(existing.active);
    let next_secret = match secret {
        Some(raw) => Some(crypto_box.seal(&validate_secret(raw)?)?.ciphertext),
        None => None,
    };

    webhook_subscription::update_for_application(
        application_id,
        id,
        &next_event,
        &next_url,
        next_active,
        next_secret.as_deref(),
    )
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            WebhookError::Conflict(
                "Langganan webhook untuk kombinasi event dan target_url tersebut sudah terdaftar."
                    .to_owned(),
            )
        } else {
            WebhookError::Internal(err)
        }
    })
}

pub async fn delete_subscription(
    application_id: Uuid,
    id: Uuid,
) -> Result<bool, WebhookError> {
    Ok(webhook_subscription::delete_for_application(application_id, id).await?)
}

pub async fn list_deliveries(
    application_id: Uuid,
    subscription_id: Uuid,
    limit: i64,
) -> Result<Option<Vec<WebhookDelivery>>, WebhookError> {
    if webhook_subscription::find_by_id_for_application(application_id, subscription_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }

    Ok(Some(
        webhook_delivery::list_by_subscription_for_application(
            application_id,
            subscription_id,
            limit,
        )
        .await?,
    ))
}

fn current_timestamp() -> Timestamp {
    laravel::context::Context::current().map_or_else(
        || Timestamp::try_from(std::time::SystemTime::now()).unwrap_or(Timestamp::UNIX_EPOCH),
        |_| Timestamp::from(laravel::now()),
    )
}

fn build_event_payload(
    event: &str,
    occurred_at: Timestamp,
    application_code: &str,
    integration_code: Option<&str>,
    job_id: Option<Uuid>,
    extra: &Value,
) -> Value {
    let mut map = Map::new();
    map.insert("event".to_owned(), json!(event));
    map.insert("occurred_at".to_owned(), json!(occurred_at.to_string()));
    map.insert("application_code".to_owned(), json!(application_code));
    map.insert("integration_code".to_owned(), json!(integration_code));
    map.insert("job_id".to_owned(), json!(job_id));

    if let Some(extra_obj) = extra.as_object() {
        for (k, v) in extra_obj {
            if !map.contains_key(k) {
                map.insert(k.clone(), v.clone());
            }
        }
    }

    Value::Object(map)
}

async fn enqueue_for_targets(
    targets: Vec<ActiveSubscriptionTarget>,
    event: &str,
    integration_code: Option<&str>,
    job_id: Option<Uuid>,
    extra: Value,
) -> Result<Vec<Uuid>, WebhookError> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }

    let occurred_at = current_timestamp();
    let mut delivery_ids = Vec::with_capacity(targets.len());

    for target in targets {
        let payload = build_event_payload(
            event,
            occurred_at,
            &target.application_code,
            integration_code,
            job_id,
            &extra,
        );

        let delivery = webhook_delivery::insert(&NewWebhookDelivery {
            id: Uuid::now_v7(),
            subscription_id: target.subscription.id,
            event: event.to_owned(),
            payload,
        })
        .await?;

        DeliverWebhookJob {
            delivery_id: delivery.id,
        }
        .dispatch()
        .await?;

        delivery_ids.push(delivery.id);
    }

    Ok(delivery_ids)
}

async fn targets_for_integration(
    integration: &Integration,
    event: &str,
) -> Result<Vec<ActiveSubscriptionTarget>, WebhookError> {
    match integration.application_id {
        Some(app_id) => {
            Ok(webhook_subscription::list_active_for_event_and_application(app_id, event).await?)
        }
        None => Ok(webhook_subscription::list_active_for_event(event).await?),
    }
}

/// Picu webhook `sync.completed` setelah job sinkronisasi selesai (`succeeded`/`partial`).
pub async fn trigger_sync_completed(
    integration: &Integration,
    job: &SyncJob,
    resource: &str,
) -> Result<Vec<Uuid>, WebhookError> {
    let targets = match job.requested_by {
        Some(app_id) if integration.application_id.is_none() => {
            let mut list =
                webhook_subscription::list_active_for_event_and_application(app_id, "sync.completed")
                    .await?;
            if list.is_empty() {
                list = targets_for_integration(integration, "sync.completed").await?;
            }
            list
        }
        _ => targets_for_integration(integration, "sync.completed").await?,
    };

    enqueue_for_targets(
        targets,
        "sync.completed",
        Some(&integration.code),
        Some(job.id),
        json!({
            "endpoint_code": job.endpoint_code,
            "resource": resource,
            "status": job.status,
            "counts": job.parsed_counts(),
        }),
    )
    .await
}

/// Picu webhook `sync.failed` ketika job sinkronisasi gagal permanen.
pub async fn trigger_sync_failed(
    integration: &Integration,
    job: &SyncJob,
    error_code: &str,
    error_message: &str,
) -> Result<Vec<Uuid>, WebhookError> {
    let targets = match job.requested_by {
        Some(app_id) if integration.application_id.is_none() => {
            let mut list =
                webhook_subscription::list_active_for_event_and_application(app_id, "sync.failed")
                    .await?;
            if list.is_empty() {
                list = targets_for_integration(integration, "sync.failed").await?;
            }
            list
        }
        _ => targets_for_integration(integration, "sync.failed").await?,
    };

    enqueue_for_targets(
        targets,
        "sync.failed",
        Some(&integration.code),
        Some(job.id),
        json!({
            "endpoint_code": job.endpoint_code,
            "status": "failed",
            "error_code": error_code,
            "error_message": error_message,
            "counts": job.parsed_counts(),
        }),
    )
    .await
}

/// Picu webhook `integration.updated` ke pemilik aplikasi atau seluruh pemakai platform (ADR-013 / H.3).
pub async fn trigger_integration_updated(
    integration: &Integration,
    actor_application_id: Option<Uuid>,
    changed_fields: &[String],
) -> Result<Vec<Uuid>, WebhookError> {
    let targets = targets_for_integration(integration, "integration.updated").await?;
    enqueue_for_targets(
        targets,
        "integration.updated",
        Some(&integration.code),
        None,
        json!({
            "integration_id": integration.id,
            "status": integration.status,
            "updated_by_application_id": actor_application_id,
            "changed_fields": changed_fields,
            "updated_at": integration.updated_at.to_string(),
        }),
    )
    .await
}

/// Picu webhook `integration.degraded` ketika tingkat keberhasilan 15 menit < 90%.
pub async fn trigger_integration_degraded(
    integration: &Integration,
    success_rate: f64,
    total_runs: u64,
    failed_runs: u64,
    window_minutes: u32,
) -> Result<Vec<Uuid>, WebhookError> {
    let targets = targets_for_integration(integration, "integration.degraded").await?;
    enqueue_for_targets(
        targets,
        "integration.degraded",
        Some(&integration.code),
        None,
        json!({
            "integration_id": integration.id,
            "success_rate": success_rate,
            "total_runs": total_runs,
            "failed_runs": failed_runs,
            "window_minutes": window_minutes,
        }),
    )
    .await
}

/// Evaluasi tingkat keberhasilan 15 menit terakhir untuk `integration_id` dan picu `integration.degraded` bila < 90%.
pub async fn check_and_trigger_degraded(integration_id: Uuid) -> Result<bool, WebhookError> {
    let Some(integ) = crate::models::integration::find_by_id(integration_id).await? else {
        return Ok(false);
    };

    let row = laravel::db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE status = 'failed')::bigint AS failed
         FROM sync_jobs
         WHERE integration_id = {integration_id}
           AND finished_at IS NOT NULL
           AND finished_at >= now() - interval '15 minutes'
           AND status IN ('succeeded', 'partial', 'failed')"
    )
    .select_one()
    .await?
    .expect("agregat COUNT sync_jobs harus mengembalikan satu baris");

    let total: i64 = row.try_get("total")?;
    let failed: i64 = row.try_get("failed")?;
    if total <= 0 {
        return Ok(false);
    }

    let total_u64 = u64::try_from(total).unwrap_or(0);
    let failed_u64 = u64::try_from(failed).unwrap_or(0);
    let success_rate = (total_u64.saturating_sub(failed_u64) as f64) / (total_u64 as f64);
    if success_rate < DEGRADED_SUCCESS_RATE_THRESHOLD {
        trigger_integration_degraded(&integ, success_rate, total_u64, failed_u64, 15).await?;
        return Ok(true);
    }

    Ok(false)
}

/// Picu webhook `credential.expiring` untuk peringatan H-30, H-7, atau H-1 (PRD §7.4).
pub async fn trigger_credential_expiring(
    integration: &Integration,
    slot: &str,
    milestone: &str,
    days_remaining: i64,
    expires_at: Timestamp,
) -> Result<Vec<Uuid>, WebhookError> {
    let targets = targets_for_integration(integration, "credential.expiring").await?;
    enqueue_for_targets(
        targets,
        "credential.expiring",
        Some(&integration.code),
        None,
        json!({
            "integration_id": integration.id,
            "slot": slot,
            "milestone": milestone,
            "days_remaining": days_remaining,
            "expires_at": expires_at.to_string(),
        }),
    )
    .await
}

#[must_use]
pub const fn is_retryable_status(status_code: u16) -> bool {
    status_code == 408 || status_code == 429 || status_code >= 500
}

#[must_use]
pub fn backoff_delay_ms_for_attempt(attempt_number: i32) -> Option<u64> {
    if attempt_number <= 0 || attempt_number >= MAX_WEBHOOK_ATTEMPTS {
        return None;
    }
    let idx = usize::try_from(attempt_number - 1).unwrap_or(0);
    WEBHOOK_BACKOFF_MS
        .get(idx)
        .or_else(|| WEBHOOK_BACKOFF_MS.last())
        .copied()
}

/// Lakukan satu kali percobaan pengiriman webhook untuk `delivery_id`.
///
/// Menandatangani payload memakai HMAC-SHA256 (`X-Hub-Signature-256: sha256=<hex>`),
/// tidak me-retry respons `4xx` selain `408`/`429`, dan menjadwalkan retry dengan backoff
/// untuk error jaringan, timeout, `408`, `429`, dan `5xx`.
pub async fn deliver_once(
    delivery_id: Uuid,
    http: &Client,
    crypto_box: &CredentialBox,
) -> Result<DeliveryOutcome, WebhookError> {
    let delivery = webhook_delivery::find_by_id(delivery_id)
        .await?
        .ok_or(WebhookError::NotFound)?;

    if delivery.status == "delivered" || delivery.status == "failed" {
        return Ok(DeliveryOutcome::AlreadyFinalized {
            status: delivery.status,
        });
    }

    let Some(subscription) = webhook_subscription::find_by_id(delivery.subscription_id).await?
    else {
        let attempts = delivery.attempts + 1;
        webhook_delivery::mark_failed(delivery.id, attempts, None).await?;
        return Ok(DeliveryOutcome::FailedPermanent {
            attempts,
            response_code: None,
            reason: "Langganan webhook tidak ditemukan.".to_owned(),
        });
    };

    if !subscription.active {
        let attempts = delivery.attempts + 1;
        webhook_delivery::mark_failed(delivery.id, attempts, None).await?;
        return Ok(DeliveryOutcome::FailedPermanent {
            attempts,
            response_code: None,
            reason: "Langganan webhook berstatus nonaktif.".to_owned(),
        });
    }

    if let Err(err) = validate_target_url(&subscription.target_url) {
        let attempts = delivery.attempts + 1;
        webhook_delivery::mark_failed(delivery.id, attempts, None).await?;
        return Ok(DeliveryOutcome::FailedPermanent {
            attempts,
            response_code: None,
            reason: err.to_string(),
        });
    }

    let secret = crypto_box.open(&subscription.as_sealed())?;
    let body_bytes = serde_json::to_vec(&delivery.payload)
        .map_err(|err| WebhookError::Validation(format!("payload webhook invalid: {err}")))?;

    let now = current_timestamp();
    let ts_epoch = now.as_second();
    let signature = sign_webhook_payload(&secret, ts_epoch, &body_bytes);

    let result = http
        .post(&subscription.target_url)
        .header("X-Hub-Signature-256", &signature)
        .header("X-Hub-Timestamp", ts_epoch.to_string())
        .header("X-Hub-Event", &delivery.event)
        .header("X-Hub-Delivery", delivery.id.to_string())
        .body(body_bytes, "application/json")
        .timeout(10.seconds())
        .configure_transport(|transport| transport.redirect(Policy::none()))
        .await;

    let next_attempts = delivery.attempts + 1;

    match result {
        Ok(resp) => {
            let status_u16 = resp.status().as_u16();
            let status_i32 = i32::from(status_u16);

            if (200..300).contains(&status_u16) {
                webhook_delivery::mark_delivered(delivery.id, next_attempts, status_i32).await?;
                return Ok(DeliveryOutcome::Delivered {
                    attempts: next_attempts,
                    response_code: status_i32,
                });
            }

            if is_retryable_status(status_u16) {
                if let Some(delay_ms) = backoff_delay_ms_for_attempt(next_attempts) {
                    let next_attempt_at = Timestamp::from_second(
                        now.as_second()
                            .saturating_add(i64::try_from(delay_ms / 1000).unwrap_or(1).max(1)),
                    )
                    .unwrap_or(now);
                    webhook_delivery::mark_retry_pending(
                        delivery.id,
                        next_attempts,
                        Some(status_i32),
                        next_attempt_at,
                    )
                    .await?;
                    return Ok(DeliveryOutcome::RetryScheduled {
                        attempts: next_attempts,
                        response_code: Some(status_i32),
                        delay_ms,
                    });
                }

                webhook_delivery::mark_failed(delivery.id, next_attempts, Some(status_i32)).await?;
                return Ok(DeliveryOutcome::FailedPermanent {
                    attempts: next_attempts,
                    response_code: Some(status_i32),
                    reason: format!("Batas retry webhook tercapai pada status HTTP {status_u16}."),
                });
            }

            // 4xx selain 408/429 (atau 3xx tanpa redirect) tidak boleh diulang.
            webhook_delivery::mark_failed(delivery.id, next_attempts, Some(status_i32)).await?;
            Ok(DeliveryOutcome::FailedPermanent {
                attempts: next_attempts,
                response_code: Some(status_i32),
                reason: format!("Penerima menolak webhook dengan status HTTP {status_u16} (tanpa retry)."),
            })
        }
        Err(err) => {
            if let Some(delay_ms) = backoff_delay_ms_for_attempt(next_attempts) {
                let next_attempt_at = Timestamp::from_second(
                    now.as_second()
                        .saturating_add(i64::try_from(delay_ms / 1000).unwrap_or(1).max(1)),
                )
                .unwrap_or(now);
                webhook_delivery::mark_retry_pending(
                    delivery.id,
                    next_attempts,
                    None,
                    next_attempt_at,
                )
                .await?;
                return Ok(DeliveryOutcome::RetryScheduled {
                    attempts: next_attempts,
                    response_code: None,
                    delay_ms,
                });
            }

            webhook_delivery::mark_failed(delivery.id, next_attempts, None).await?;
            Ok(DeliveryOutcome::FailedPermanent {
                attempts: next_attempts,
                response_code: None,
                reason: format!("Gagal menghubungi target webhook setelah batas retry: {err}"),
            })
        }
    }
}

#[derive(Debug)]
pub enum WebhookInboundError {
    NotFound,
    Disabled(String),
    InvalidSignature(String),
    InvalidPayload(String),
    Crypto(CryptError),
    Internal(laravel::Error),
}

impl fmt::Display for WebhookInboundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("Integrasi tidak ditemukan."),
            Self::Disabled(msg)
            | Self::InvalidSignature(msg)
            | Self::InvalidPayload(msg) => f.write_str(msg),
            Self::Crypto(err) => write!(f, "kesalahan kriptografi webhook masuk: {err}"),
            Self::Internal(err) => write!(f, "kesalahan internal webhook masuk: {err}"),
        }
    }
}

impl std::error::Error for WebhookInboundError {}

impl From<CryptError> for WebhookInboundError {
    fn from(err: CryptError) -> Self {
        Self::Crypto(err)
    }
}

impl From<laravel::Error> for WebhookInboundError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<CredentialActionError> for WebhookInboundError {
    fn from(err: CredentialActionError) -> Self {
        match err {
            CredentialActionError::Crypto(c) => Self::Crypto(c),
            CredentialActionError::Internal(e) => Self::Internal(e),
            other => Self::InvalidPayload(other.to_string()),
        }
    }
}

/// Verifikasi pasangan header `X-Hub-Timestamp` (±300 detik) dan `X-Hub-Signature-256`
/// dengan dukungan rotasi zero-downtime ke `fallback_secret`.
pub fn verify_timestamped_hmac(
    secret: &str,
    fallback_secret: Option<&str>,
    timestamp_header: Option<&str>,
    signature_header: Option<&str>,
    body: &[u8],
    now_epoch: i64,
) -> Result<i64, String> {
    let Some(raw_ts) = timestamp_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err("Header `X-Hub-Timestamp` wajib disertakan.".to_owned());
    };
    let Some(raw_sig) = signature_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err("Header `X-Hub-Signature-256` wajib disertakan.".to_owned());
    };

    let ts = raw_ts
        .parse::<i64>()
        .map_err(|_| "Format header `X-Hub-Timestamp` tidak valid (detik Unix).".to_owned())?;

    if (now_epoch - ts).abs() > WEBHOOK_TIMESTAMP_TOLERANCE_SECS {
        return Err("Timestamp tanda tangan HMAC sudah kedaluwarsa (melebihi batas 300 detik).".to_owned());
    }

    let ok = verify_webhook_signature(secret, ts, body, raw_sig)
        || fallback_secret.is_some_and(|fb| verify_webhook_signature(fb, ts, body, raw_sig));

    if !ok {
        return Err("Tanda tangan `X-Hub-Signature-256` tidak valid.".to_owned());
    }

    Ok(ts)
}

/// Terima webhook masuk dari sistem eksternal (`POST /api/v1/webhooks/inbound/{code}`),
/// memverifikasi HMAC-SHA256 + timestamp, mencatat log & audit, dan opsional upsert record atau picu sync.
#[allow(clippy::too_many_lines)]
pub async fn receive_inbound_webhook(
    integration_code: &str,
    timestamp_header: Option<&str>,
    signature_header: Option<&str>,
    raw_body: &[u8],
    correlation_id: Option<&str>,
    ip: Option<IpAddr>,
    crypto_box: &CredentialBox,
) -> Result<Value, WebhookInboundError> {
    let integ = integration::find_by_code(integration_code.trim())
        .await?
        .ok_or(WebhookInboundError::NotFound)?;

    if integ.status == "disabled" {
        return Err(WebhookInboundError::Disabled(
            "Integrasi berstatus `disabled` sehingga tidak menerima webhook masuk.".to_owned(),
        ));
    }

    let secrets = credentials::load_secret_bag(crypto_box, integ.id).await?;
    let active_secret = secrets
        .get("webhook_secret")
        .or_else(|| secrets.get("signing_secret"));
    let fallback_secret = secrets
        .get_fallback("webhook_secret")
        .or_else(|| secrets.get_fallback("signing_secret"));

    let now_epoch = Timestamp::from(laravel::now()).as_second();
    let verification_res = match active_secret {
        Some(secret) => verify_timestamped_hmac(
            secret,
            fallback_secret,
            timestamp_header,
            signature_header,
            raw_body,
            now_epoch,
        ),
        None => Err(
            "Kredensial slot `webhook_secret` integrasi belum dikonfigurasi untuk verifikasi webhook masuk."
                .to_owned(),
        ),
    };

    if let Err(reason) = verification_res {
        let _ = integration_log::insert(&NewIntegrationLog {
            application_id: integ.application_id,
            integration_id: Some(integ.id),
            correlation_id: correlation_id.map(str::to_owned),
            phase: "webhook.inbound".to_owned(),
            request_meta: Some(json!({
                "integration_code": integ.code,
                "reason": reason,
            })),
            response_meta: None,
            duration_ms: Some(0),
            status: "rejected".to_owned(),
        })
        .await;

        return Err(WebhookInboundError::InvalidSignature(reason));
    }

    let payload: Value = serde_json::from_slice(raw_body).map_err(|_| {
        WebhookInboundError::InvalidPayload("Payload JSON webhook masuk tidak valid.".to_owned())
    })?;

    let event = payload
        .get("event")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("inbound.received")
        .to_owned();

    let requested_ep_code = payload
        .get("endpoint_code")
        .or_else(|| payload.get("endpoint"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut records_upserted = 0_u64;
    let mut records_failed = 0_u64;
    let mut triggered_sync_job_id: Option<Uuid> = None;

    if let Some(raw_records) = payload.get("records").and_then(Value::as_array) {
        let endpoints = integration_endpoint::list_by_integration(integ.id).await?;
        let target_ep = if let Some(ref ep_code) = requested_ep_code {
            endpoints.into_iter().find(|ep| ep.code == *ep_code)
        } else {
            endpoints.into_iter().find(|ep| ep.direction == "inbound")
        };

        if let Some(ep) = target_ep
            && let Some(ref resource) = ep.resource
        {
            let mappings = field_mapping::list_by_endpoint(ep.id).await?;
            let lookup_rows = value_lookup::list_by_integration(integ.id).await?;
            let lookups: HashMap<String, Value> = lookup_rows
                .into_iter()
                .map(|row| (row.name, row.mapping))
                .collect();

            for raw_item in raw_records {
                match mapper::apply_mappings(raw_item, &mappings, &lookups) {
                    Ok(mapped) => {
                        let source_updated_at = raw_item
                            .get("updated_at")
                            .and_then(Value::as_str)
                            .and_then(|s| s.trim().parse::<Timestamp>().ok());
                        resource_record::upsert_if_changed(&UpsertResourceInput {
                            integration_id: integ.id,
                            resource: resource.clone(),
                            external_id: mapped.external_id,
                            payload: mapped.payload,
                            checksum: mapped.checksum,
                            source_updated_at,
                            expires_at: None,
                        })
                        .await?;
                        records_upserted += 1;
                    }
                    Err(_) => {
                        records_failed += 1;
                    }
                }
            }
        }
    } else if payload
        .get("trigger_sync")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || requested_ep_code.is_some()
    {
        let endpoints = integration_endpoint::list_by_integration(integ.id).await?;
        let target_ep = if let Some(ref ep_code) = requested_ep_code {
            endpoints.into_iter().find(|ep| ep.code == *ep_code)
        } else {
            endpoints.into_iter().find(|ep| ep.direction == "inbound")
        };

        if let Some(ep) = target_ep {
            let idem_key = payload
                .get("idempotency_key")
                .or_else(|| payload.get("id"))
                .and_then(Value::as_str)
                .map(|s| format!("wh:{}:{s}", integ.code));
            if let Ok((job, _)) = sync::enqueue_sync_job(TriggerSyncInput {
                integration_id: integ.id,
                endpoint_code: ep.code,
                requested_by: integ.application_id,
                idempotency_key: idem_key,
                params: payload.get("params").cloned().unwrap_or_else(|| json!({})),
                priority: 0,
                correlation_id: correlation_id.map(str::to_owned),
            })
            .await
            {
                triggered_sync_job_id = Some(job.id);
            }
        }
    }

    let summary = json!({
        "accepted": true,
        "integration": integ.code,
        "event": event,
        "records_upserted": records_upserted,
        "records_failed": records_failed,
        "sync_job_id": triggered_sync_job_id,
    });

    integration_log::insert(&NewIntegrationLog {
        application_id: integ.application_id,
        integration_id: Some(integ.id),
        correlation_id: correlation_id.map(str::to_owned),
        phase: "webhook.inbound".to_owned(),
        request_meta: Some(json!({
            "integration_code": integ.code,
            "event": event,
        })),
        response_meta: Some(summary.clone()),
        duration_ms: Some(0),
        status: "accepted".to_owned(),
    })
    .await?;

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "external_webhook".to_owned(),
        actor_id: Some(integ.code.clone()),
        action: "webhook.inbound.accepted".to_owned(),
        target_type: "integration".to_owned(),
        target_id: integ.id.to_string(),
        changes: Some(summary.clone()),
        ip,
        correlation_id: correlation_id.map(str::to_owned),
    })
    .await;

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_signature_sign_and_verify_round_trip() {
        let secret = "webhook-secret-yang-cukup-panjang";
        let timestamp = 1_765_324_800_i64;
        let body = br#"{"event":"sync.completed","job_id":"01945abc"}"#;

        let header = sign_webhook_payload(secret, timestamp, body);
        assert!(header.starts_with("sha256="));
        assert_eq!(header.len(), 7 + 64);
        assert!(verify_webhook_signature(secret, timestamp, body, &header));
        assert!(!verify_webhook_signature("salah-secret-lain-1234", timestamp, body, &header));
        assert!(!verify_webhook_signature(secret, timestamp + 1, body, &header));
        assert!(!verify_webhook_signature(secret, timestamp, b"{}", &header));
        assert!(!verify_webhook_signature(secret, timestamp, body, "sha256=deadbeef"));
    }

    #[test]
    fn retryable_status_classification_matches_hub_fr_53() {
        assert!(!is_retryable_status(200));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(401));
        assert!(!is_retryable_status(403));
        assert!(!is_retryable_status(404));
        assert!(!is_retryable_status(422));
        assert!(is_retryable_status(408));
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(502));
        assert!(is_retryable_status(503));
    }
}
