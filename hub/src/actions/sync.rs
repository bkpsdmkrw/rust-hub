//! Use case pemicuan dan pengulangan pekerjaan sinkronisasi (Bagian G.8, I.1–I.4).

use std::fmt;

use laravel::db;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::jobs::run_sync::RunSyncJob;
use crate::models::sync_job::{self, NewSyncJob, SyncJob, SyncJobListQuery, SyncJobWithIntegration};
use crate::models::sync_job_item;
use crate::models::{integration, integration_endpoint};

#[derive(Debug, Clone)]
pub struct TriggerSyncInput {
    pub integration_id: Uuid,
    pub endpoint_code: String,
    pub requested_by: Option<Uuid>,
    pub idempotency_key: Option<String>,
    pub params: Value,
    pub priority: i32,
    pub correlation_id: Option<String>,
}

#[derive(Debug)]
pub enum SyncActionError {
    IntegrationNotFound,
    EndpointNotFound,
    UnsupportedDirection(String),
    JobNotFound,
    InvalidJobState(String),
    Internal(laravel::Error),
}

impl fmt::Display for SyncActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IntegrationNotFound => f.write_str("Integrasi tidak ditemukan."),
            Self::EndpointNotFound => f.write_str("Endpoint integrasi tidak ditemukan."),
            Self::UnsupportedDirection(dir) => {
                write!(f, "Endpoint dengan arah `{dir}` tidak dapat disinkronkan secara inbound.")
            }
            Self::JobNotFound => f.write_str("Pekerjaan sinkronisasi tidak ditemukan."),
            Self::InvalidJobState(status) => {
                write!(f, "Pekerjaan sinkronisasi berstatus `{status}` dan tidak dapat dilanjutkan.")
            }
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for SyncActionError {}

impl From<laravel::Error> for SyncActionError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

/// Catat dan antrekan pekerjaan sinkronisasi (inbound/outbound) dengan jaminan idempotensi per integrasi.
///
/// Mengembalikan `(job, true)` jika job baru dibuat dan dikirim ke antrean, atau `(existing, false)`
/// jika `idempotency_key` sudah pernah dipakai untuk integrasi yang sama.
pub async fn enqueue_sync_job(
    input: TriggerSyncInput,
) -> Result<(SyncJob, bool), SyncActionError> {
    let integration = integration::find_by_id(input.integration_id)
        .await?
        .ok_or(SyncActionError::IntegrationNotFound)?;

    let endpoint = integration_endpoint::find_by_code(integration.id, &input.endpoint_code)
        .await?
        .ok_or(SyncActionError::EndpointNotFound)?;

    if !matches!(endpoint.direction.as_str(), "inbound" | "outbound") {
        return Err(SyncActionError::UnsupportedDirection(endpoint.direction));
    }

    let idempotency_key = input
        .idempotency_key
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty());

    let params = if input.params.is_null() {
        Value::Object(Default::default())
    } else {
        input.params
    };

    let (job, created) = sync_job::create_or_find_by_idempotency_key(&NewSyncJob {
        id: Uuid::now_v7(),
        integration_id: integration.id,
        endpoint_code: endpoint.code,
        direction: endpoint.direction,
        priority: input.priority,
        idempotency_key,
        requested_by: input.requested_by,
        params,
    })
    .await?;

    if created {
        RunSyncJob {
            sync_job_id: job.id,
            correlation_id: input.correlation_id,
        }
        .dispatch()
        .await?;
    }

    Ok((job, created))
}

/// Kirim ulang `sync_jobs` yang berstatus `failed` atau `pending` agar dilanjutkan dari `cursor` terakhir.
pub async fn resume_sync_job(
    sync_job_id: Uuid,
    correlation_id: Option<String>,
) -> Result<SyncJob, SyncActionError> {
    let job = sync_job::find_by_id(sync_job_id)
        .await?
        .ok_or(SyncActionError::JobNotFound)?;

    match job.status.as_str() {
        "pending" | "failed" => {
            RunSyncJob {
                sync_job_id: job.id,
                correlation_id,
            }
            .dispatch()
            .await?;
            Ok(job)
        }
        other => Err(SyncActionError::InvalidJobState(other.to_owned())),
    }
}

/// Picu sync inbound atas nama aplikasi yang terautentikasi (isolasi ADR-004).
pub async fn trigger_sync_for_application(
    application_id: Uuid,
    integration_code: &str,
    endpoint_code: &str,
    idempotency_key: Option<String>,
    params: Value,
    correlation_id: Option<String>,
) -> Result<(SyncJob, bool), SyncActionError> {
    let integration = integration::find_visible_to_application(application_id, integration_code)
        .await?
        .ok_or(SyncActionError::IntegrationNotFound)?;

    enqueue_sync_job(TriggerSyncInput {
        integration_id: integration.id,
        endpoint_code: endpoint_code.to_owned(),
        requested_by: Some(application_id),
        idempotency_key,
        params,
        priority: 0,
        correlation_id,
    })
    .await
}

