//! Model tabel `audit_events` (jejak audit terpusat tanpa FK ke entitas, Bagian D.1 #5).
//!
//! Catatan retensi:
// TODO(O-05): Kebijakan retensi integration_logs dan data pribadi ASN menunggu keputusan BKPSDM + Diskominfo

use std::net::IpAddr;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::security::redaction;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditEvent {
    pub id: i64,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub action: String,
    pub target_type: String,
    pub target_id: String,
    pub changes: Option<Value>,
    pub ip: Option<String>,
    pub correlation_id: Option<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct NewAuditEvent {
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
pub struct AuditEventFilter {
    pub actor_type: Option<String>,
    pub actor_id: Option<String>,
    pub action: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub correlation_id: Option<String>,
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    pub page: u32,
    pub per_page: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AuditEventPage {
    pub items: Vec<AuditEvent>,
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub last_page: u32,
}

fn from_row(row: &Row) -> laravel::Result<AuditEvent> {
    Ok(AuditEvent {
        id: row.try_get("id")?,
        actor_type: row.try_get("actor_type")?,
        actor_id: row.try_get("actor_id")?,
        action: row.try_get("action")?,
        target_type: row.try_get("target_type")?,
        target_id: row.try_get("target_id")?,
        changes: row.try_get("changes")?,
        ip: row.try_get("ip")?,
        correlation_id: row.try_get("correlation_id")?,
        created_at: row.try_get("created_at")?,
    })
}

/// Sisipkan baris `audit_events` baru dengan redaksi otomatis pada field `changes`.
pub async fn insert(input: &NewAuditEvent) -> laravel::Result<AuditEvent> {
    let actor_type = input.actor_type.trim();
    let actor_id = input
        .actor_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let action = input.action.trim();
    let target_type = input.target_type.trim();
    let target_id = input.target_id.trim();
    let redacted_changes = input.changes.as_ref().map(redaction::redact_json);
    let ip_str = input.ip.map(|addr| addr.to_string());
    let ip_ref = ip_str.as_deref();
    let correlation_id = input
        .correlation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let row = db::query!(
        "INSERT INTO audit_events
         (actor_type, actor_id, action, target_type, target_id, changes, ip, correlation_id)
         VALUES ({actor_type}, {actor_id}, {action}, {target_type}, {target_id}, {redacted_changes}, CAST({ip_ref} AS inet), {correlation_id})
         RETURNING id, actor_type, actor_id, action, target_type, target_id, changes, host(ip)::text AS ip, correlation_id, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING audit_events harus mengembalikan satu baris");

    from_row(&row)
}

/// Ambil satu kejadian audit berdasarkan ID.
pub async fn find_by_id(id: i64) -> laravel::Result<Option<AuditEvent>> {
    let row = db::query!(
        "SELECT id, actor_type, actor_id, action, target_type, target_id, changes, host(ip)::text AS ip, correlation_id, created_at
         FROM audit_events
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

/// Daftar kejadian audit untuk satu target tertentu.
pub async fn list_for_target(
    target_type: &str,
    target_id: &str,
    limit: i64,
) -> laravel::Result<Vec<AuditEvent>> {
    let limit = limit.clamp(1, 200);
    let rows = db::query!(
        "SELECT id, actor_type, actor_id, action, target_type, target_id, changes, host(ip)::text AS ip, correlation_id, created_at
         FROM audit_events
         WHERE target_type = {target_type}
           AND target_id = {target_id}
         ORDER BY created_at DESC, id DESC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

/// Paginasi dan filter kejadian audit untuk portal admin dan auditor.
pub async fn paginate(filter: &AuditEventFilter) -> laravel::Result<AuditEventPage> {
    let actor_type = filter
        .actor_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let actor_id = filter
        .actor_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let action = filter
        .action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_type = filter
        .target_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target_id = filter
        .target_id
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
         FROM audit_events
         WHERE (CAST({actor_type} AS text) IS NULL OR actor_type = CAST({actor_type} AS text))
           AND (CAST({actor_id} AS text) IS NULL OR actor_id = CAST({actor_id} AS text))
           AND (CAST({action} AS text) IS NULL OR action = CAST({action} AS text))
           AND (CAST({target_type} AS text) IS NULL OR target_type = CAST({target_type} AS text))
           AND (CAST({target_id} AS text) IS NULL OR target_id = CAST({target_id} AS text))
           AND (CAST({correlation_id} AS text) IS NULL OR correlation_id = CAST({correlation_id} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR created_at <= CAST({to_ref} AS timestamptz))"
    )
    .select_one()
    .await?
    .expect("COUNT(*) audit_events harus mengembalikan satu baris");

    let total_i64: i64 = total_row.try_get("total")?;
    let total = u64::try_from(total_i64).unwrap_or(0);
    let last_page_u64 = total.div_ceil(u64::from(per_page)).max(1);
    let last_page = u32::try_from(last_page_u64).unwrap_or(u32::MAX);

    let rows = db::query!(
        "SELECT id, actor_type, actor_id, action, target_type, target_id, changes, host(ip)::text AS ip, correlation_id, created_at
         FROM audit_events
         WHERE (CAST({actor_type} AS text) IS NULL OR actor_type = CAST({actor_type} AS text))
           AND (CAST({actor_id} AS text) IS NULL OR actor_id = CAST({actor_id} AS text))
           AND (CAST({action} AS text) IS NULL OR action = CAST({action} AS text))
           AND (CAST({target_type} AS text) IS NULL OR target_type = CAST({target_type} AS text))
           AND (CAST({target_id} AS text) IS NULL OR target_id = CAST({target_id} AS text))
           AND (CAST({correlation_id} AS text) IS NULL OR correlation_id = CAST({correlation_id} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR created_at <= CAST({to_ref} AS timestamptz))
         ORDER BY created_at DESC, id DESC
         LIMIT {limit} OFFSET {offset}"
    )
    .select()
    .await?;

    let items = rows.iter().map(from_row).collect::<laravel::Result<Vec<_>>>()?;

    Ok(AuditEventPage {
        items,
        total,
        page,
        per_page,
        last_page,
    })
}
