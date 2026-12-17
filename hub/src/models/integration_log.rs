//! Model tabel `integration_logs` (jejak eksekusi integrasi & sinkronisasi dengan `correlation_id`).

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IntegrationLog {
    pub id: i64,
    pub application_id: Option<Uuid>,
    pub integration_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub phase: String,
    pub request_meta: Option<Value>,
    pub response_meta: Option<Value>,
    pub duration_ms: Option<i32>,
    pub status: String,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct NewIntegrationLog {
    pub application_id: Option<Uuid>,
    pub integration_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub phase: String,
    pub request_meta: Option<Value>,
    pub response_meta: Option<Value>,
    pub duration_ms: Option<i32>,
    pub status: String,
}

fn from_row(row: &Row) -> laravel::Result<IntegrationLog> {
    Ok(IntegrationLog {
        id: row.try_get("id")?,
        application_id: row.try_get("application_id")?,
        integration_id: row.try_get("integration_id")?,
        correlation_id: row.try_get("correlation_id")?,
        phase: row.try_get("phase")?,
        request_meta: row.try_get("request_meta")?,
        response_meta: row.try_get("response_meta")?,
        duration_ms: row.try_get("duration_ms")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(input: &NewIntegrationLog) -> laravel::Result<IntegrationLog> {
    let application_id = input.application_id;
    let integration_id = input.integration_id;
    let correlation_id = input.correlation_id.as_deref();
    let phase = &input.phase;
    let request_meta = &input.request_meta;
    let response_meta = &input.response_meta;
    let duration_ms = input.duration_ms;
    let status = &input.status;

    let row = db::query!(
        "INSERT INTO integration_logs
         (application_id, integration_id, correlation_id, phase, request_meta, response_meta, duration_ms, status)
         VALUES ({application_id}, {integration_id}, {correlation_id}, {phase}, {request_meta}, {response_meta}, {duration_ms}, {status})
         RETURNING id, application_id, integration_id, correlation_id, phase, request_meta, response_meta, duration_ms, status, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING integration_logs harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn list_by_integration(
    integration_id: Uuid,
    limit: i64,
) -> laravel::Result<Vec<IntegrationLog>> {
    let limit = limit.clamp(1, 200);
    let rows = db::query!(
        "SELECT id, application_id, integration_id, correlation_id, phase, request_meta, response_meta, duration_ms, status, created_at
         FROM integration_logs
         WHERE integration_id = {integration_id}
         ORDER BY created_at DESC, id DESC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}
