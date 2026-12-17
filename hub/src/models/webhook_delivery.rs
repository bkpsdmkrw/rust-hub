//! Model tabel `webhook_deliveries` (status pengiriman, percobaan, dan jadwal retry webhook).

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WebhookDelivery {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub event: String,
    pub payload: Value,
    pub attempts: i32,
    pub response_code: Option<i32>,
    pub status: String,
    pub next_attempt_at: Option<Timestamp>,
    pub delivered_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct NewWebhookDelivery {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub event: String,
    pub payload: Value,
}

fn from_row(row: &Row) -> laravel::Result<WebhookDelivery> {
    Ok(WebhookDelivery {
        id: row.try_get("id")?,
        subscription_id: row.try_get("subscription_id")?,
        event: row.try_get("event")?,
        payload: row.try_get("payload")?,
        attempts: row.try_get("attempts")?,
        response_code: row.try_get("response_code")?,
        status: row.try_get("status")?,
        next_attempt_at: row.try_get("next_attempt_at")?,
        delivered_at: row.try_get("delivered_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(input: &NewWebhookDelivery) -> laravel::Result<WebhookDelivery> {
    let id = input.id;
    let subscription_id = input.subscription_id;
    let event = &input.event;
    let payload = &input.payload;

    let row = db::query!(
        "INSERT INTO webhook_deliveries
         (id, subscription_id, event, payload, status)
         VALUES ({id}, {subscription_id}, {event}, {payload}, 'pending')
         RETURNING id, subscription_id, event, payload, attempts, response_code, status, next_attempt_at, delivered_at, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING webhook_deliveries harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<WebhookDelivery>> {
    let row = db::query!(
        "SELECT id, subscription_id, event, payload, attempts, response_code, status, next_attempt_at, delivered_at, created_at
         FROM webhook_deliveries
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_id_for_application(
    application_id: Uuid,
    delivery_id: Uuid,
) -> laravel::Result<Option<WebhookDelivery>> {
    let row = db::query!(
        "SELECT d.id, d.subscription_id, d.event, d.payload, d.attempts, d.response_code, d.status,
                d.next_attempt_at, d.delivered_at, d.created_at
         FROM webhook_deliveries d
         JOIN webhook_subscriptions s ON s.id = d.subscription_id
         WHERE d.id = {delivery_id}
           AND s.application_id = {application_id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_by_subscription_for_application(
    application_id: Uuid,
    subscription_id: Uuid,
    limit: i64,
) -> laravel::Result<Vec<WebhookDelivery>> {
    let limit = limit.clamp(1, 200);
    let rows = db::query!(
        "SELECT d.id, d.subscription_id, d.event, d.payload, d.attempts, d.response_code, d.status,
                d.next_attempt_at, d.delivered_at, d.created_at
         FROM webhook_deliveries d
         JOIN webhook_subscriptions s ON s.id = d.subscription_id
         WHERE d.subscription_id = {subscription_id}
           AND s.application_id = {application_id}
         ORDER BY d.created_at DESC, d.id DESC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn mark_delivered(
    id: Uuid,
    attempts: i32,
    response_code: i32,
) -> laravel::Result<Option<WebhookDelivery>> {
    let row = db::query!(
        "UPDATE webhook_deliveries
         SET status = 'delivered',
             attempts = {attempts},
             response_code = {response_code},
             next_attempt_at = NULL,
             delivered_at = now()
         WHERE id = {id}
         RETURNING id, subscription_id, event, payload, attempts, response_code, status, next_attempt_at, delivered_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn mark_retry_pending(
    id: Uuid,
    attempts: i32,
    response_code: Option<i32>,
    next_attempt_at: Timestamp,
) -> laravel::Result<Option<WebhookDelivery>> {
    let row = db::query!(
        "UPDATE webhook_deliveries
         SET status = 'pending',
             attempts = {attempts},
             response_code = {response_code},
             next_attempt_at = {next_attempt_at}
         WHERE id = {id}
         RETURNING id, subscription_id, event, payload, attempts, response_code, status, next_attempt_at, delivered_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn mark_failed(
    id: Uuid,
    attempts: i32,
    response_code: Option<i32>,
) -> laravel::Result<Option<WebhookDelivery>> {
    let row = db::query!(
        "UPDATE webhook_deliveries
         SET status = 'failed',
             attempts = {attempts},
             response_code = {response_code},
             next_attempt_at = NULL
         WHERE id = {id}
         RETURNING id, subscription_id, event, payload, attempts, response_code, status, next_attempt_at, delivered_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_due_retries(
    now: Timestamp,
    limit: i64,
) -> laravel::Result<Vec<WebhookDelivery>> {
    let limit = limit.clamp(1, 200);
    let rows = db::query!(
        "SELECT id, subscription_id, event, payload, attempts, response_code, status,
                next_attempt_at, delivered_at, created_at
         FROM webhook_deliveries
         WHERE status = 'pending'
           AND next_attempt_at IS NOT NULL
           AND next_attempt_at <= {now}
         ORDER BY next_attempt_at ASC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}
