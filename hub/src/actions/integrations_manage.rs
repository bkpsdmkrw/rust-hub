//! Use case pengelolaan integrasi, validasi schema, endpoint, mapping, lookup, pratinjau,
//! aturan aktivasi (`HUB-FR-42`), optimistic concurrency (`If-Match`), & laporan usage (T09, T10, T16).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::IpAddr;

use laravel::db::{self, Row};
use laravel::http::client::Client;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::actions::audit::{self, RecordAuditEventInput};
use crate::actions::credentials::{self, CredentialActionError};
use crate::actions::webhooks;
use crate::crypto::CredentialBox;
use crate::integrations::adapter::{AdapterContext, AdapterError, Cursor};
use crate::integrations::registry::AdapterRegistry;
use crate::models::adapter;
use crate::models::credential::{self, Credential};
use crate::models::field_mapping::{self, FieldMapping, NewFieldMapping};
use crate::models::integration::{self, Integration, NewIntegration};
use crate::models::integration_endpoint::{self, IntegrationEndpoint, NewIntegrationEndpoint};
use crate::models::value_lookup::{self, ValueLookup};
use crate::security::redaction;
use crate::sync::mapper;

/// Daftar nama field rahasia yang dilarang keras disimpan di `integrations.config`.
pub const FORBIDDEN_CONFIG_SECRET_KEYS: &[&str] = &[
    "client_secret",
    "password",
    "passphrase",
    "aes_key",
    "token",
    "access_token",
    "refresh_token",
    "authorization",
    "api_key",
    "secret",
    "secret_ciphertext",
    "secret_hash",
    "private_key",
];

pub const SUPPORTED_AUTH_TYPES: &[&str] = &["none", "api_key", "bearer", "basic", "oauth2_cc", "siasn_oauth2"];
pub const SUPPORTED_STATUSES: &[&str] = &["draft", "testing", "active", "disabled"];
pub const MAX_PAGE_SIZE: i64 = 100;
pub const MAX_PREVIEW_ROWS: usize = 5;

#[derive(Debug, Clone)]
pub enum ManageActor {
    Application {
        application_id: Uuid,
        correlation_id: Option<String>,
        ip: Option<IpAddr>,
    },
    HubAdmin {
        admin_id: Uuid,
        correlation_id: Option<String>,
        ip: Option<IpAddr>,
    },
}

impl ManageActor {
    #[must_use]
    pub const fn application_id(&self) -> Option<Uuid> {
        match self {
            Self::Application { application_id, .. } => Some(*application_id),
            Self::HubAdmin { .. } => None,
        }
    }

    #[must_use]
    pub const fn actor_type(&self) -> &'static str {
        match self {
            Self::Application { .. } => "application",
            Self::HubAdmin { .. } => "hub_admin",
        }
    }

    #[must_use]
    pub fn actor_id_string(&self) -> String {
        match self {
            Self::Application { application_id, .. } => application_id.to_string(),
            Self::HubAdmin { admin_id, .. } => admin_id.to_string(),
        }
    }

    #[must_use]
    pub fn correlation_id(&self) -> Option<&str> {
        match self {
            Self::Application { correlation_id, .. } | Self::HubAdmin { correlation_id, .. } => {
                correlation_id.as_deref()
            }
        }
    }

    #[must_use]
    pub const fn ip(&self) -> Option<IpAddr> {
        match self {
            Self::Application { ip, .. } | Self::HubAdmin { ip, .. } => *ip,
        }
    }
}

#[derive(Debug)]
pub enum IntegrationManageError {
    Validation(String),
    NotFound,
    Forbidden(String),
    PreconditionRequired(String),
    Conflict(String),
    ActivationBlocked(String),
    Adapter(AdapterError),
    Credentials(CredentialActionError),
    Internal(laravel::Error),
}

impl fmt::Display for IntegrationManageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("Integrasi atau entitas terkait tidak ditemukan."),
            Self::Forbidden(msg) => f.write_str(msg),
            Self::PreconditionRequired(msg) => f.write_str(msg),
            Self::Conflict(msg) => f.write_str(msg),
            Self::ActivationBlocked(msg) => f.write_str(msg),
            Self::Adapter(err) => write!(f, "kesalahan adapter: {err}"),
            Self::Credentials(err) => write!(f, "kesalahan kredensial: {err}"),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for IntegrationManageError {}

impl From<laravel::Error> for IntegrationManageError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<AdapterError> for IntegrationManageError {
    fn from(err: AdapterError) -> Self {
        Self::Adapter(err)
    }
}

