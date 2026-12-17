//! Mesin eksekusi sinkronisasi: tarik per halaman, staging mapping, terapkan batch, dan simpan cursor.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use laravel::db;
use laravel::http::client::Client;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::actions::credentials::{self, CredentialActionError};
use crate::crypto::CredentialBox;
use crate::integrations::adapter::{AdapterContext, AdapterError, CanonicalRecord, Cursor};
use crate::integrations::registry::AdapterRegistry;
use crate::models::integration_log::{self, NewIntegrationLog};
use crate::models::resource_record::{self, UpsertResourceInput};
use crate::models::sync_job::{self, SyncCounts, SyncJob, SyncTotalReport};
use crate::models::sync_job_item::{self, NewSyncJobItem};
use crate::models::{field_mapping, integration, integration_endpoint, value_lookup};
use crate::sync::mapper;

#[derive(Debug, Clone, Default)]
pub struct SyncOptions {
    pub correlation_id: Option<String>,
}

/// Kebijakan retry dinamis per integrasi (`integrations.retry_policy`, Bagian I.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub backoff_ms: Vec<u64>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            backoff_ms: vec![1_000, 5_000, 30_000],
        }
    }
}

impl RetryPolicy {
    #[must_use]
    pub fn from_json(value: &Value) -> Self {
        let default = Self::default();
        let max_retries = value
            .get("max")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .map_or(default.max_retries, |n| n.min(10));

        let backoff_ms: Vec<u64> = value
            .get("backoff_ms")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_u64)
                    .filter(|ms| *ms > 0)
                    .collect()
            })
            .filter(|list: &Vec<u64>| !list.is_empty())
            .unwrap_or(default.backoff_ms);

        Self {
            max_retries,
            backoff_ms,
        }
    }

    /// Hitung jeda retry (ms) untuk nomor percobaan yang gagal (`attempt_number` berbasis 1).
    ///
    /// Mengembalikan `None` ketika kuota retry telah habis (`attempt_number > max_retries`).
    #[must_use]
    pub fn backoff_for_failed_attempt(&self, attempt_number: u32) -> Option<u64> {
        if attempt_number == 0 || attempt_number > self.max_retries {
            return None;
        }
        let idx = usize::try_from(attempt_number - 1).unwrap_or(0);
        self.backoff_ms
            .get(idx)
            .or_else(|| self.backoff_ms.last())
            .copied()
    }
}

#[derive(Debug)]
pub enum SyncError {
    JobNotFound(Uuid),
    InvalidJobState { id: Uuid, status: String },
    IntegrationNotFound(Uuid),
    EndpointNotFound {
        integration_id: Uuid,
        endpoint_code: String,
    },
    MissingEndpointResource(String),
    UnsupportedDirection(String),
    AdapterNotRegistered(String),
    Credentials(CredentialActionError),
    Adapter(AdapterError),
    InvalidCursor(String),
    Database(laravel::Error),
}

