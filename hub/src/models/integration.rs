//! Model tabel `integrations` dengan isolasi kepemilikan `application_id` (ADR-004, ADR-013).

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Integration {
    pub id: Uuid,
    pub application_id: Option<Uuid>,
    pub adapter_key: String,
    pub code: String,
    pub name: String,
    pub category: String,
    pub base_url: Option<String>,
    pub auth_type: String,
    pub status: String,
    pub timeout_ms: i32,
    pub retry_policy: Value,
    pub config: Value,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct NewIntegration {
    pub id: Uuid,
    pub application_id: Option<Uuid>,
    pub adapter_key: String,
    pub code: String,
    pub name: String,
    pub category: String,
    pub base_url: Option<String>,
    pub auth_type: String,
    pub status: String,
    pub timeout_ms: i32,
    pub retry_policy: Value,
    pub config: Value,
}

fn from_row(row: &Row) -> laravel::Result<Integration> {
    Ok(Integration {
        id: row.try_get("id")?,
        application_id: row.try_get("application_id")?,
        adapter_key: row.try_get("adapter_key")?,
        code: row.try_get("code")?,
        name: row.try_get("name")?,
        category: row.try_get("category")?,
        base_url: row.try_get("base_url")?,
        auth_type: row.try_get("auth_type")?,
        status: row.try_get("status")?,
        timeout_ms: row.try_get("timeout_ms")?,
        retry_policy: row.try_get("retry_policy")?,
        config: row.try_get("config")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn insert(input: &NewIntegration) -> laravel::Result<Integration> {
    let id = input.id;
    let application_id = input.application_id;
    let adapter_key = &input.adapter_key;
    let code = &input.code;
    let name = &input.name;
    let category = &input.category;
    let base_url = input.base_url.as_deref();
    let auth_type = &input.auth_type;
    let status = &input.status;
    let timeout_ms = input.timeout_ms;
    let retry_policy = &input.retry_policy;
    let config = &input.config;

    let row = db::query!(
        "INSERT INTO integrations
         (id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config)
         VALUES ({id}, {application_id}, {adapter_key}, {code}, {name}, {category}, {base_url}, {auth_type}, {status}, {timeout_ms}, {retry_policy}, {config})
         RETURNING id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING integrations harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<Integration>> {
    let row = db::query!(
        "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
         FROM integrations
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_code(code: &str) -> laravel::Result<Option<Integration>> {
    let row = db::query!(
        "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
         FROM integrations
         WHERE code = {code}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

/// Ambil integrasi berdasarkan `code` yang boleh dilihat `application_id`
/// (milik aplikasi tersebut atau milik platform `application_id IS NULL`).
pub async fn find_visible_to_application(
    application_id: Uuid,
    code: &str,
) -> laravel::Result<Option<Integration>> {
    let row = db::query!(
        "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
         FROM integrations
         WHERE code = {code}
           AND (application_id = {application_id} OR application_id IS NULL)"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_visible_to_application(application_id: Uuid) -> laravel::Result<Vec<Integration>> {
    let rows = db::query!(
        "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
         FROM integrations
         WHERE application_id = {application_id} OR application_id IS NULL
         ORDER BY code ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn update_status(id: Uuid, status: &str) -> laravel::Result<Option<Integration>> {
    let row = db::query!(
        "UPDATE integrations
         SET status = {status}, updated_at = now()
         WHERE id = {id}
         RETURNING id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}