impl From<CredentialActionError> for IntegrationManageError {
    fn from(err: CredentialActionError) -> Self {
        match err {
            CredentialActionError::Validation(msg) => Self::Validation(msg),
            CredentialActionError::NotFound => Self::NotFound,
            other => Self::Credentials(other),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateIntegrationInput {
    pub application_id: Option<Uuid>,
    pub adapter_key: String,
    pub code: String,
    pub name: String,
    pub category: String,
    pub base_url: Option<String>,
    pub auth_type: String,
    pub timeout_ms: Option<i32>,
    pub retry_policy: Option<Value>,
    pub config: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateIntegrationInput {
    pub name: Option<String>,
    pub category: Option<String>,
    pub base_url: Option<Option<String>>,
    pub auth_type: Option<String>,
    pub status: Option<String>,
    pub timeout_ms: Option<i32>,
    pub retry_policy: Option<Value>,
    pub config: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StoreCredentialInput {
    pub slot: String,
    pub value: String,
    #[serde(default)]
    pub rotate: bool,
    #[serde(default)]
    pub expires_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertEndpointInput {
    pub code: String,
    pub method: String,
    pub path: String,
    pub direction: String,
    pub resource: Option<String>,
    pub pagination: Option<Value>,
    pub request_schema: Option<Value>,
    pub response_schema: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FieldMappingInput {
    pub source_path: String,
    pub target_path: String,
    #[serde(default)]
    pub transform: Option<String>,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Health24hSummary {
    pub total_sync_jobs: i64,
    pub succeeded_jobs: i64,
    pub partial_jobs: i64,
    pub failed_jobs: i64,
    pub success_rate: Option<f64>,
    pub last_sync_at: Option<String>,
    pub last_test_status: Option<String>,
    pub last_test_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EndpointSummary {
    pub endpoint: IntegrationEndpoint,
    pub mapping_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct IntegrationDetail {
    pub integration: Integration,
    pub ownership: &'static str,
    pub etag: String,
    pub health_24h: Health24hSummary,
    pub endpoints: Vec<EndpointSummary>,
    pub credentials: Vec<Credential>,
    pub value_lookups: Vec<ValueLookup>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MappingPreviewRow {
    pub index: usize,
    pub ok: bool,
    pub external_id: Option<String>,
    pub mapped: Option<Value>,
    pub checksum: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecommendedMapping {
    pub source_path: String,
    pub target_path: String,
    pub transform: Option<String>,
    pub is_required: bool,
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MappingPreviewResult {
    pub integration_code: String,
    pub endpoint_code: String,
    pub resource: Option<String>,
    pub total_sampled: usize,
    pub rows: Vec<MappingPreviewRow>,
    pub source_samples: Vec<Value>,
    pub recommended_mappings: Vec<RecommendedMapping>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    pub application_id: Uuid,
    pub period: UsagePeriod,
    pub api_requests: ApiUsageCounts,
    pub sync_jobs: SyncUsageCounts,
    pub webhook_deliveries: WebhookUsageCounts,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsagePeriod {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiUsageCounts {
    pub total: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub avg_duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncUsageCounts {
    pub total: i64,
    pub succeeded: i64,
    pub partial: i64,
    pub failed: i64,
    pub records_read: i64,
    pub records_created: i64,
    pub records_updated: i64,
    pub records_skipped: i64,
    pub records_failed: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WebhookUsageCounts {
    pub total: i64,
    pub delivered: i64,
    pub pending: i64,
    pub failed: i64,
}

fn is_unique_violation(err: &laravel::Error) -> bool {
    let msg = err.to_string();
    msg.contains("23505") || msg.to_ascii_lowercase().contains("duplicate key")
}

fn validate_code(code: &str, label: &str) -> Result<String, IntegrationManageError> {
    let trimmed = code.trim();
    let valid = (2..=64).contains(&trimmed.len())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
    if !valid {
        return Err(IntegrationManageError::Validation(format!(
            "{label} tidak valid (gunakan huruf kecil a-z, angka, `-`, `_`, atau `.`, panjang 2..=64)."
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_http_url(raw: &str, field_name: &str) -> Result<String, IntegrationManageError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(IntegrationManageError::Validation(format!(
            "`{field_name}` tidak boleh kosong."
        )));
    }
    let parsed = laravel::http::client::reqwest::Url::parse(trimmed).map_err(|_| {
        IntegrationManageError::Validation(format!("Format URL `{field_name}` tidak valid."))
    })?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        return Err(IntegrationManageError::Validation(format!(
            "`{field_name}` harus berawalan https:// atau http:// dan memiliki host."
        )));
    }
    Ok(trimmed.trim_end_matches('/').to_owned())
}

fn check_no_secret_keys(value: &Value, prefix: &str) -> Result<(), IntegrationManageError> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let lower = k.trim().to_ascii_lowercase();
                if FORBIDDEN_CONFIG_SECRET_KEYS.contains(&lower.as_str())
                    || redaction::is_sensitive_field(&lower)
                {
                    let path = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    return Err(IntegrationManageError::Validation(format!(
                        "Field rahasia `{path}` dilarang disimpan di `integrations.config`; gunakan endpoint/form kredensial write-only."
                    )));
                }
                let next_prefix = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                check_no_secret_keys(v, &next_prefix)?;
            }
            Ok(())
        }
        Value::Array(arr) => {
            for item in arr {
                check_no_secret_keys(item, prefix)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn matches_json_type(val: &Value, expected_type: &str) -> bool {
    match expected_type {
        "string" => val.is_string(),
        "integer" => val.is_i64() || val.is_u64(),
        "number" => val.is_number(),
        "boolean" => val.is_boolean(),
        "object" => val.is_object(),
        "array" => val.is_array(),
        "null" => val.is_null(),
        _ => true,
    }
}

/// Validasi `integrations.config` terhadap `adapters.config_schema` serta tolak field rahasia.
pub fn validate_config_against_schema(
    schema: &Value,
    config: &Value,
    top_level_base_url: Option<&str>,
) -> Result<(), IntegrationManageError> {
    let config_obj = config.as_object().ok_or_else(|| {
        IntegrationManageError::Validation("`config` integrasi harus berupa objek JSON.".to_owned())
    })?;

    check_no_secret_keys(config, "")?;

    // Batas global SIM-ASN / HUB O-03: page_size tidak boleh > 100
    if let Some(ps) = config_obj.get("page_size")
        && !ps.is_null()
    {
        let Some(num) = ps.as_i64() else {
            return Err(IntegrationManageError::Validation(
                "Field konfigurasi `page_size` harus berupa bilangan bulat.".to_owned(),
            ));
        };
        if !(1..=MAX_PAGE_SIZE).contains(&num) {
            return Err(IntegrationManageError::Validation(format!(
                "Field konfigurasi `page_size` harus bernilai antara 1 sampai {MAX_PAGE_SIZE}."
            )));
        }
    }

    // Pengaturan jadwal sinkronisasi otomatis standar HUB (HUB-FR-31)
    if let Some(se) = config_obj.get("schedule_enabled")
        && !se.is_null()
        && !se.is_boolean()
    {
        return Err(IntegrationManageError::Validation(
            "Field konfigurasi `schedule_enabled` harus bertipe boolean.".to_owned(),
        ));
    }
    if let Some(interval) = config_obj.get("schedule_interval_minutes")
        && !interval.is_null()
    {
        let Some(mins) = interval.as_i64() else {
            return Err(IntegrationManageError::Validation(
                "Field konfigurasi `schedule_interval_minutes` harus berupa bilangan bulat."
                    .to_owned(),
            ));
        };
        if !(1..=10_080).contains(&mins) {
            return Err(IntegrationManageError::Validation(
                "Field konfigurasi `schedule_interval_minutes` harus antara 1 sampai 10080 menit."
                    .to_owned(),
            ));
        }
    }
    if let Some(sched_ep) = config_obj.get("schedule_endpoint")
        && !sched_ep.is_null()
    {
        let valid_ep = sched_ep.as_str().is_some_and(|s| !s.trim().is_empty());
        if !valid_ep {
            return Err(IntegrationManageError::Validation(
                "Field konfigurasi `schedule_endpoint` harus berupa string nama endpoint tidak kosong."
                    .to_owned(),
            ));
        }
    }
    if let Some(sched_params) = config_obj.get("schedule_params")
        && !sched_params.is_null()
        && !sched_params.is_object()
    {
        return Err(IntegrationManageError::Validation(
            "Field konfigurasi `schedule_params` harus berupa objek JSON (mis. {\"id\": 123})."
                .to_owned(),
        ));
    }

    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for req in required {
            let Some(field) = req.as_str() else {
                continue;
            };
            let present_in_config = config_obj.get(field).is_some_and(|v| match v {
                Value::Null => false,
                Value::String(s) => !s.trim().is_empty(),
                _ => true,
            });
            let satisfied_by_base_url = field == "base_url"
                && top_level_base_url.is_some_and(|u| !u.trim().is_empty());

            if !present_in_config && !satisfied_by_base_url {
                return Err(IntegrationManageError::Validation(format!(
                    "Field konfigurasi wajib `{field}` belum diisi."
                )));
            }
        }
    }

    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (key, val) in config_obj {
            if val.is_null() {
                continue;
            }
            let Some(prop_schema) = props.get(key) else {
                continue;
            };

            if let Some(expected_type) = prop_schema.get("type").and_then(Value::as_str)
                && !matches_json_type(val, expected_type)
            {
                return Err(IntegrationManageError::Validation(format!(
                    "Field konfigurasi `{key}` harus bertipe `{expected_type}`."
                )));
            }

            if prop_schema.get("format").and_then(Value::as_str) == Some("uri")
                && let Some(raw_uri) = val.as_str()
            {
                validate_http_url(raw_uri, key)?;
            }

            if let Some(enum_vals) = prop_schema.get("enum").and_then(Value::as_array)
                && !enum_vals.iter().any(|allowed| allowed == val)
            {
                return Err(IntegrationManageError::Validation(format!(
                    "Nilai field konfigurasi `{key}` tidak termasuk dalam daftar enum yang diizinkan."
                )));
            }

            if let Some(num) = val.as_f64() {
                if let Some(min) = prop_schema.get("minimum").and_then(Value::as_f64)
                    && num < min
                {
                    return Err(IntegrationManageError::Validation(format!(
                        "Field konfigurasi `{key}` tidak boleh kurang dari {min}."
                    )));
                }
                if let Some(max) = prop_schema.get("maximum").and_then(Value::as_f64)
                    && num > max
                {
                    return Err(IntegrationManageError::Validation(format!(
                        "Field konfigurasi `{key}` tidak boleh lebih dari {max}."
                    )));
                }
            }
        }
    }

    Ok(())
}

async fn find_integration_for_actor(
    application_id: Option<Uuid>,
    code: &str,
) -> Result<Option<Integration>, IntegrationManageError> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match application_id {
        Some(app_id) => Ok(integration::find_visible_to_application(app_id, trimmed).await?),
        None => Ok(integration::find_by_code(trimmed).await?),
    }
}

async fn list_all_integrations() -> laravel::Result<Vec<Integration>> {
    let rows = db::query!(
        "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
         FROM integrations
         ORDER BY CASE WHEN application_id IS NULL THEN 0 ELSE 1 END, code ASC"
    )
    .select()
    .await?;

    rows.iter()
        .map(|row| {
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
        })
        .collect()
}

pub async fn list_integrations_for_actor(
    application_id: Option<Uuid>,
) -> Result<Vec<Integration>, IntegrationManageError> {
    match application_id {
        Some(app_id) => Ok(integration::list_visible_to_application(app_id).await?),
        None => Ok(list_all_integrations().await?),
    }
}

async fn load_health_24h(integration_id: Uuid) -> laravel::Result<Health24hSummary> {
    let sync_row = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE status = 'succeeded')::bigint AS succeeded,
            COUNT(*) FILTER (WHERE status = 'partial')::bigint AS partial,
            COUNT(*) FILTER (WHERE status = 'failed')::bigint AS failed,
            MAX(finished_at) AS last_sync_at
         FROM sync_jobs
         WHERE integration_id = {integration_id}
           AND created_at >= now() - interval '24 hours'"
    )
    .select_one()
    .await?
    .expect("COUNT sync_jobs harus mengembalikan satu baris");

    let total: i64 = sync_row.try_get("total")?;
    let succeeded: i64 = sync_row.try_get("succeeded")?;
    let partial: i64 = sync_row.try_get("partial")?;
    let failed: i64 = sync_row.try_get("failed")?;
    let last_sync_at: Option<Timestamp> = sync_row.try_get("last_sync_at")?;

    let completed = succeeded + partial + failed;
    let success_rate = if completed > 0 {
        Some(((succeeded + partial) as f64) / (completed as f64))
    } else {
        None
    };

    let test_row = db::query!(
        "SELECT status, created_at
         FROM integration_logs
         WHERE integration_id = {integration_id}
           AND phase LIKE 'connection_test%'
         ORDER BY created_at DESC, id DESC
         LIMIT 1"
    )
    .select_one()
    .await?;

    let (last_test_status, last_test_at) = match test_row {
        Some(row) => {
            let st: String = row.try_get("status")?;
            let ts: Timestamp = row.try_get("created_at")?;
            (Some(st), Some(ts.to_string()))
        }
        None => (None, None),
    };

    Ok(Health24hSummary {
        total_sync_jobs: total,
        succeeded_jobs: succeeded,
        partial_jobs: partial,
        failed_jobs: failed,
        success_rate,
        last_sync_at: last_sync_at.map(|ts| ts.to_string()),
        last_test_status,
        last_test_at,
    })
}

pub async fn get_integration_detail(
    application_id: Option<Uuid>,
    code: &str,
) -> Result<Option<IntegrationDetail>, IntegrationManageError> {
    let Some(integ) = find_integration_for_actor(application_id, code).await? else {
        return Ok(None);
    };

    let ownership = if integ.application_id.is_none() {
        "platform"
    } else {
        "application"
    };
    let etag = integ.updated_at.to_string();
    let health_24h = load_health_24h(integ.id).await?;
    let endpoints_raw = integration_endpoint::list_by_integration(integ.id).await?;
    let mut endpoints = Vec::with_capacity(endpoints_raw.len());
    for ep in endpoints_raw {
        let mappings = field_mapping::list_by_endpoint(ep.id).await?;
        endpoints.push(EndpointSummary {
            endpoint: ep,
            mapping_count: mappings.len(),
        });
    }
    let credentials = credential::list_by_integration(integ.id).await?;
    let value_lookups = value_lookup::list_by_integration(integ.id).await?;

    Ok(Some(IntegrationDetail {
        integration: integ,
        ownership,
        etag,
        health_24h,
        endpoints,
        credentials,
        value_lookups,
    }))
}

async fn emit_audit(
    actor: &ManageActor,
    action: &str,
    target_type: &str,
    target_id: &str,
    changes: Option<Value>,
) {
    let redacted_changes = changes.as_ref().map(redaction::redact_json);
    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: actor.actor_type().to_owned(),
        actor_id: Some(actor.actor_id_string()),
        action: action.to_owned(),
        target_type: target_type.to_owned(),
        target_id: target_id.to_owned(),
        changes: redacted_changes,
        ip: actor.ip(),
        correlation_id: actor.correlation_id().map(str::to_owned),
    })
    .await;
}

pub async fn create_integration(
    actor: ManageActor,
    input: CreateIntegrationInput,
) -> Result<Integration, IntegrationManageError> {
    let code = validate_code(&input.code, "Kode integrasi")?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(IntegrationManageError::Validation(
            "Nama integrasi wajib diisi.".to_owned(),
        ));
    }
    let category = input.category.trim();
    if category.is_empty() {
        return Err(IntegrationManageError::Validation(
            "Kategori integrasi wajib diisi.".to_owned(),
        ));
    }

    let auth_type = input.auth_type.trim();
    if !SUPPORTED_AUTH_TYPES.contains(&auth_type) {
        return Err(IntegrationManageError::Validation(format!(
            "`auth_type` `{auth_type}` tidak didukung."
        )));
    }

    let adapter_rec = adapter::find_by_key(input.adapter_key.trim())
        .await?
        .ok_or_else(|| {
            IntegrationManageError::Validation(format!(
                "Adapter `{}` tidak ditemukan di katalog.",
                input.adapter_key
            ))
        })?;

    let base_url = match input.base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) => Some(validate_http_url(url, "base_url")?),
        None => None,
    };

    validate_config_against_schema(&adapter_rec.config_schema, &input.config, base_url.as_deref())?;

    let timeout_ms = input.timeout_ms.unwrap_or(15_000);
    if timeout_ms < 1000 {
        return Err(IntegrationManageError::Validation(
            "`timeout_ms` minimal 1000 ms.".to_owned(),
        ));
    }

    let retry_policy = input
        .retry_policy
        .unwrap_or_else(|| json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }));

    let target_app_id = match &actor {
        ManageActor::Application { application_id, .. } => Some(*application_id),
        ManageActor::HubAdmin { .. } => input.application_id,
    };

    let created = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: target_app_id,
        adapter_key: adapter_rec.key,
        code,
        name: name.to_owned(),
        category: category.to_owned(),
        base_url,
        auth_type: auth_type.to_owned(),
        status: "draft".to_owned(),
        timeout_ms,
        retry_policy,
        config: input.config,
    })
    .await
    .map_err(|err| {
        if is_unique_violation(&err) {
            IntegrationManageError::Conflict(
                "Integrasi dengan kode tersebut sudah terdaftar.".to_owned(),
            )
        } else {
            IntegrationManageError::Internal(err)
        }
    })?;

    let after = serde_json::to_value(&created).unwrap_or_else(|_| json!({}));
    let diff = redaction::compute_redacted_diff(&json!({}), &after);
    emit_audit(
        &actor,
        "integration.created",
        "integration",
        &created.id.to_string(),
        diff,
    )
    .await;

    Ok(created)
}

fn parse_if_match_timestamp(raw: &str) -> Option<Timestamp> {
    let trimmed = raw.trim();
    let without_weak = trimmed.strip_prefix("W/").unwrap_or(trimmed).trim();
    let unquoted = without_weak
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(without_weak)
        .trim();
    if unquoted.is_empty() {
        return None;
    }
    unquoted.parse::<Timestamp>().ok()
}

fn required_credential_satisfied(auth_type: &str, active_slots: &HashSet<String>) -> bool {
    match auth_type {
        "none" => true,
        "api_key" => active_slots.contains("api_key"),
        "bearer" => active_slots.contains("token") || active_slots.contains("bearer_token"),
        "basic" => active_slots.contains("password"),
        "oauth2_cc" => active_slots.contains("client_secret"),
        "siasn_oauth2" => active_slots.contains("password") && active_slots.contains("static_token"),
        _ => false,
    }
}

fn canonical_required_fields_for_resource(resource: Option<&str>) -> &'static [&'static str] {
    match resource.map(str::trim) {
        Some("employees") => &["external_id", "full_name"],
        _ => &["external_id"],
    }
}

async fn has_passed_connection_test(integration_id: Uuid) -> laravel::Result<bool> {
    let row = db::query!(
        "SELECT 1 AS found
         FROM integration_logs
         WHERE integration_id = {integration_id}
           AND phase = 'connection_test.sample'
           AND status = 'ok'
         ORDER BY created_at DESC, id DESC
         LIMIT 1"
    )
    .select_one()
    .await?;

    Ok(row.is_some())
}

/// Validasi seluruh prasyarat aktivasi integrasi (`HUB-FR-42`).
pub async fn validate_activation_readiness(
    candidate: &Integration,
    was_already_active: bool,
) -> Result<(), IntegrationManageError> {
    // 1. Wajib memiliki endpoint & setiap endpoint inbound wajib memiliki mapping `external_id` + field wajib kanonis.
    let endpoints = integration_endpoint::list_by_integration(candidate.id).await?;
    if endpoints.is_empty() {
        return Err(IntegrationManageError::ActivationBlocked(
            "Integrasi belum memiliki endpoint terkonfigurasi untuk diaktifkan.".to_owned(),
        ));
    }

    for ep in endpoints.iter().filter(|ep| ep.direction == "inbound") {
        let mappings = field_mapping::list_by_endpoint(ep.id).await?;
        let mapped_targets: HashSet<&str> =
            mappings.iter().map(|m| m.target_path.as_str()).collect();

        if !mapped_targets.contains("external_id") {
            return Err(IntegrationManageError::ActivationBlocked(format!(
                "Endpoint inbound `{}` belum memiliki pemetaan field `external_id`.",
                ep.code
            )));
        }

        for required_field in canonical_required_fields_for_resource(ep.resource.as_deref()) {
            if !mapped_targets.contains(required_field) {
                return Err(IntegrationManageError::ActivationBlocked(format!(
                    "Endpoint inbound `{}` belum memetakan field wajib kanonis `{required_field}`.",
                    ep.code
                )));
            }
        }
    }

    // 2. Kredensial aktif wajib ada bila `auth_type != "none"`.
    if candidate.auth_type != "none" {
        let active_creds = credential::list_active_by_integration(candidate.id).await?;
        let active_slots: HashSet<String> =
            active_creds.into_iter().map(|c| c.slot).collect();
        if !required_credential_satisfied(&candidate.auth_type, &active_slots) {
            return Err(IntegrationManageError::ActivationBlocked(format!(
                "Kredensial aktif untuk auth_type `{}` belum tersedia.",
                candidate.auth_type
            )));
        }
    }

    // 3. Wajib sudah lolos uji koneksi 4 tahap.
    if !was_already_active && !has_passed_connection_test(candidate.id).await? {
        return Err(IntegrationManageError::ActivationBlocked(
            "Integrasi harus lulus uji koneksi 4 tahap sebelum status dapat diubah menjadi `active`."
                .to_owned(),
        ));
    }

    Ok(())
}

/// Perbarui integrasi milik aplikasi sendiri atau milik platform (`If-Match`, audit diff teredaksi, & webhook).
pub async fn update_integration(
    actor: ManageActor,
    code: &str,
    expected_if_match: Option<&str>,
    require_if_match: bool,
    input: UpdateIntegrationInput,
) -> Result<Integration, IntegrationManageError> {
    let existing = find_integration_for_actor(actor.application_id(), code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    match expected_if_match.map(str::trim).filter(|s| !s.is_empty()) {
        None if require_if_match => {
            return Err(IntegrationManageError::PreconditionRequired(
                "Header `If-Match` berisi nilai `updated_at` wajib disertakan untuk mengubah integrasi."
                    .to_owned(),
            ));
        }
        Some(raw_etag) => {
            let Some(expected_ts) = parse_if_match_timestamp(raw_etag) else {
                return Err(IntegrationManageError::Conflict(
                    "Nilai `If-Match` tidak cocok dengan versi terbaru integrasi.".to_owned(),
                ));
            };
            if expected_ts.as_microsecond() != existing.updated_at.as_microsecond() {
                return Err(IntegrationManageError::Conflict(
                    "Konflik pembaruan bersamaan (`If-Match` kedaluwarsa); muat ulang versi terbaru."
                        .to_owned(),
                ));
            }
        }
        None => {}
    }

    let next_name = match input.name {
        Some(n) => {
            let trimmed = n.trim();
            if trimmed.is_empty() {
                return Err(IntegrationManageError::Validation(
                    "Nama integrasi tidak boleh kosong.".to_owned(),
                ));
            }
            trimmed.to_owned()
        }
        None => existing.name.clone(),
    };

    let next_category = match input.category {
        Some(c) => {
            let trimmed = c.trim();
            if trimmed.is_empty() {
                return Err(IntegrationManageError::Validation(
                    "Kategori integrasi tidak boleh kosong.".to_owned(),
                ));
            }
            trimmed.to_owned()
        }
        None => existing.category.clone(),
    };

    let next_base_url = match input.base_url {
        Some(Some(raw)) if !raw.trim().is_empty() => Some(validate_http_url(&raw, "base_url")?),
        Some(_) => None,
        None => existing.base_url.clone(),
    };

    let next_auth_type = match input.auth_type {
        Some(a) => {
            let trimmed = a.trim();
            if !SUPPORTED_AUTH_TYPES.contains(&trimmed) {
                return Err(IntegrationManageError::Validation(format!(
                    "`auth_type` `{trimmed}` tidak didukung."
                )));
            }
            trimmed.to_owned()
        }
        None => existing.auth_type.clone(),
    };

    let next_status = match input.status {
        Some(s) => {
            let trimmed = s.trim();
            if !SUPPORTED_STATUSES.contains(&trimmed) {
                return Err(IntegrationManageError::Validation(format!(
                    "`status` `{trimmed}` tidak valid."
                )));
            }
            trimmed.to_owned()
        }
        None => existing.status.clone(),
    };

    let next_timeout_ms = input.timeout_ms.unwrap_or(existing.timeout_ms);
    if next_timeout_ms < 1000 {
        return Err(IntegrationManageError::Validation(
            "`timeout_ms` minimal 1000 ms.".to_owned(),
        ));
    }

    let next_retry_policy = input
        .retry_policy
        .unwrap_or_else(|| existing.retry_policy.clone());
    let next_config = input.config.unwrap_or_else(|| existing.config.clone());

    let adapter_rec = adapter::find_by_key(&existing.adapter_key)
        .await?
        .ok_or_else(|| {
            IntegrationManageError::Validation(format!(
                "Adapter `{}` tidak ditemukan.",
                existing.adapter_key
            ))
        })?;

    validate_config_against_schema(
        &adapter_rec.config_schema,
        &next_config,
        next_base_url.as_deref(),
    )?;

    let candidate = Integration {
        id: existing.id,
        application_id: existing.application_id,
        adapter_key: existing.adapter_key.clone(),
        code: existing.code.clone(),
        name: next_name,
        category: next_category,
        base_url: next_base_url,
        auth_type: next_auth_type,
        status: next_status.clone(),
        timeout_ms: next_timeout_ms,
        retry_policy: next_retry_policy,
        config: next_config,
        created_at: existing.created_at,
        updated_at: existing.updated_at,
    };

    if next_status == "active" {
        validate_activation_readiness(&candidate, existing.status == "active").await?;
    }

    let id = existing.id;
    let prev_updated_at = existing.updated_at;
    let name_ref = &candidate.name;
    let category_ref = &candidate.category;
    let base_url_ref = candidate.base_url.as_deref();
    let auth_type_ref = &candidate.auth_type;
    let status_ref = &candidate.status;
    let timeout_ms = candidate.timeout_ms;
    let retry_policy_ref = &candidate.retry_policy;
    let config_ref = &candidate.config;

    let row = db::query!(
        "UPDATE integrations
         SET name = {name_ref},
             category = {category_ref},
             base_url = {base_url_ref},
             auth_type = {auth_type_ref},
             status = {status_ref},
             timeout_ms = {timeout_ms},
             retry_policy = {retry_policy_ref},
             config = {config_ref},
             updated_at = CASE
                 WHEN clock_timestamp() > updated_at THEN clock_timestamp()
                 ELSE updated_at + interval '1 microsecond'
             END
         WHERE id = {id}
           AND updated_at = {prev_updated_at}
         RETURNING id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at"
    )
    .update_returning()
    .await?;

    let Some(updated_row) = row else {
        return Err(IntegrationManageError::Conflict(
            "Integrasi telah diubah oleh pemanggil lain secara bersamaan.".to_owned(),
        ));
    };

    let updated = Integration {
        id: updated_row.try_get("id")?,
        application_id: updated_row.try_get("application_id")?,
        adapter_key: updated_row.try_get("adapter_key")?,
        code: updated_row.try_get("code")?,
        name: updated_row.try_get("name")?,
        category: updated_row.try_get("category")?,
        base_url: updated_row.try_get("base_url")?,
        auth_type: updated_row.try_get("auth_type")?,
        status: updated_row.try_get("status")?,
        timeout_ms: updated_row.try_get("timeout_ms")?,
        retry_policy: updated_row.try_get("retry_policy")?,
        config: updated_row.try_get("config")?,
        created_at: updated_row.try_get("created_at")?,
        updated_at: updated_row.try_get("updated_at")?,
    };

    let before_json = serde_json::to_value(&existing).unwrap_or_else(|_| json!({}));
    let after_json = serde_json::to_value(&updated).unwrap_or_else(|_| json!({}));
    let diff = redaction::compute_redacted_diff(&before_json, &after_json);
    let changed_fields: Vec<String> = diff
        .as_ref()
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();

    emit_audit(
        &actor,
        "integration.updated",
        "integration",
        &updated.id.to_string(),
        diff,
    )
    .await;

    let _ = webhooks::trigger_integration_updated(
        &updated,
        actor.application_id(),
        &changed_fields,
    )
    .await;

    Ok(updated)
}

/// Hapus integrasi; aplikasi dilarang menghapus integrasi platform (`403 Forbidden`, H.3).
pub async fn delete_integration(
    actor: ManageActor,
    code: &str,
) -> Result<(), IntegrationManageError> {
    let existing = find_integration_for_actor(actor.application_id(), code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    if matches!(actor, ManageActor::Application { .. }) && existing.application_id.is_none() {
        return Err(IntegrationManageError::Forbidden(
            "Integrasi milik platform hanya dapat dihapus oleh HUB Admin.".to_owned(),
        ));
    }

    let id = existing.id;
    db::query!("DELETE FROM integrations WHERE id = {id}")
        .delete()
        .await?;

    emit_audit(
        &actor,
        "integration.deleted",
        "integration",
        &existing.id.to_string(),
        Some(json!({ "code": existing.code })),
    )
    .await;

    Ok(())
}

/// Simpan atau rotasi kredensial integrasi secara write-only dan catat audit tanpa plaintext.
pub async fn upsert_integration_credential(
    actor: ManageActor,
    code: &str,
    input: StoreCredentialInput,
    crypto_box: &CredentialBox,
) -> Result<Credential, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let active_existing = credential::find_active(integ.id, input.slot.trim()).await?;
    let is_rotation = input.rotate || active_existing.is_some();

    let saved = if is_rotation {
        credentials::rotate_credential(
            crypto_box,
            integ.id,
            &input.slot,
            &input.value,
            input.expires_at,
        )
        .await?
    } else {
        credentials::store_credential(
            crypto_box,
            integ.id,
            &input.slot,
            &input.value,
            input.expires_at,
        )
        .await?
    };

    let action = if is_rotation {
        "credential.rotated"
    } else {
        "credential.stored"
    };
    emit_audit(
        &actor,
        action,
        "credential",
        &saved.id.to_string(),
        Some(json!({
            "integration_code": integ.code,
            "slot": saved.slot,
            "key_version": saved.key_version,
            "status": saved.status,
        })),
    )
    .await;

    Ok(saved)
}

pub async fn upsert_endpoint(
    actor: ManageActor,
    integration_code: &str,
    input: UpsertEndpointInput,
) -> Result<IntegrationEndpoint, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let ep_code = validate_code(&input.code, "Kode endpoint")?;
    let direction = input.direction.trim();
    if !matches!(direction, "inbound" | "outbound") {
        return Err(IntegrationManageError::Validation(
            "`direction` endpoint harus `inbound` atau `outbound`.".to_owned(),
        ));
    }
    let method = input.method.trim().to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
        return Err(IntegrationManageError::Validation(
            "Metode HTTP endpoint tidak valid.".to_owned(),
        ));
    }
    let path = input.path.trim();
    if path.is_empty() || path.contains("://") {
        return Err(IntegrationManageError::Validation(
            "`path` endpoint wajib diisi dan harus berupa path relatif.".to_owned(),
        ));
    }

    let resource = input
        .resource
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let saved = if let Some(existing) = integration_endpoint::find_by_code(integ.id, &ep_code).await? {
        let ep_id = existing.id;
        let resource_ref = resource.as_deref();
        let pagination_ref = &input.pagination;
        let req_schema_ref = &input.request_schema;
        let resp_schema_ref = &input.response_schema;
        let row = db::query!(
            "UPDATE integration_endpoints
             SET method = {method},
                 path = {path},
                 direction = {direction},
                 resource = {resource_ref},
                 pagination = {pagination_ref},
                 request_schema = {req_schema_ref},
                 response_schema = {resp_schema_ref}
             WHERE id = {ep_id}
             RETURNING id, integration_id, code, method, path, direction, resource, pagination, request_schema, response_schema"
        )
        .update_returning()
        .await?
        .expect("UPDATE RETURNING integration_endpoints harus mengembalikan satu baris");

        IntegrationEndpoint {
            id: row.try_get("id")?,
            integration_id: row.try_get("integration_id")?,
            code: row.try_get("code")?,
            method: row.try_get("method")?,
            path: row.try_get("path")?,
            direction: row.try_get("direction")?,
            resource: row.try_get("resource")?,
            pagination: row.try_get("pagination")?,
            request_schema: row.try_get("request_schema")?,
            response_schema: row.try_get("response_schema")?,
        }
    } else {
        integration_endpoint::insert(&NewIntegrationEndpoint {
            id: Uuid::now_v7(),
            integration_id: integ.id,
            code: ep_code.clone(),
            method,
            path: path.to_owned(),
            direction: direction.to_owned(),
            resource,
            pagination: input.pagination,
            request_schema: input.request_schema,
            response_schema: input.response_schema,
        })
        .await?
    };

    emit_audit(
        &actor,
        "integration_endpoint.upserted",
        "integration_endpoint",
        &saved.id.to_string(),
        Some(json!({
            "integration_code": integ.code,
            "code": saved.code,
            "direction": saved.direction,
            "path": saved.path,
        })),
    )
    .await;

    Ok(saved)
}

pub async fn delete_endpoint(
    actor: ManageActor,
    integration_code: &str,
    endpoint_code: &str,
) -> Result<bool, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let Some(ep) = integration_endpoint::find_by_code(integ.id, endpoint_code.trim()).await? else {
        return Ok(false);
    };

    let ep_id = ep.id;
    db::query!("DELETE FROM integration_endpoints WHERE id = {ep_id}")
        .delete()
        .await?;

    emit_audit(
        &actor,
        "integration_endpoint.deleted",
        "integration_endpoint",
        &ep_id.to_string(),
        Some(json!({ "integration_code": integ.code, "code": ep.code })),
    )
    .await;

    Ok(true)
}

pub async fn list_field_mappings(
    application_id: Option<Uuid>,
    integration_code: &str,
    endpoint_code: &str,
) -> Result<Vec<FieldMapping>, IntegrationManageError> {
    let integ = find_integration_for_actor(application_id, integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    let ep = integration_endpoint::find_by_code(integ.id, endpoint_code.trim())
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    Ok(field_mapping::list_by_endpoint(ep.id).await?)
}

pub async fn add_field_mapping(
    actor: ManageActor,
    integration_code: &str,
    endpoint_code: &str,
    input: FieldMappingInput,
) -> Result<FieldMapping, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    let ep = integration_endpoint::find_by_code(integ.id, endpoint_code.trim())
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let source_path = input.source_path.trim();
    let target_path = input.target_path.trim();
    if source_path.is_empty() || target_path.is_empty() {
        return Err(IntegrationManageError::Validation(
            "`source_path` dan `target_path` wajib diisi.".to_owned(),
        ));
    }

    let created = field_mapping::insert(&NewFieldMapping {
        id: Uuid::now_v7(),
        endpoint_id: ep.id,
        source_path: source_path.to_owned(),
        target_path: target_path.to_owned(),
        transform: input
            .transform
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        is_required: input.is_required,
        default_value: input.default_value,
    })
    .await?;

    emit_audit(
        &actor,
        "field_mapping.created",
        "field_mapping",
        &created.id.to_string(),
        Some(json!({
            "integration_code": integ.code,
            "endpoint_code": ep.code,
            "source_path": created.source_path,
            "target_path": created.target_path,
        })),
    )
    .await;

    Ok(created)
}

pub async fn replace_field_mappings(
    actor: ManageActor,
    integration_code: &str,
    endpoint_code: &str,
    items: Vec<FieldMappingInput>,
) -> Result<Vec<FieldMapping>, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    let ep = integration_endpoint::find_by_code(integ.id, endpoint_code.trim())
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    for item in &items {
        if item.source_path.trim().is_empty() || item.target_path.trim().is_empty() {
            return Err(IntegrationManageError::Validation(
                "Setiap pemetaan wajib memiliki `source_path` dan `target_path`.".to_owned(),
            ));
        }
    }

    let ep_id = ep.id;
    let saved = db::transaction(async |tx| {
        db::query!(tx, "DELETE FROM field_mappings WHERE endpoint_id = {ep_id}")
            .delete()
            .await?;

        let mut out = Vec::with_capacity(items.len());
        for item in &items {
            let id = Uuid::now_v7();
            let source_path = item.source_path.trim();
            let target_path = item.target_path.trim();
            let transform = item
                .transform
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let is_required = item.is_required;
            let default_value = item.default_value.as_deref();

            let row = db::query!(
                tx,
                "INSERT INTO field_mappings
                 (id, endpoint_id, source_path, target_path, transform, is_required, default_value)
                 VALUES ({id}, {ep_id}, {source_path}, {target_path}, {transform}, {is_required}, {default_value})
                 RETURNING id, endpoint_id, source_path, target_path, transform, is_required, default_value"
            )
            .insert_returning()
            .await?
            .expect("INSERT RETURNING field_mappings harus mengembalikan satu baris");

            out.push(FieldMapping {
                id: row.try_get("id")?,
                endpoint_id: row.try_get("endpoint_id")?,
                source_path: row.try_get("source_path")?,
                target_path: row.try_get("target_path")?,
                transform: row.try_get("transform")?,
                is_required: row.try_get("is_required")?,
                default_value: row.try_get("default_value")?,
            });
        }
        Ok(out)
    })
    .await?;

    emit_audit(
        &actor,
        "field_mapping.replaced",
        "integration_endpoint",
        &ep.id.to_string(),
        Some(json!({
            "integration_code": integ.code,
            "endpoint_code": ep.code,
            "mapping_count": saved.len(),
        })),
    )
    .await;

    Ok(saved)
}

pub async fn delete_field_mapping(
    actor: ManageActor,
    integration_code: &str,
    endpoint_code: &str,
    mapping_id: Uuid,
) -> Result<bool, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    let ep = integration_endpoint::find_by_code(integ.id, endpoint_code.trim())
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let ep_id = ep.id;
    let res = db::query!(
        "DELETE FROM field_mappings WHERE id = {mapping_id} AND endpoint_id = {ep_id}"
    )
    .delete()
    .await?;