impl SyncError {
    /// Hanya kegagalan sementara pada adapter (timeout, 5xx, 429, koneksi putus)
    /// yang boleh diulang worker (Bagian I.2).
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Adapter(err) => err.is_retryable(),
            Self::JobNotFound(_)
            | Self::InvalidJobState { .. }
            | Self::IntegrationNotFound(_)
            | Self::EndpointNotFound { .. }
            | Self::MissingEndpointResource(_)
            | Self::UnsupportedDirection(_)
            | Self::AdapterNotRegistered(_)
            | Self::Credentials(_)
            | Self::InvalidCursor(_)
            | Self::Database(_) => false,
        }
    }

    #[must_use]
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::JobNotFound(_) => "sync_job_not_found",
            Self::InvalidJobState { .. } => "invalid_job_state",
            Self::IntegrationNotFound(_) => "integration_not_found",
            Self::EndpointNotFound { .. } => "endpoint_not_found",
            Self::MissingEndpointResource(_) => "missing_endpoint_resource",
            Self::UnsupportedDirection(_) => "unsupported_direction",
            Self::AdapterNotRegistered(_) => "adapter_not_registered",
            Self::Credentials(_) => "credentials_error",
            Self::Adapter(err) => match err {
                AdapterError::MissingSecret(_) => "missing_secret",
                AdapterError::InvalidConfig(_) => "invalid_config",
                AdapterError::UnsupportedOperation(_) => "unsupported_operation",
                AdapterError::AuthFailed(_) => "adapter_auth_failed",
                AdapterError::Http { .. } => "adapter_http_error",
                AdapterError::Decode(_) => "adapter_decode_error",
            },
            Self::InvalidCursor(_) => "invalid_cursor",
            Self::Database(_) => "database_error",
        }
    }
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::JobNotFound(id) => write!(f, "sync job `{id}` tidak ditemukan"),
            Self::InvalidJobState { id, status } => {
                write!(f, "sync job `{id}` berada pada status `{status}` dan tidak dapat dijalankan")
            }
            Self::IntegrationNotFound(id) => write!(f, "integrasi `{id}` tidak ditemukan"),
            Self::EndpointNotFound {
                integration_id,
                endpoint_code,
            } => write!(
                f,
                "endpoint `{endpoint_code}` pada integrasi `{integration_id}` tidak ditemukan"
            ),
            Self::MissingEndpointResource(code) => {
                write!(f, "endpoint `{code}` tidak memiliki nama resource kanonis")
            }
            Self::UnsupportedDirection(dir) => {
                write!(f, "arah sinkronisasi `{dir}` tidak didukung oleh worker inbound")
            }
            Self::AdapterNotRegistered(key) => {
                write!(f, "adapter `{key}` tidak terdaftar di registri")
            }
            Self::Credentials(err) => write!(f, "gagal membuka kredensial integrasi: {err}"),
            Self::Adapter(err) => write!(f, "{err}"),
            Self::InvalidCursor(msg) => write!(f, "cursor sinkronisasi tidak valid: {msg}"),
            Self::Database(err) => write!(f, "kesalahan database sinkronisasi: {err}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<laravel::Error> for SyncError {
    fn from(err: laravel::Error) -> Self {
        Self::Database(err)
    }
}

impl From<CredentialActionError> for SyncError {
    fn from(err: CredentialActionError) -> Self {
        Self::Credentials(err)
    }
}

impl From<AdapterError> for SyncError {
    fn from(err: AdapterError) -> Self {
        Self::Adapter(err)
    }
}

pub struct SyncEngine;

