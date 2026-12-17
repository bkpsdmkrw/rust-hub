//! Model tabel `webhook_subscriptions` dengan isolasi `application_id` dan rahasia terenkripsi.

use std::fmt;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::Serialize;
use uuid::Uuid;

use crate::crypto::Sealed;

#[derive(Clone, Serialize)]
pub struct WebhookSubscription {
    pub id: Uuid,
    pub application_id: Uuid,
    pub event: String,
    pub target_url: String,
    #[serde(skip_serializing)]
    pub secret_ciphertext: Vec<u8>,
    pub active: bool,
    pub created_at: Timestamp,
}

impl fmt::Debug for WebhookSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebhookSubscription")
            .field("id", &self.id)
            .field("application_id", &self.application_id)
            .field("event", &self.event)
            .field("target_url", &self.target_url)
            .field("secret_ciphertext", &"[redacted]")
            .field("active", &self.active)
            .field("created_at", &self.created_at)
            .finish()
    }
}

impl WebhookSubscription {
    #[must_use]
    pub fn as_sealed(&self) -> Sealed {
        Sealed {
            ciphertext: self.secret_ciphertext.clone(),
            key_version: String::new(),
        }
    }
}

#[derive(Clone)]
pub struct NewWebhookSubscription {
    pub id: Uuid,
    pub application_id: Uuid,
    pub event: String,
    pub target_url: String,
    pub secret_ciphertext: Vec<u8>,
    pub active: bool,
}

impl fmt::Debug for NewWebhookSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewWebhookSubscription")
            .field("id", &self.id)
            .field("application_id", &self.application_id)
            .field("event", &self.event)
            .field("target_url", &self.target_url)
            .field("secret_ciphertext", &"[redacted]")
            .field("active", &self.active)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct ActiveSubscriptionTarget {
    pub subscription: WebhookSubscription,
    pub application_code: String,
}

fn from_row(row: &Row) -> laravel::Result<WebhookSubscription> {
    Ok(WebhookSubscription {
        id: row.try_get("id")?,
        application_id: row.try_get("application_id")?,
        event: row.try_get("event")?,
        target_url: row.try_get("target_url")?,
        secret_ciphertext: row.try_get("secret_ciphertext")?,
        active: row.try_get("active")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(input: &NewWebhookSubscription) -> laravel::Result<WebhookSubscription> {
    let id = input.id;
    let application_id = input.application_id;
    let event = &input.event;
    let target_url = &input.target_url;
    let secret_ciphertext = &input.secret_ciphertext;
    let active = input.active;

    let row = db::query!(
        "INSERT INTO webhook_subscriptions
         (id, application_id, event, target_url, secret_ciphertext, active)
         VALUES ({id}, {application_id}, {event}, {target_url}, {secret_ciphertext}, {active})
         RETURNING id, application_id, event, target_url, secret_ciphertext, active, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING webhook_subscriptions harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<WebhookSubscription>> {
    let row = db::query!(
        "SELECT id, application_id, event, target_url, secret_ciphertext, active, created_at
         FROM webhook_subscriptions
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_id_for_application(
    application_id: Uuid,
    id: Uuid,
) -> laravel::Result<Option<WebhookSubscription>> {
    let row = db::query!(
        "SELECT id, application_id, event, target_url, secret_ciphertext, active, created_at
         FROM webhook_subscriptions
         WHERE id = {id}
           AND application_id = {application_id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_by_application(
    application_id: Uuid,
) -> laravel::Result<Vec<WebhookSubscription>> {
    let rows = db::query!(
        "SELECT id, application_id, event, target_url, secret_ciphertext, active, created_at
         FROM webhook_subscriptions
         WHERE application_id = {application_id}
         ORDER BY created_at DESC, id DESC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn list_active_for_event(
    event: &str,
) -> laravel::Result<Vec<ActiveSubscriptionTarget>> {
    let rows = db::query!(
        "SELECT ws.id, ws.application_id, ws.event, ws.target_url, ws.secret_ciphertext,
                ws.active, ws.created_at, a.code AS application_code
         FROM webhook_subscriptions ws
         JOIN applications a ON a.id = ws.application_id
         WHERE ws.event = {event}
           AND ws.active = true
           AND a.status = 'active'
         ORDER BY ws.created_at ASC"
    )
    .select()
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let application_code: String = row.try_get("application_code")?;
        out.push(ActiveSubscriptionTarget {
            subscription: from_row(row)?,
            application_code,
        });
    }
    Ok(out)
}

pub async fn list_active_for_event_and_application(
    application_id: Uuid,
    event: &str,
) -> laravel::Result<Vec<ActiveSubscriptionTarget>> {
    let rows = db::query!(
        "SELECT ws.id, ws.application_id, ws.event, ws.target_url, ws.secret_ciphertext,
                ws.active, ws.created_at, a.code AS application_code
         FROM webhook_subscriptions ws
         JOIN applications a ON a.id = ws.application_id
         WHERE ws.application_id = {application_id}
           AND ws.event = {event}
           AND ws.active = true
           AND a.status = 'active'
         ORDER BY ws.created_at ASC"
    )
    .select()
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let application_code: String = row.try_get("application_code")?;
        out.push(ActiveSubscriptionTarget {
            subscription: from_row(row)?,
            application_code,
        });
    }
    Ok(out)
}

pub async fn update_for_application(
    application_id: Uuid,
    id: Uuid,
    event: &str,
    target_url: &str,
    active: bool,
    new_secret_ciphertext: Option<&[u8]>,
) -> laravel::Result<Option<WebhookSubscription>> {
    let row = match new_secret_ciphertext {
        Some(secret_ciphertext) => {
            db::query!(
                "UPDATE webhook_subscriptions
                 SET event = {event},
                     target_url = {target_url},
                     active = {active},
                     secret_ciphertext = {secret_ciphertext}
                 WHERE id = {id}
                   AND application_id = {application_id}
                 RETURNING id, application_id, event, target_url, secret_ciphertext, active, created_at"
            )
            .update_returning()
            .await?
        }
        None => {
            db::query!(
                "UPDATE webhook_subscriptions
                 SET event = {event},
                     target_url = {target_url},
                     active = {active}
                 WHERE id = {id}
                   AND application_id = {application_id}
                 RETURNING id, application_id, event, target_url, secret_ciphertext, active, created_at"
            )
            .update_returning()
            .await?
        }
    };

    row.as_ref().map(from_row).transpose()
}

pub async fn delete_for_application(
    application_id: Uuid,
    id: Uuid,
) -> laravel::Result<bool> {
    let res = db::query!(
        "DELETE FROM webhook_subscriptions
         WHERE id = {id}
           AND application_id = {application_id}"
    )
    .delete()
    .await?;

    Ok(res > 0)
}