    let deleted = res > 0;
    if deleted {
        emit_audit(
            &actor,
            "field_mapping.deleted",
            "field_mapping",
            &mapping_id.to_string(),
            Some(json!({ "integration_code": integ.code, "endpoint_code": ep.code })),
        )
        .await;
    }
    Ok(deleted)
}

pub async fn upsert_value_lookup(
    actor: ManageActor,
    integration_code: &str,
    name: &str,
    mapping: Value,
) -> Result<ValueLookup, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let clean_name = validate_code(name, "Nama value lookup")?;
    if !mapping.is_object() {
        return Err(IntegrationManageError::Validation(
            "`mapping` value lookup harus berupa objek JSON.".to_owned(),
        ));
    }

    let id = Uuid::now_v7();
    let integ_id = integ.id;
    let row = db::query!(
        "INSERT INTO value_lookups (id, integration_id, name, mapping)
         VALUES ({id}, {integ_id}, {clean_name}, {mapping})
         ON CONFLICT (integration_id, name) DO UPDATE
         SET mapping = EXCLUDED.mapping
         RETURNING id, integration_id, name, mapping"
    )
    .insert_returning()
    .await?
    .expect("UPSERT value_lookups harus mengembalikan satu baris");

    let saved = ValueLookup {
        id: row.try_get("id")?,
        integration_id: row.try_get("integration_id")?,
        name: row.try_get("name")?,
        mapping: row.try_get("mapping")?,
    };

    emit_audit(
        &actor,
        "value_lookup.upserted",
        "value_lookup",
        &saved.id.to_string(),
        Some(json!({ "integration_code": integ.code, "name": saved.name })),
    )
    .await;

    Ok(saved)
}

