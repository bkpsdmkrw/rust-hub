//! Model tabel `sync_job_items` (rekam baris yang gagal/status per item pada `sync_jobs`).

use laravel::db::{self, Row, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncJobItem {
    pub id: i64,
    pub sync_job_id: Uuid,
    pub external_id: String,
    pub status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NewSyncJobItem {
    pub sync_job_id: Uuid,
    pub external_id: String,
    pub status: String,
    pub error_message: Option<String>,
}

fn from_row(row: &Row) -> laravel::Result<SyncJobItem> {
    Ok(SyncJobItem {
        id: row.try_get("id")?,
        sync_job_id: row.try_get("sync_job_id")?,
        external_id: row.try_get("external_id")?,
        status: row.try_get("status")?,
        error_message: row.try_get("error_message")?,
    })
}

pub async fn insert_batch_tx(
    tx: &mut Transaction<'_>,
    items: &[NewSyncJobItem],
) -> laravel::Result<usize> {
    if items.is_empty() {
        return Ok(0);
    }

    let items_json = serde_json::to_value(items).map_err(|err| {
        laravel::Error::msg(format!("gagal menserialisasi batch sync_job_items: {err}"))
    })?;

    let inserted = db::query!(
        tx,
        "INSERT INTO sync_job_items (sync_job_id, external_id, status, error_message)
         SELECT
             (x->>'sync_job_id')::uuid,
             x->>'external_id',
             x->>'status',
             x->>'error_message'
         FROM jsonb_array_elements(CAST({items_json} AS jsonb)) AS x"
    )
    .insert()
    .await?;

    Ok(usize::try_from(inserted.rows_affected()).unwrap_or(items.len()))
}

pub async fn list_by_job(
    sync_job_id: Uuid,
    status: Option<&str>,
) -> laravel::Result<Vec<SyncJobItem>> {
    let rows = match status {
        Some(status_filter) => {
            db::query!(
                "SELECT id, sync_job_id, external_id, status, error_message
                 FROM sync_job_items
                 WHERE sync_job_id = {sync_job_id}
                   AND status = {status_filter}
                 ORDER BY id ASC"
            )
            .select()
            .await?
        }
        None => {
            db::query!(
                "SELECT id, sync_job_id, external_id, status, error_message
                 FROM sync_job_items
                 WHERE sync_job_id = {sync_job_id}
                 ORDER BY id ASC"
            )
            .select()
            .await?
        }
    };

    rows.iter().map(from_row).collect()
}