impl SyncEngine {
    /// Jalankan satu `sync_jobs` hingga selesai, partial, dibatalkan, atau gagal (menyimpan cursor terakhir).
    pub async fn run_job(
        job_id: Uuid,
        registry: &AdapterRegistry,
        crypto_box: &CredentialBox,
        http: Client,
        options: SyncOptions,
    ) -> Result<SyncJob, SyncError> {
        let initial_job = sync_job::find_by_id(job_id)
            .await?
            .ok_or(SyncError::JobNotFound(job_id))?;

        match initial_job.status.as_str() {
            "succeeded" | "partial" | "cancelled" => return Ok(initial_job),
            "running" => {
                return Err(SyncError::InvalidJobState {
                    id: job_id,
                    status: initial_job.status,
                });
            }
            "pending" | "failed" => {}
            other => {
                return Err(SyncError::InvalidJobState {
                    id: job_id,
                    status: other.to_owned(),
                });
            }
        }

        let Some(running_job) = sync_job::mark_running(job_id).await? else {
            let current = sync_job::find_by_id(job_id)
                .await?
                .ok_or(SyncError::JobNotFound(job_id))?;
            return Err(SyncError::InvalidJobState {
                id: job_id,
                status: current.status,
            });
        };

        let started = Instant::now();
        let correlation_id = options
            .correlation_id
            .unwrap_or_else(|| format!("sync-{job_id}"));
        let integration_id = running_job.integration_id;
        let endpoint_code = running_job.endpoint_code.clone();
        let attempt = running_job.attempt;

        let mut counts = running_job.parsed_counts();
        let mut cursor = match running_job.parsed_cursor() {
            Ok(c) => c,
            Err(err) => {
                let sync_err = SyncError::InvalidCursor(err.to_string());
                return Err(Self::fail_and_log(
                    job_id,
                    integration_id,
                    &endpoint_code,
                    &correlation_id,
                    started,
                    &counts,
                    None,
                    sync_err,
                )
                .await);
            }
        };

        integration_log::insert(&NewIntegrationLog {
            application_id: running_job.requested_by,
            integration_id: Some(integration_id),
            correlation_id: Some(correlation_id.clone()),
            phase: "sync.started".to_owned(),
            request_meta: Some(json!({
                "sync_job_id": job_id,
                "endpoint_code": endpoint_code,
                "direction": running_job.direction,
                "attempt": attempt,
                "resumed_cursor": cursor,
            })),
            response_meta: None,
            duration_ms: Some(0),
            status: "running".to_owned(),
        })
        .await?;

        let setup = match Self::load_execution_context(
            &running_job,
            registry,
            crypto_box,
        )
        .await
        {
            Ok(ctx) => ctx,
            Err(sync_err) => {
                return Err(Self::fail_and_log(
                    job_id,
                    integration_id,
                    &endpoint_code,
                    &correlation_id,
                    started,
                    &counts,
                    cursor.as_ref(),
                    sync_err,
                )
                .await);
            }
        };

        if running_job.direction == "outbound" {
            return Self::run_outbound_job(
                &running_job,
                setup,
                http,
                &correlation_id,
                started,
                counts,
                cursor,
            )
            .await;
        }

        let mut prev_cursor: Option<Cursor>;
        let mut latest_total_reported: Option<u64> = running_job.source_total();

        loop {
            if sync_job::is_cancelled(job_id).await? {
                let _ = integration_log::insert(&NewIntegrationLog {
                    application_id: running_job.requested_by,
                    integration_id: Some(integration_id),
                    correlation_id: Some(correlation_id.clone()),
                    phase: "sync.cancelled".to_owned(),
                    request_meta: None,
                    response_meta: Some(json!({
                        "sync_job_id": job_id,
                        "counts": counts,
                        "cursor": cursor,
                    })),
                    duration_ms: Some(elapsed_ms(started)),
                    status: "cancelled".to_owned(),
                })
                .await;

                return sync_job::find_by_id(job_id)
                    .await?
                    .ok_or(SyncError::JobNotFound(job_id));
            }

            prev_cursor = cursor.clone();
            let ctx = AdapterContext {
                integration: setup.integration.clone(),
                secrets: setup.secrets.clone(),
                endpoint: setup.endpoint.clone(),
                params: running_job.params.clone(),
                pagination: cursor.clone(),
                http: http.clone(),
            };

            let output = match setup.adapter.fetch(ctx).await {
                Ok(out) => out,
                Err(adapter_err) => {
                    let sync_err = SyncError::Adapter(adapter_err);
                    return Err(Self::fail_and_log(
                        job_id,
                        integration_id,
                        &endpoint_code,
                        &correlation_id,
                        started,
                        &counts,
                        cursor.as_ref(),
                        sync_err,
                    )
                    .await);
                }
            };

            if output.total_reported.is_some() {
                latest_total_reported = output.total_reported;
            }

            let page_read = u64::try_from(output.records.len()).unwrap_or(0);
            let mut staged_valid: Vec<UpsertResourceInput> =
                Vec::with_capacity(output.records.len());
            let mut staged_failed: Vec<NewSyncJobItem> = Vec::new();

            for (idx, raw) in output.records.iter().enumerate() {
                match mapper::apply_mappings(&raw.data, &setup.mappings, &setup.lookups) {
                    Ok(mapped) => {
                        let source_updated_at = extract_source_updated_at(&raw.data);
                        staged_valid.push(UpsertResourceInput {
                            integration_id,
                            resource: setup.resource.clone(),
                            external_id: mapped.external_id,
                            payload: mapped.payload,
                            checksum: mapped.checksum,
                            source_updated_at,
                            expires_at: setup.expires_at,
                        });
                    }
                    Err(map_err) => {
                        let fallback_ext_id = raw
                            .external_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .or_else(|| extract_fallback_id(&raw.data))
                            .unwrap_or_else(|| format!("row:{idx}"));
                        staged_failed.push(NewSyncJobItem {
                            sync_job_id: job_id,
                            external_id: fallback_ext_id,
                            status: "failed".to_owned(),
                            error_message: Some(map_err.to_string()),
                        });
                    }
                }
            }

            let next_cursor = if output.exhausted {
                None
            } else {
                output.next_cursor
            };

            if !output.exhausted && next_cursor.is_some() && next_cursor == prev_cursor {
                let sync_err = SyncError::Adapter(AdapterError::InvalidConfig(
                    "cursor tidak maju di antara halaman".to_owned(),
                ));
                return Err(Self::fail_and_log(
                    job_id,
                    integration_id,
                    &endpoint_code,
                    &correlation_id,
                    started,
                    &counts,
                    cursor.as_ref(),
                    sync_err,
                )
                .await);
            }

            let mut next_counts = counts;
            next_counts.read += page_read;
            next_counts.failed += u64::try_from(staged_failed.len()).unwrap_or(0);

            let resource_ref = &setup.resource;
            let batch_result = db::transaction(async |tx| {
                let batch_counts = resource_record::upsert_batch_tx(
                    tx,
                    integration_id,
                    resource_ref,
                    &staged_valid,
                )
                .await?;
                sync_job_item::insert_batch_tx(tx, &staged_failed).await?;

                let mut updated_counts = next_counts;
                updated_counts.created += batch_counts.created;
                updated_counts.updated += batch_counts.updated;
                updated_counts.skipped += batch_counts.skipped;

                sync_job::save_progress_tx(tx, job_id, &updated_counts, next_cursor.as_ref())
                    .await?;

                Ok(updated_counts)
            })
            .await;

            match batch_result {
                Ok(committed_counts) => {
                    counts = committed_counts;
                    cursor = next_cursor;
                }
                Err(db_err) => {
                    let sync_err = SyncError::Database(db_err);
                    return Err(Self::fail_and_log(
                        job_id,
                        integration_id,
                        &endpoint_code,
                        &correlation_id,
                        started,
                        &counts,
                        cursor.as_ref(),
                        sync_err,
                    )
                    .await);
                }
            }

            if output.exhausted || cursor.is_none() {
                break;
            }
        }

        let final_status = if counts.failed > 0 {
            "partial"
        } else {
            "succeeded"
        };

        let is_unfiltered = running_job
            .params
            .get("updated_since")
            .is_none_or(Value::is_null);
        let total_report = latest_total_reported.map(|src_total| {
            let discrepancy = i64::try_from(counts.read)
                .unwrap_or(i64::MAX)
                .saturating_sub(i64::try_from(src_total).unwrap_or(i64::MAX));
            let pages_skipped_detected = is_unfiltered && counts.read < src_total;
            SyncTotalReport {
                source_total: Some(src_total),
                total_discrepancy: Some(discrepancy),
                pages_skipped_detected,
            }
        });

        if let Some(ref rep) = total_report
            && rep.pages_skipped_detected
        {
            let _ = integration_log::insert(&NewIntegrationLog {
                application_id: running_job.requested_by,
                integration_id: Some(integration_id),
                correlation_id: Some(correlation_id.clone()),
                phase: "sync.total_mismatch".to_owned(),
                request_meta: Some(json!({
                    "sync_job_id": job_id,
                    "endpoint_code": endpoint_code,
                })),
                response_meta: Some(json!({
                    "read": counts.read,
                    "source_total": rep.source_total,
                    "total_discrepancy": rep.total_discrepancy,
                })),
                duration_ms: Some(elapsed_ms(started)),
                status: "warning".to_owned(),
            })
            .await;
        }

        let finished = sync_job::mark_finished_with_report(
            job_id,
            final_status,
            &counts,
            total_report.as_ref(),
            None,
            None,
            None,
        )
        .await?
        .ok_or(SyncError::JobNotFound(job_id))?;

        integration_log::insert(&NewIntegrationLog {
            application_id: running_job.requested_by,
            integration_id: Some(integration_id),
            correlation_id: Some(correlation_id),
            phase: "sync.completed".to_owned(),
            request_meta: Some(json!({
                "sync_job_id": job_id,
                "endpoint_code": endpoint_code,
                "resource": setup.resource,
                "attempt": attempt,
            })),
            response_meta: Some(json!({
                "status": final_status,
                "counts": finished.counts,
            })),
            duration_ms: Some(elapsed_ms(started)),
            status: final_status.to_owned(),
        })
        .await?;

        let _ = crate::actions::webhooks::trigger_sync_completed(
            &setup.integration,
            &finished,
            &setup.resource,
        )
        .await;
        let _ = crate::actions::webhooks::check_and_trigger_degraded(integration_id).await;

        Ok(finished)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_outbound_job(
        running_job: &SyncJob,
        setup: ExecutionSetup,
        http: Client,
        correlation_id: &str,
        started: Instant,
        mut counts: SyncCounts,
        mut cursor: Option<Cursor>,
    ) -> Result<SyncJob, SyncError> {
        let job_id = running_job.id;
        let integration_id = running_job.integration_id;
        let endpoint_code = running_job.endpoint_code.clone();
        let attempt = running_job.attempt;

        let default_limit = setup
            .integration
            .config
            .get("page_size")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(50)
            .clamp(1, 100);

        let mut offset = match cursor.take() {
            None => 0_u64,
            Some(Cursor::Offset { offset, .. }) => offset,
            Some(_) => {
                let sync_err = SyncError::InvalidCursor(
                    "job outbound hanya mendukung cursor offset".to_owned(),
                );
                return Err(Self::fail_and_log(
                    job_id,
                    integration_id,
                    &endpoint_code,
                    correlation_id,
                    started,
                    &counts,
                    None,
                    sync_err,
                )
                .await);
            }
        };

        let inline_records = running_job
            .params
            .get("records")
            .and_then(Value::as_array)
            .cloned();

        loop {
            if sync_job::is_cancelled(job_id).await? {
                return sync_job::find_by_id(job_id)
                    .await?
                    .ok_or(SyncError::JobNotFound(job_id));
            }

            let raw_items: Vec<(String, Value)> = if let Some(ref list) = inline_records {
                let start = usize::try_from(offset).unwrap_or(usize::MAX);
                if start >= list.len() {
                    Vec::new()
                } else {
                    let end = start
                        .saturating_add(usize::try_from(default_limit).unwrap_or(50))
                        .min(list.len());
                    list[start..end]
                        .iter()
                        .enumerate()
                        .map(|(idx, val)| {
                            let ext_id = val
                                .get("external_id")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .or_else(|| extract_fallback_id(val))
                                .unwrap_or_else(|| format!("out:{}:{}", start + idx, job_id));
                            (ext_id, val.clone())
                        })
                        .collect()
                }
            } else {
                resource_record::list_outbound_batch(
                    integration_id,
                    &setup.resource,
                    offset,
                    default_limit,
                )
                .await?
                .into_iter()
                .map(|rec| (rec.external_id, rec.payload))
                .collect()
            };

            if raw_items.is_empty() {
                break;
            }

            let batch_len = raw_items.len();
            let mut outbound_batch: Vec<CanonicalRecord> = Vec::with_capacity(batch_len);
            let mut staged_failed: Vec<NewSyncJobItem> = Vec::new();

            for (ext_id, payload) in &raw_items {
                match mapper::apply_outbound_mappings(
                    payload,
                    Some(ext_id),
                    &setup.mappings,
                    &setup.lookups,
                ) {
                    Ok(mapped_payload) => {
                        outbound_batch.push(CanonicalRecord {
                            resource: setup.resource.clone(),
                            external_id: ext_id.clone(),
                            payload: mapped_payload,
                        });
                    }
                    Err(map_err) => {
                        staged_failed.push(NewSyncJobItem {
                            sync_job_id: job_id,
                            external_id: ext_id.clone(),
                            status: "failed".to_owned(),
                            error_message: Some(map_err.to_string()),
                        });
                    }
                }
            }

            let resume_cursor = Cursor::Offset {
                offset,
                limit: default_limit,
            };

            let push_res = if outbound_batch.is_empty() {
                crate::integrations::adapter::PushResult {
                    accepted: 0,
                    failed: 0,
                    errors: Vec::new(),
                }
            } else {
                let ctx = AdapterContext {
                    integration: setup.integration.clone(),
                    secrets: setup.secrets.clone(),
                    endpoint: setup.endpoint.clone(),
                    params: running_job.params.clone(),
                    pagination: Some(resume_cursor.clone()),
                    http: http.clone(),
                };
                match setup.adapter.push(ctx, outbound_batch).await {
                    Ok(res) => res,
                    Err(adapter_err) => {
                        let sync_err = SyncError::Adapter(adapter_err);
                        return Err(Self::fail_and_log(
                            job_id,
                            integration_id,
                            &endpoint_code,
                            correlation_id,
                            started,
                            &counts,
                            Some(&resume_cursor),
                            sync_err,
                        )
                        .await);
                    }
                }
            };

            for (idx, msg) in push_res.errors.iter().enumerate() {
                staged_failed.push(NewSyncJobItem {
                    sync_job_id: job_id,
                    external_id: raw_items
                        .get(idx)
                        .map_or_else(|| format!("err:{idx}"), |(id, _)| id.clone()),
                    status: "failed".to_owned(),
                    error_message: Some(msg.clone()),
                });
            }

            let next_offset = offset.saturating_add(u64::try_from(batch_len).unwrap_or(0));
            let next_cursor = Some(Cursor::Offset {
                offset: next_offset,
                limit: default_limit,
            });

            counts.read += u64::try_from(batch_len).unwrap_or(0);
            counts.updated += u64::try_from(push_res.accepted).unwrap_or(0);
            counts.failed += u64::try_from(staged_failed.len()).unwrap_or(0);

            let batch_tx = db::transaction(async |tx| {
                sync_job_item::insert_batch_tx(tx, &staged_failed).await?;
                sync_job::save_progress_tx(tx, job_id, &counts, next_cursor.as_ref()).await?;
                Ok(())
            })
            .await;

            if let Err(db_err) = batch_tx {
                return Err(Self::fail_and_log(
                    job_id,
                    integration_id,
                    &endpoint_code,
                    correlation_id,
                    started,
                    &counts,
                    Some(&resume_cursor),
                    SyncError::Database(db_err),
                )
                .await);
            }

            offset = next_offset;
            if batch_len < usize::try_from(default_limit).unwrap_or(50) {
                break;
            }
        }

        let final_status = if counts.failed > 0 {
            "partial"
        } else {
            "succeeded"
        };

        let finished = sync_job::mark_finished(
            job_id,
            final_status,
            &counts,
            None,
            None,
            None,
        )
        .await?
        .ok_or(SyncError::JobNotFound(job_id))?;

        integration_log::insert(&NewIntegrationLog {
            application_id: running_job.requested_by,
            integration_id: Some(integration_id),
            correlation_id: Some(correlation_id.to_owned()),
            phase: "sync.completed".to_owned(),
            request_meta: Some(json!({
                "sync_job_id": job_id,
                "endpoint_code": endpoint_code,
                "direction": "outbound",
                "resource": setup.resource,
                "attempt": attempt,
            })),
            response_meta: Some(json!({
                "status": final_status,
                "counts": finished.counts,
            })),
            duration_ms: Some(elapsed_ms(started)),
            status: final_status.to_owned(),
        })
        .await?;

        let _ = crate::actions::webhooks::trigger_sync_completed(
            &setup.integration,
            &finished,
            &setup.resource,
        )
        .await;
        let _ = crate::actions::webhooks::check_and_trigger_degraded(integration_id).await;

        Ok(finished)
    }

    async fn load_execution_context(
        job: &SyncJob,
        registry: &AdapterRegistry,
        crypto_box: &CredentialBox,
    ) -> Result<ExecutionSetup, SyncError> {
        if !matches!(job.direction.as_str(), "inbound" | "outbound") {
            return Err(SyncError::UnsupportedDirection(job.direction.clone()));
        }

        let integration = integration::find_by_id(job.integration_id)
            .await?
            .ok_or(SyncError::IntegrationNotFound(job.integration_id))?;

        let endpoint = integration_endpoint::find_by_code(integration.id, &job.endpoint_code)
            .await?
            .ok_or_else(|| SyncError::EndpointNotFound {
                integration_id: integration.id,
                endpoint_code: job.endpoint_code.clone(),
            })?;

        if endpoint.direction != job.direction {
            return Err(SyncError::UnsupportedDirection(endpoint.direction));
        }

        let resource = endpoint
            .resource
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| SyncError::MissingEndpointResource(endpoint.code.clone()))?;

        let adapter = registry
            .resolve_for(&integration)
            .map_err(|_| SyncError::AdapterNotRegistered(integration.adapter_key.clone()))?;

        let mappings = field_mapping::list_by_endpoint(endpoint.id).await?;
        let lookup_rows = value_lookup::list_by_integration(integration.id).await?;
        let lookups: HashMap<String, Value> = lookup_rows
            .into_iter()
            .map(|row| (row.name, row.mapping))
            .collect();

        let secrets = credentials::load_secret_bag(crypto_box, integration.id).await?;

        let expires_at = integration
            .config
            .get("cache_ttl_seconds")
            .and_then(Value::as_i64)
            .filter(|ttl| *ttl > 0)
            .and_then(|ttl| {
                let now: Timestamp = laravel::now().into();
                Timestamp::from_second(now.as_second().saturating_add(ttl)).ok()
            });

        Ok(ExecutionSetup {
            integration,
            endpoint,
            resource,
            adapter,
            mappings,
            lookups,
            secrets,
            expires_at,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn fail_and_log(
        job_id: Uuid,
        integration_id: Uuid,
        endpoint_code: &str,
        correlation_id: &str,
        started: Instant,
        counts: &SyncCounts,
        cursor: Option<&Cursor>,
        err: SyncError,
    ) -> SyncError {
        let code = err.error_code();
        let message = err.to_string();
        let retryable = err.is_retryable();

        let marked_job = sync_job::mark_finished(
            job_id,
            "failed",
            counts,
            cursor,
            Some(code),
            Some(&message),
        )
        .await;

        let _ = integration_log::insert(&NewIntegrationLog {
            application_id: None,
            integration_id: Some(integration_id),
            correlation_id: Some(correlation_id.to_owned()),
            phase: "sync.failed".to_owned(),
            request_meta: Some(json!({
                "sync_job_id": job_id,
                "endpoint_code": endpoint_code,
                "cursor": cursor,
            })),
            response_meta: Some(json!({
                "error_code": code,
                "retryable": retryable,
                "counts": counts,
            })),
            duration_ms: Some(elapsed_ms(started)),
            status: "failed".to_owned(),
        })
        .await;

        if let Ok(Some(failed_job)) = marked_job
            && let Ok(Some(integ)) = integration::find_by_id(integration_id).await
        {
            let _ = crate::actions::webhooks::trigger_sync_failed(
                &integ,
                &failed_job,
                code,
                &message,
            )
            .await;
        }
        let _ = crate::actions::webhooks::check_and_trigger_degraded(integration_id).await;

        err
    }
}

struct ExecutionSetup {
    integration: crate::models::integration::Integration,
    endpoint: crate::models::integration_endpoint::IntegrationEndpoint,
    resource: String,
    adapter: Arc<dyn crate::integrations::adapter::IntegrationAdapter>,
    mappings: Vec<crate::models::field_mapping::FieldMapping>,
    lookups: HashMap<String, Value>,
    secrets: crate::integrations::adapter::SecretBag,
    expires_at: Option<Timestamp>,
}

fn elapsed_ms(started: Instant) -> i32 {
    i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX)
}

fn extract_source_updated_at(raw: &Value) -> Option<Timestamp> {
    raw.get("updated_at")
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<Timestamp>().ok())
}

fn extract_fallback_id(raw: &Value) -> Option<String> {
    match raw.get("id") {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_policy_parses_defaults_and_custom_values() {
        let def = RetryPolicy::from_json(&json!({}));
        assert_eq!(def, RetryPolicy::default());
        assert_eq!(def.backoff_for_failed_attempt(1), Some(1_000));
        assert_eq!(def.backoff_for_failed_attempt(2), Some(5_000));
        assert_eq!(def.backoff_for_failed_attempt(3), Some(30_000));
        assert_eq!(def.backoff_for_failed_attempt(4), None);
        assert_eq!(def.backoff_for_failed_attempt(0), None);

        let custom = RetryPolicy::from_json(&json!({
            "max": 4,
            "backoff_ms": [250, 750]
        }));
        assert_eq!(custom.max_retries, 4);
        assert_eq!(custom.backoff_for_failed_attempt(1), Some(250));
        assert_eq!(custom.backoff_for_failed_attempt(2), Some(750));
        assert_eq!(custom.backoff_for_failed_attempt(3), Some(750));
        assert_eq!(custom.backoff_for_failed_attempt(4), Some(750));
        assert_eq!(custom.backoff_for_failed_attempt(5), None);

        let zero_retry = RetryPolicy::from_json(&json!({ "max": 0 }));
        assert_eq!(zero_retry.backoff_for_failed_attempt(1), None);
    }
}
