//! Use case audit terpusat dan query log teredaksi untuk portal admin (T05).
//!
// TODO(O-05): Kebijakan retensi integration_logs dan data pribadi ASN menunggu keputusan BKPSDM + Diskominfo

use std::net::IpAddr;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::models::audit_event::{
    self, AuditEvent, AuditEventFilter, AuditEventPage, NewAuditEvent,
};
use crate::models::integration_log::IntegrationLog;
use crate::security::redaction;

#[derive(Debug, Clone)]
pub struct RecordAuditEventInput {
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub changes: Option<Value>,
    pub ip: Option<IpAddr>,
    pub correlation_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct IntegrationLogFilter {
    pub integration_id: Option<Uuid>,
    pub application_id: Option<Uuid>,
    pub phase: Option<String>,
    pub status: Option<String>,
    pub correlation_id: Option<String>,
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    pub page: u32,
    pub per_page: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IntegrationLogPage {
    pub items: Vec<IntegrationLog>,
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub last_page: u32,
}

/// Catat satu kejadian audit ke `audit_events` dengan redaksi terpusat pada `changes`.
pub async fn record_audit_event(input: RecordAuditEventInput) -> laravel::Result<AuditEvent> {
    let redacted_changes = input.changes.as_ref().map(redaction::redact_json);

    audit_event::insert(&NewAuditEvent {
        actor_type: input.actor_type,
        actor_id: input.actor_id,
        action: input.action,
        target_type: input.target_type,
        target_id: input.target_id,
        changes: redacted_changes,
        ip: input.ip,
        correlation_id: input.correlation_id,
    })
    .await
}

/// Hitung diff `{"field": {"from": ..., "to": ...}}` teredaksi dan catat ke `audit_events`.
#[allow(clippy::too_many_arguments)]
pub async fn record_diff_audit_event(
    actor_type: &str,
    actor_id: Option<&str>,
    action: &str,
    target_type: &str,
    target_id: &str,
    before: &Value,
    after: &Value,
    ip: Option<IpAddr>,
    correlation_id: Option<&str>,
) -> laravel::Result<AuditEvent> {
    let changes = redaction::compute_redacted_diff(before, after);
    record_audit_event(RecordAuditEventInput {
        actor_type: actor_type.to_owned(),
        actor_id: actor_id.map(str::to_owned),
        action: action.to_owned(),
        target_type: target_type.to_owned(),
        target_id: target_id.to_owned(),
        changes,
        ip,
        correlation_id: correlation_id.map(str::to_owned),
    })
    .await
}

/// Query daftar `audit_events` terpaginasi dengan filter aktor, aksi, target, dan rentang tanggal.
pub async fn query_audit_events(filter: AuditEventFilter) -> laravel::Result<AuditEventPage> {
    audit_event::paginate(&filter).await
}

/// Ambil daftar kejadian audit terbaru untuk satu entitas target.
pub async fn list_target_audit_events(
    target_type: &str,
    target_id: &str,
    limit: i64,
) -> laravel::Result<Vec<AuditEvent>> {
    audit_event::list_for_target(target_type, target_id, limit).await
}

fn integration_log_from_row(row: &Row) -> laravel::Result<IntegrationLog> {
    let request_meta: Option<Value> = row.try_get("request_meta")?;
    let response_meta: Option<Value> = row.try_get("response_meta")?;

    Ok(IntegrationLog {
        id: row.try_get("id")?,
        application_id: row.try_get("application_id")?,
        integration_id: row.try_get("integration_id")?,
        correlation_id: row.try_get("correlation_id")?,
        phase: row.try_get("phase")?,
        request_meta: request_meta.as_ref().map(redaction::redact_json),
        response_meta: response_meta.as_ref().map(redaction::redact_json),
        duration_ms: row.try_get("duration_ms")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
    })
}

/// Query `integration_logs` terpaginasi dan teredaksi untuk layar Log Portal Admin.
pub async fn query_integration_logs(
    filter: IntegrationLogFilter,
) -> laravel::Result<IntegrationLogPage> {
    let integration_id = filter.integration_id;
    let application_id = filter.application_id;
    let phase = filter
        .phase
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status = filter
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let correlation_id = filter
        .correlation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let from_str = filter.from.map(|ts| ts.to_string());
    let from_ref = from_str.as_deref();
    let to_str = filter.to.map(|ts| ts.to_string());
    let to_ref = to_str.as_deref();

    let page = filter.page.max(1);
    let per_page = if filter.per_page == 0 {
        25
    } else {
        filter.per_page.clamp(1, 100)
    };
    let limit = i64::from(per_page);
    let offset = i64::from(page - 1) * limit;

    let total_row = db::query!(
        "SELECT COUNT(*)::bigint AS total
         FROM integration_logs
         WHERE (CAST({integration_id} AS uuid) IS NULL OR integration_id = CAST({integration_id} AS uuid))
           AND (CAST({application_id} AS uuid) IS NULL OR application_id = CAST({application_id} AS uuid))
           AND (CAST({phase} AS text) IS NULL OR phase = CAST({phase} AS text))
           AND (CAST({status} AS text) IS NULL OR status = CAST({status} AS text))
           AND (CAST({correlation_id} AS text) IS NULL OR correlation_id = CAST({correlation_id} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR created_at <= CAST({to_ref} AS timestamptz))"
    )
    .select_one()
    .await?
    .expect("COUNT(*) integration_logs harus mengembalikan satu baris");

    let total_i64: i64 = total_row.try_get("total")?;
    let total = u64::try_from(total_i64).unwrap_or(0);
    let last_page_u64 = total.div_ceil(u64::from(per_page)).max(1);
    let last_page = u32::try_from(last_page_u64).unwrap_or(u32::MAX);

    let rows = db::query!(
        "SELECT id, application_id, integration_id, correlation_id, phase, request_meta, response_meta, duration_ms, status, created_at
         FROM integration_logs
         WHERE (CAST({integration_id} AS uuid) IS NULL OR integration_id = CAST({integration_id} AS uuid))
           AND (CAST({application_id} AS uuid) IS NULL OR application_id = CAST({application_id} AS uuid))
           AND (CAST({phase} AS text) IS NULL OR phase = CAST({phase} AS text))
           AND (CAST({status} AS text) IS NULL OR status = CAST({status} AS text))
           AND (CAST({correlation_id} AS text) IS NULL OR correlation_id = CAST({correlation_id} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR created_at <= CAST({to_ref} AS timestamptz))
         ORDER BY created_at DESC, id DESC
         LIMIT {limit} OFFSET {offset}"
    )
    .select()
    .await?;

    let items = rows
        .iter()
        .map(integration_log_from_row)
        .collect::<laravel::Result<Vec<_>>>()?;

    Ok(IntegrationLogPage {
        items,
        total,
        page,
        per_page,
        last_page,
    })
}
