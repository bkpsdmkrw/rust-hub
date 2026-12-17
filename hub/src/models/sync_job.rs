//! Model tabel `sync_jobs` (antrean pekerjaan sinkronisasi, cursor, counts, idempotensi).

use laravel::db::{self, Row, Transaction};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::integrations::adapter::Cursor;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncCounts {
    pub read: u64,
    pub created: u64,
    pub updated: u64,
    pub skipped: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncTotalReport {
    pub source_total: Option<u64>,
    pub total_discrepancy: Option<i64>,
    pub pages_skipped_detected: bool,
}

#[must_use]
pub fn counts_to_json_with_report(counts: &SyncCounts, report: Option<&SyncTotalReport>) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("read".to_owned(), json!(counts.read));
    obj.insert("created".to_owned(), json!(counts.created));
    obj.insert("updated".to_owned(), json!(counts.updated));
    obj.insert("skipped".to_owned(), json!(counts.skipped));
    obj.insert("failed".to_owned(), json!(counts.failed));

    if let Some(rep) = report {
        if let Some(src_total) = rep.source_total {
            obj.insert("source_total".to_owned(), json!(src_total));
        }
        if let Some(diff) = rep.total_discrepancy {
            obj.insert("total_discrepancy".to_owned(), json!(diff));
        }
        obj.insert(
            "pages_skipped_detected".to_owned(),
            json!(rep.pages_skipped_detected),
        );
    }

    Value::Object(obj)
}