pub async fn delete_value_lookup(
    actor: ManageActor,
    integration_code: &str,
    name: &str,
) -> Result<bool, IntegrationManageError> {
    let integ = find_integration_for_actor(actor.application_id(), integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let integ_id = integ.id;
    let clean_name = name.trim();
    let res = db::query!(
        "DELETE FROM value_lookups WHERE integration_id = {integ_id} AND name = {clean_name}"
    )
    .delete()
    .await?;

    let deleted = res > 0;
    if deleted {
        emit_audit(
            &actor,
            "value_lookup.deleted",
            "value_lookup",
            clean_name,
            Some(json!({ "integration_code": integ.code, "name": clean_name })),
        )
        .await;
    }
    Ok(deleted)
}

fn mask_identifier(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 4 {
        return "****".to_owned();
    }
    if chars.len() <= 8 {
        let head: String = chars[..2].iter().collect();
        let tail: String = chars[chars.len() - 2..].iter().collect();
        return format!("{head}****{tail}");
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("{head}****{tail}")
}

fn mask_sensitive_preview_value(val: &Value) -> Value {
    const PII_MASK_KEYS: &[&str] = &[
        "employee_number",
        "legacy_employee_number",
        "national_employee_id",
        "nip",
        "nip_lama",
        "pns_id",
        "nik",
        "npwp",
        "phone",
        "telepon",
        "no_hp",
        "email",
    ];

    let redacted = redaction::redact_json(val);
    match redacted {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                let masked_v = if PII_MASK_KEYS.contains(&lower.as_str()) {
                    match v {
                        Value::String(s) if !s.trim().is_empty() => {
                            Value::String(mask_identifier(s.trim()))
                        }
                        other => other,
                    }
                } else {
                    mask_sensitive_preview_value(&v)
                };
                out.insert(k, masked_v);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(mask_sensitive_preview_value).collect()),
        other => other,
    }
}

/// Pratinjau pemetaan (`HUB-FR-43`): ambil maks 5 baris sampel, jalankan `apply_mappings`,
/// samarkan field sensitif, dan laporkan hasil kanonis + error per baris.
pub async fn preview_mappings(
    application_id: Option<Uuid>,
    integration_code: &str,
    endpoint_code: &str,
    samples: Option<Vec<Value>>,
    params: Option<Value>,
    registry: &AdapterRegistry,
    crypto_box: &CredentialBox,
    http: Client,
) -> Result<MappingPreviewResult, IntegrationManageError> {
    let integ = find_integration_for_actor(application_id, integration_code)
        .await?
        .ok_or(IntegrationManageError::NotFound)?;
    let ep = integration_endpoint::find_by_code(integ.id, endpoint_code.trim())
        .await?
        .ok_or(IntegrationManageError::NotFound)?;

    let mappings = field_mapping::list_by_endpoint(ep.id).await?;
    let lookup_rows = value_lookup::list_by_integration(integ.id).await?;
    let lookups: HashMap<String, Value> = lookup_rows
        .into_iter()
        .map(|row| (row.name, row.mapping))
        .collect();

    let raw_samples: Vec<Value> = match samples {
        Some(list) if !list.is_empty() => list.into_iter().take(MAX_PREVIEW_ROWS).collect(),
        _ => {
            let adapter_impl = registry.resolve_for(&integ).map_err(|_| {
                IntegrationManageError::Adapter(AdapterError::UnsupportedOperation(format!(
                    "adapter `{}` tidak terdaftar",
                    integ.adapter_key
                )))
            })?;
            let secrets = credentials::load_secret_bag(crypto_box, integ.id).await?;
            // Parameter path/query dari pemanggil (mis. `{id}` untuk `/api/pegawai/{id}`).
            let mut fetch_params = match params {
                Some(v) if v.is_object() => v,
                _ => json!({}),
            };
            if let Some(obj) = fetch_params.as_object_mut() {
                obj.entry("per_page".to_owned())
                    .or_insert_with(|| json!(MAX_PREVIEW_ROWS));
            }
            let out = adapter_impl
                .fetch(AdapterContext {
                    integration: integ.clone(),
                    secrets,
                    endpoint: ep.clone(),
                    params: fetch_params,
                    pagination: Some(Cursor::Page {
                        page: 1,
                        per_page: u32::try_from(MAX_PREVIEW_ROWS).unwrap_or(5),
                    }),
                    http,
                })
                .await?;
            out.records
                .into_iter()
                .take(MAX_PREVIEW_ROWS)
                .map(|r| r.data)
                .collect()
        }
    };

    let mut rows = Vec::with_capacity(raw_samples.len());
    for (index, raw) in raw_samples.iter().enumerate() {
        match mapper::apply_mappings(raw, &mappings, &lookups) {
            Ok(mapped) => {
                let masked_payload = mask_sensitive_preview_value(&mapped.payload);
                rows.push(MappingPreviewRow {
                    index,
                    ok: true,
                    external_id: Some(mapped.external_id),
                    mapped: Some(masked_payload),
                    checksum: Some(mapped.checksum),
                    error: None,
                });
            }
            Err(err) => {
                rows.push(MappingPreviewRow {
                    index,
                    ok: false,
                    external_id: None,
                    mapped: None,
                    checksum: None,
                    error: Some(err.to_string()),
                });
            }
        }
    }

    let source_samples: Vec<Value> = raw_samples
        .iter()
        .take(MAX_PREVIEW_ROWS)
        .map(mask_sensitive_preview_value)
        .collect();

    let recommended_mappings = build_recommended_mappings(&integ.adapter_key, ep.resource.as_deref(), &raw_samples, &mappings);

    Ok(MappingPreviewResult {
        integration_code: integ.code,
        endpoint_code: ep.code,
        resource: ep.resource,
        total_sampled: rows.len(),
        rows,
        source_samples,
        recommended_mappings,
    })
}

fn collect_source_paths(val: &Value, prefix: &str, out: &mut Vec<String>) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                match v {
                    Value::Object(_) => collect_source_paths(v, &path, out),
                    _ => out.push(path),
                }
            }
        }
        _ => {
            if !prefix.is_empty() {
                out.push(prefix.to_owned());
            }
        }
    }
}