fn serialize_sync_job(item: &SyncJobWithIntegration) -> Value {
    let job = &item.job;
    let mut counts_json = job.parsed_counts().to_json();
    if let (Some(dst), Some(src)) = (counts_json.as_object_mut(), job.counts.as_object()) {
        for key in ["source_total", "total_discrepancy", "pages_skipped_detected"] {
            if let Some(val) = src.get(key) {
                dst.insert(key.to_owned(), val.clone());
            }
        }
    }

    json!({
        "id": job.id,
        "integration": item.integration_code,
        "integration_id": job.integration_id,
        "endpoint_code": job.endpoint_code,
        "direction": job.direction,
        "status": job.status,
        "attempt": job.attempt,
        "counts": counts_json,
        "idempotency_key": job.idempotency_key,
        "started_at": job.started_at.map(|ts| ts.to_string()),
        "finished_at": job.finished_at.map(|ts| ts.to_string()),
        "error_code": job.error_code,
        "error_message": job.error_message,
        "created_at": job.created_at.to_string(),
    })
}

/// Antrekan job sinkronisasi terjadwal secara idempoten per bucket interval (`HUB-FR-31`).
pub async fn dispatch_due_scheduled_syncs(now: Timestamp) -> Result<usize, SyncActionError> {
    let rows = db::query!(
        "SELECT id, application_id, code, config
         FROM integrations
         WHERE status = 'active'
           AND COALESCE((config->>'schedule_enabled')::boolean, false) = true
         ORDER BY code ASC"
    )
    .select()
    .await?;

    let mut dispatched = 0_usize;
    let now_secs = now.as_second().max(0);

    for row in rows {
        let integration_id: Uuid = row.try_get("id")?;
        let application_id: Option<Uuid> = row.try_get("application_id")?;
        let code: String = row.try_get("code")?;
        let config: Value = row.try_get("config")?;

        let interval_mins = config
            .get("schedule_interval_minutes")
            .and_then(Value::as_i64)
            .unwrap_or(60)
            .clamp(1, 10_080);
        let bucket = now_secs / (interval_mins * 60);

        let target_endpoint_code = config
            .get("schedule_endpoint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        // Parameter path/query untuk endpoint berparameter (mis. `/api/pegawai/{id}`).
        let mut schedule_params = config
            .get("schedule_params")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(obj) = schedule_params.as_object_mut() {
            obj.insert("scheduled".to_owned(), json!(true));
            obj.insert("bucket".to_owned(), json!(bucket));
        }

        let endpoints = integration_endpoint::list_by_integration(integration_id).await?;
        for ep in endpoints {
            if let Some(ref specific) = target_endpoint_code {
                if ep.code != *specific {
                    continue;
                }
            } else if ep.direction != "inbound" {
                continue;
            }

            let idempotency_key = format!("schedule:{code}:{}:{bucket}", ep.code);
            let (_, created) = enqueue_sync_job(TriggerSyncInput {
                integration_id,
                endpoint_code: ep.code,
                requested_by: application_id,
                idempotency_key: Some(idempotency_key),
                params: schedule_params.clone(),
                priority: -1,
                correlation_id: Some(format!("sched-{code}-{bucket}")),
            })
            .await?;

            if created {
                dispatched += 1;
            }
        }
    }

    Ok(dispatched)
}

/// Daftar sync job yang terlihat oleh aplikasi pemanggil (`GET /api/v1/sync-jobs`).
pub async fn list_sync_jobs_for_application(
    query: SyncJobListQuery,
) -> Result<Value, SyncActionError> {
    if let Some(ref code) = query.integration_code
        && integration::find_visible_to_application(query.application_id, code)
            .await?
            .is_none()
    {
        return Err(SyncActionError::IntegrationNotFound);
    }

    let page = query.page.max(1);
    let per_page = query.per_page.clamp(1, 100);
    let (items, total) = sync_job::paginate_visible(&query).await?;
    let last_page = u32::try_from(total.div_ceil(u64::from(per_page)).max(1)).unwrap_or(u32::MAX);
    let data: Vec<Value> = items.iter().map(serialize_sync_job).collect();

    Ok(json!({
        "data": data,
        "meta": {
            "page": page,
            "current_page": page,
            "per_page": per_page,
            "total": total,
            "last_page": last_page,
        }
    }))
}

/// Detail satu sync job milik/terlihat oleh aplikasi pemanggil (`GET /api/v1/sync-jobs/{id}`).
pub async fn get_sync_job_for_application(
    application_id: Uuid,
    job_id: Uuid,
) -> Result<Option<Value>, SyncActionError> {
    let Some(item) = sync_job::find_visible_by_id(application_id, job_id).await? else {
        return Ok(None);
    };

    let mut body = serialize_sync_job(&item);
    let counts = item.job.parsed_counts();
    if counts.failed > 0 {
        let failed_items = sync_job_item::list_by_job(job_id, Some("failed")).await?;
        if let Some(obj) = body.as_object_mut() {
            obj.insert("failed_items".to_owned(), json!(failed_items));
        }
    }

    Ok(Some(json!({ "data": body })))
}