impl SyncCounts {
    #[must_use]
    pub fn from_json(value: &Value) -> Self {
        Self {
            read: value.get("read").and_then(Value::as_u64).unwrap_or(0),
            created: value.get("created").and_then(Value::as_u64).unwrap_or(0),
            updated: value.get("updated").and_then(Value::as_u64).unwrap_or(0),
            skipped: value.get("skipped").and_then(Value::as_u64).unwrap_or(0),
            failed: value.get("failed").and_then(Value::as_u64).unwrap_or(0),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "read": self.read,
            "created": self.created,
            "updated": self.updated,
            "skipped": self.skipped,
            "failed": self.failed,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncJob {
    pub id: Uuid,
    pub integration_id: Uuid,
    pub endpoint_code: String,
    pub direction: String,
    pub status: String,
    pub priority: i32,
    pub idempotency_key: Option<String>,
    pub requested_by: Option<Uuid>,
    pub params: Value,
    pub attempt: i32,
    pub counts: Value,
    pub cursor: Option<Value>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: Timestamp,
}

impl SyncJob {
    #[must_use]
    pub fn parsed_counts(&self) -> SyncCounts {
        SyncCounts::from_json(&self.counts)
    }

    #[must_use]
    pub fn source_total(&self) -> Option<u64> {
        self.counts.get("source_total").and_then(Value::as_u64)
    }

    #[must_use]
    pub fn pages_skipped_detected(&self) -> bool {
        self.counts
            .get("pages_skipped_detected")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn parsed_cursor(&self) -> Result<Option<Cursor>, serde_json::Error> {
        match &self.cursor {
            None | Some(Value::Null) => Ok(None),
            Some(val) => serde_json::from_value(val.clone()).map(Some),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewSyncJob {
    pub id: Uuid,
    pub integration_id: Uuid,
    pub endpoint_code: String,
    pub direction: String,
    pub priority: i32,
    pub idempotency_key: Option<String>,
    pub requested_by: Option<Uuid>,
    pub params: Value,
}

#[derive(Debug, Clone)]
pub struct SyncJobWithIntegration {
    pub job: SyncJob,
    pub integration_code: String,
}

#[derive(Debug, Clone)]
pub struct SyncJobListQuery {
    pub application_id: Uuid,
    pub status: Option<String>,
    pub integration_code: Option<String>,
    pub page: u32,
    pub per_page: u32,
}

fn from_row(row: &Row) -> laravel::Result<SyncJob> {
    Ok(SyncJob {
        id: row.try_get("id")?,
        integration_id: row.try_get("integration_id")?,
        endpoint_code: row.try_get("endpoint_code")?,
        direction: row.try_get("direction")?,
        status: row.try_get("status")?,
        priority: row.try_get("priority")?,
        idempotency_key: row.try_get("idempotency_key")?,
        requested_by: row.try_get("requested_by")?,
        params: row.try_get("params")?,
        attempt: row.try_get("attempt")?,
        counts: row.try_get("counts")?,
        cursor: row.try_get("cursor")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
        error_code: row.try_get("error_code")?,
        error_message: row.try_get("error_message")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(input: &NewSyncJob) -> laravel::Result<SyncJob> {
    let id = input.id;
    let integration_id = input.integration_id;
    let endpoint_code = &input.endpoint_code;
    let direction = &input.direction;
    let priority = input.priority;
    let idempotency_key = input.idempotency_key.as_deref();
    let requested_by = input.requested_by;
    let params = &input.params;

    let row = db::query!(
        "INSERT INTO sync_jobs
         (id, integration_id, endpoint_code, direction, priority, idempotency_key, requested_by, params)
         VALUES ({id}, {integration_id}, {endpoint_code}, {direction}, {priority}, {idempotency_key}, {requested_by}, {params})
         RETURNING id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING sync_jobs harus mengembalikan satu baris");

    from_row(&row)
}

/// Buat job baru atau kembalikan job yang sudah ada untuk `(integration_id, idempotency_key)`.
///
/// Mengembalikan `(job, true)` jika baru dibuat, atau `(existing, false)` jika bentrok idempotensi.
pub async fn create_or_find_by_idempotency_key(
    input: &NewSyncJob,
) -> laravel::Result<(SyncJob, bool)> {
    let Some(key) = input.idempotency_key.as_deref() else {
        return Ok((insert(input).await?, true));
    };

    let id = input.id;
    let integration_id = input.integration_id;
    let endpoint_code = &input.endpoint_code;
    let direction = &input.direction;
    let priority = input.priority;
    let requested_by = input.requested_by;
    let params = &input.params;

    let inserted = db::query!(
        "INSERT INTO sync_jobs
         (id, integration_id, endpoint_code, direction, priority, idempotency_key, requested_by, params)
         VALUES ({id}, {integration_id}, {endpoint_code}, {direction}, {priority}, {key}, {requested_by}, {params})
         ON CONFLICT (integration_id, idempotency_key)
         WHERE idempotency_key IS NOT NULL
         DO NOTHING
         RETURNING id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at"
    )
    .insert_returning()
    .await?;

    if let Some(row) = inserted {
        return Ok((from_row(&row)?, true));
    }

    let existing = find_by_idempotency_key(integration_id, key)
        .await?
        .expect("sync_job idempotency conflict harus memiliki baris yang sudah ada");
    Ok((existing, false))
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<SyncJob>> {
    let row = db::query!(
        "SELECT id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at
         FROM sync_jobs
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_idempotency_key(
    integration_id: Uuid,
    idempotency_key: &str,
) -> laravel::Result<Option<SyncJob>> {
    let row = db::query!(
        "SELECT id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at
         FROM sync_jobs
         WHERE integration_id = {integration_id}
           AND idempotency_key = {idempotency_key}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_by_integration(
    integration_id: Uuid,
    limit: i64,
) -> laravel::Result<Vec<SyncJob>> {
    let limit = limit.clamp(1, 200);
    let rows = db::query!(
        "SELECT id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at
         FROM sync_jobs
         WHERE integration_id = {integration_id}
         ORDER BY created_at DESC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

/// Transisi `pending`/`failed` → `running`, menaikkan `attempt` dan menjaga `counts` & `cursor` untuk resume.
pub async fn mark_running(id: Uuid) -> laravel::Result<Option<SyncJob>> {
    let row = db::query!(
        "UPDATE sync_jobs
         SET status = 'running',
             attempt = attempt + 1,
             started_at = COALESCE(started_at, now()),
             finished_at = NULL,
             error_code = NULL,
             error_message = NULL
         WHERE id = {id}
           AND status IN ('pending', 'failed')
         RETURNING id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn save_progress_tx(
    tx: &mut Transaction<'_>,
    id: Uuid,
    counts: &SyncCounts,
    cursor: Option<&Cursor>,
) -> laravel::Result<()> {
    save_progress_with_report_tx(tx, id, counts, None, cursor).await
}

pub async fn save_progress_with_report_tx(
    tx: &mut Transaction<'_>,
    id: Uuid,
    counts: &SyncCounts,
    report: Option<&SyncTotalReport>,
    cursor: Option<&Cursor>,
) -> laravel::Result<()> {
    let counts_json = counts_to_json_with_report(counts, report);
    let cursor_json = cursor.map(serde_json::to_value).transpose().map_err(|err| {
        laravel::Error::msg(format!("gagal menserialisasi cursor sync: {err}"))
    })?;

    db::query!(
        tx,
        "UPDATE sync_jobs
         SET counts = {counts_json},
             cursor = {cursor_json}
         WHERE id = {id}"
    )
    .update()
    .await?;

    Ok(())
}

pub async fn mark_finished(
    id: Uuid,
    status: &str,
    counts: &SyncCounts,
    cursor: Option<&Cursor>,
    error_code: Option<&str>,
    error_message: Option<&str>,
) -> laravel::Result<Option<SyncJob>> {
    mark_finished_with_report(id, status, counts, None, cursor, error_code, error_message).await
}

pub async fn mark_finished_with_report(
    id: Uuid,
    status: &str,
    counts: &SyncCounts,
    report: Option<&SyncTotalReport>,
    cursor: Option<&Cursor>,
    error_code: Option<&str>,
    error_message: Option<&str>,
) -> laravel::Result<Option<SyncJob>> {
    let counts_json = counts_to_json_with_report(counts, report);
    let cursor_json = cursor.map(serde_json::to_value).transpose().map_err(|err| {
        laravel::Error::msg(format!("gagal menserialisasi cursor sync: {err}"))
    })?;

    let row = db::query!(
        "UPDATE sync_jobs
         SET status = {status},
             counts = {counts_json},
             cursor = {cursor_json},
             finished_at = now(),
             error_code = {error_code},
             error_message = {error_message}
         WHERE id = {id}
         RETURNING id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn is_cancelled(id: Uuid) -> laravel::Result<bool> {
    let row = db::query!(
        "SELECT status = 'cancelled' AS is_cancelled
         FROM sync_jobs
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    Ok(row
        .map(|r| r.try_get::<bool>("is_cancelled"))
        .transpose()?
        .unwrap_or(false))
}

pub async fn cancel(id: Uuid) -> laravel::Result<Option<SyncJob>> {
    let row = db::query!(
        "UPDATE sync_jobs
         SET status = 'cancelled',
             finished_at = now()
         WHERE id = {id}
           AND status IN ('pending', 'running')
         RETURNING id, integration_id, endpoint_code, direction, status, priority, idempotency_key, requested_by, params, attempt, counts, cursor, started_at, finished_at, error_code, error_message, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_visible_by_id(
    application_id: Uuid,
    job_id: Uuid,
) -> laravel::Result<Option<SyncJobWithIntegration>> {
    let row = db::query!(
        "SELECT s.id, s.integration_id, s.endpoint_code, s.direction, s.status, s.priority,
                s.idempotency_key, s.requested_by, s.params, s.attempt, s.counts, s.cursor,
                s.started_at, s.finished_at, s.error_code, s.error_message, s.created_at,
                i.code AS integration_code
         FROM sync_jobs s
         JOIN integrations i ON i.id = s.integration_id
         WHERE s.id = {job_id}
           AND (
               i.application_id = {application_id}
               OR (i.application_id IS NULL AND (s.requested_by IS NULL OR s.requested_by = {application_id}))
           )"
    )
    .select_one()
    .await?;

    match row {
        Some(r) => {
            let integration_code: String = r.try_get("integration_code")?;
            Ok(Some(SyncJobWithIntegration {
                job: from_row(&r)?,
                integration_code,
            }))
        }
        None => Ok(None),
    }
}

pub async fn paginate_visible(
    query: &SyncJobListQuery,
) -> laravel::Result<(Vec<SyncJobWithIntegration>, u64)> {
    let application_id = query.application_id;
    let status = query.status.as_deref();
    let integration_code = query.integration_code.as_deref();
    let page = query.page.max(1);
    let per_page = query.per_page.clamp(1, 100);
    let limit = i64::from(per_page);
    let offset = i64::from(page - 1) * limit;

    let total_row = db::query!(
        "SELECT COUNT(*)::bigint AS total
         FROM sync_jobs s
         JOIN integrations i ON i.id = s.integration_id
         WHERE (
             i.application_id = {application_id}
             OR (i.application_id IS NULL AND (s.requested_by IS NULL OR s.requested_by = {application_id}))
         )
           AND (CAST({status} AS text) IS NULL OR s.status = CAST({status} AS text))
           AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))"
    )
    .select_one()
    .await?
    .expect("COUNT(*) sync_jobs harus mengembalikan satu baris");
    let total_i64: i64 = total_row.try_get("total")?;

    let rows = db::query!(
        "SELECT s.id, s.integration_id, s.endpoint_code, s.direction, s.status, s.priority,
                s.idempotency_key, s.requested_by, s.params, s.attempt, s.counts, s.cursor,
                s.started_at, s.finished_at, s.error_code, s.error_message, s.created_at,
                i.code AS integration_code
         FROM sync_jobs s
         JOIN integrations i ON i.id = s.integration_id
         WHERE (
             i.application_id = {application_id}
             OR (i.application_id IS NULL AND (s.requested_by IS NULL OR s.requested_by = {application_id}))
         )
           AND (CAST({status} AS text) IS NULL OR s.status = CAST({status} AS text))
           AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
         ORDER BY s.created_at DESC, s.id DESC
         LIMIT {limit} OFFSET {offset}"
    )
    .select()
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let integration_code: String = r.try_get("integration_code")?;
        out.push(SyncJobWithIntegration {
            job: from_row(r)?,
            integration_code,
        });
    }

    Ok((out, u64::try_from(total_i64).unwrap_or(0)))
}