fn build_recommended_mappings(
    adapter_key: &str,
    resource: Option<&str>,
    samples: &[Value],
    existing: &[field_mapping::FieldMapping],
) -> Vec<RecommendedMapping> {
    use std::collections::BTreeSet;
    let existing_targets: BTreeSet<String> = existing.iter().map(|m| m.target_path.clone()).collect();
    let existing_sources: BTreeSet<String> = existing.iter().map(|m| m.source_path.clone()).collect();

    let mut out: Vec<RecommendedMapping> = Vec::new();

    // Adapter-specific defaults (SIM-ASN employees) when available.
    if adapter_key == "sim_asn" && matches!(resource, Some("employees") | Some("employee")) {
        let defaults = crate::integrations::custom::sim_asn::default_employee_field_mappings(Uuid::nil());
        for d in defaults {
            if existing_targets.contains(&d.target_path) || existing_sources.contains(&d.source_path) {
                continue;
            }
            out.push(RecommendedMapping {
                source_path: d.source_path,
                target_path: d.target_path,
                transform: d.transform,
                is_required: d.is_required,
                default_value: d.default_value,
            });
        }
        return out;
    }

    // Generic fallback: infer flat/nested source paths from sample and suggest identity mapping.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut paths: Vec<String> = Vec::new();
    for sample in samples.iter().take(MAX_PREVIEW_ROWS) {
        let mut p = Vec::new();
        collect_source_paths(sample, "", &mut p);
        for path in p {
            if seen.insert(path.clone()) {
                paths.push(path);
            }
        }
    }

    let lower = |s: &str| s.to_ascii_lowercase();
    let pick = |candidates: &[&str], paths: &[String]| -> Option<String> {
        for cand in candidates {
            if let Some(found) = paths.iter().find(|p| lower(p) == *cand || p.rsplit('.').next().map(|x| lower(x)) == Some((*cand).to_owned())) {
                return Some(found.clone());
            }
        }
        None
    };

    let mut suggest = |source: Option<String>, target: &str, transform: Option<&str>, required: bool| {
        let Some(source_path) = source else { return; };
        if existing_targets.contains(target) || existing_sources.contains(&source_path) {
            return;
        }
        out.push(RecommendedMapping {
            source_path,
            target_path: target.to_owned(),
            transform: transform.map(str::to_owned),
            is_required: required,
            default_value: None,
        });
    };

    suggest(pick(&["id", "uuid", "external_id", "employee_id"], &paths), "external_id", Some("trim"), true);
    suggest(pick(&["nama", "name", "full_name", "nama_lengkap"], &paths), "full_name", Some("trim"), true);
    suggest(pick(&["email"], &paths), "email", Some("trim|lower"), false);
    suggest(pick(&["nip", "employee_number", "nik"], &paths), "employee_number", Some("trim"), false);

    // Also expose remaining top-level paths as optional custom hints (non-required) so user can map quickly.
    for path in paths {
        if out.iter().any(|m| m.source_path == path) || existing_sources.contains(&path) {
            continue;
        }
        // keep list compact
        if out.len() >= 20 { break; }
        let target = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
        if existing_targets.contains(&target) || out.iter().any(|m| m.target_path == target) {
            continue;
        }
        out.push(RecommendedMapping {
            source_path: path,
            target_path: target,
            transform: Some("trim".to_owned()),
            is_required: false,
            default_value: None,
        });
    }

    out
}

/// Laporan pemakaian API, sinkronisasi, & webhook per periode untuk aplikasi pemanggil (`GET /api/v1/reports/usage`).
pub async fn get_application_usage_report(
    application_id: Uuid,
    from: Timestamp,
    to: Timestamp,
) -> Result<UsageReport, IntegrationManageError> {
    if from > to {
        return Err(IntegrationManageError::Validation(
            "Parameter `from` tidak boleh melebihi `to`.".to_owned(),
        ));
    }

    let api_row: Row = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE status IN ('ok', 'succeeded', '200', '201', '202'))::bigint AS succeeded,
            COUNT(*) FILTER (WHERE status IN ('failed', 'error'))::bigint AS failed,
            AVG(duration_ms)::double precision AS avg_duration_ms
         FROM integration_logs
         WHERE application_id = {application_id}
           AND created_at >= {from}
           AND created_at <= {to}"
    )
    .select_one()
    .await?
    .expect("COUNT integration_logs harus mengembalikan satu baris");

    let sync_row: Row = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE s.status = 'succeeded')::bigint AS succeeded,
            COUNT(*) FILTER (WHERE s.status = 'partial')::bigint AS partial,
            COUNT(*) FILTER (WHERE s.status = 'failed')::bigint AS failed,
            COALESCE(SUM((s.counts->>'read')::bigint), 0)::bigint AS records_read,
            COALESCE(SUM((s.counts->>'created')::bigint), 0)::bigint AS records_created,
            COALESCE(SUM((s.counts->>'updated')::bigint), 0)::bigint AS records_updated,
            COALESCE(SUM((s.counts->>'skipped')::bigint), 0)::bigint AS records_skipped,
            COALESCE(SUM((s.counts->>'failed')::bigint), 0)::bigint AS records_failed
         FROM sync_jobs s
         JOIN integrations i ON i.id = s.integration_id
         WHERE (s.requested_by = {application_id} OR i.application_id = {application_id})
           AND s.created_at >= {from}
           AND s.created_at <= {to}"
    )
    .select_one()
    .await?
    .expect("COUNT sync_jobs harus mengembalikan satu baris");

    let wh_row: Row = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE d.status = 'delivered')::bigint AS delivered,
            COUNT(*) FILTER (WHERE d.status = 'pending')::bigint AS pending,
            COUNT(*) FILTER (WHERE d.status = 'failed')::bigint AS failed
         FROM webhook_deliveries d
         JOIN webhook_subscriptions s ON s.id = d.subscription_id
         WHERE s.application_id = {application_id}
           AND d.created_at >= {from}
           AND d.created_at <= {to}"
    )
    .select_one()
    .await?
    .expect("COUNT webhook_deliveries harus mengembalikan satu baris");

    Ok(UsageReport {
        application_id,
        period: UsagePeriod {
            from: from.to_string(),
            to: to.to_string(),
        },
        api_requests: ApiUsageCounts {
            total: api_row.try_get("total")?,
            succeeded: api_row.try_get("succeeded")?,
            failed: api_row.try_get("failed")?,
            avg_duration_ms: api_row.try_get("avg_duration_ms")?,
        },
        sync_jobs: SyncUsageCounts {
            total: sync_row.try_get("total")?,
            succeeded: sync_row.try_get("succeeded")?,
            partial: sync_row.try_get("partial")?,
            failed: sync_row.try_get("failed")?,
            records_read: sync_row.try_get("records_read")?,
            records_created: sync_row.try_get("records_created")?,
            records_updated: sync_row.try_get("records_updated")?,
            records_skipped: sync_row.try_get("records_skipped")?,
            records_failed: sync_row.try_get("records_failed")?,
        },
        webhook_deliveries: WebhookUsageCounts {
            total: wh_row.try_get("total")?,
            delivered: wh_row.try_get("delivered")?,
            pending: wh_row.try_get("pending")?,
            failed: wh_row.try_get("failed")?,
        },
    })
}
