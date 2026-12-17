//! Use case konsumsi resource kanonis, `meta.stale`, dan kompatibilitas v1 (Bagian G.9–G.10, H.2).

use std::fmt;

use laravel::http::client::Client;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::actions::credentials::{self, CredentialActionError};
use crate::crypto::CredentialBox;
use crate::integrations::adapter::{AdapterContext, AdapterError, CanonicalRecord};
use crate::integrations::registry::AdapterRegistry;
use crate::models::resource_record::{self, ResourceListQuery, ResourceRecord};
use crate::models::{integration, integration_endpoint};
use crate::sync::mapper::compute_checksum;

#[derive(Debug)]
pub enum ResourceActionError {
    NotFound,
    Internal(laravel::Error),
}

impl fmt::Display for ResourceActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("Resource tidak ditemukan."),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for ResourceActionError {}

impl From<laravel::Error> for ResourceActionError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug)]
pub enum TteSignError {
    NotFound,
    EndpointNotFound,
    AdapterUnavailable(String),
    Credentials(CredentialActionError),
    Adapter(AdapterError),
    Internal(laravel::Error),
}

impl fmt::Display for TteSignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("Integrasi TTE tidak tersedia untuk aplikasi ini."),
            Self::EndpointNotFound => f.write_str("Endpoint outbound TTE sign belum dikonfigurasi."),
            Self::AdapterUnavailable(msg) => write!(f, "Adapter TTE tidak tersedia: {msg}"),
            Self::Credentials(err) => write!(f, "Gagal membuka kredensial TTE: {err}"),
            Self::Adapter(err) => write!(f, "{err}"),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for TteSignError {}

impl From<laravel::Error> for TteSignError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<CredentialActionError> for TteSignError {
    fn from(err: CredentialActionError) -> Self {
        Self::Credentials(err)
    }
}

impl From<AdapterError> for TteSignError {
    fn from(err: AdapterError) -> Self {
        Self::Adapter(err)
    }
}

#[must_use]
pub fn format_canonical_record(record: &ResourceRecord) -> Value {
    let mut map = match &record.payload {
        Value::Object(obj) => obj.clone(),
        other => {
            let mut m = Map::new();
            m.insert("value".to_owned(), other.clone());
            m
        }
    };

    map.insert("external_id".to_owned(), json!(record.external_id));
    map.insert("synced_at".to_owned(), json!(record.synced_at.to_string()));
    if let Some(updated) = record.source_updated_at {
        map.entry("source_updated_at".to_owned())
            .or_insert_with(|| json!(updated.to_string()));
    }

    Value::Object(map)
}

#[must_use]
pub fn is_record_stale(record: &ResourceRecord, now: Timestamp) -> bool {
    record.expires_at.is_some_and(|exp| exp < now)
}

fn build_single_record_envelope(
    record: &ResourceRecord,
    integration_code: String,
    now: Timestamp,
) -> Value {
    json!({
        "data": format_canonical_record(record),
        "meta": {
            "resource": record.resource,
            "integration": integration_code,
            "synced_at": record.synced_at.to_string(),
            "stale": is_record_stale(record, now),
            "checksum": record.checksum,
        }
    })
}

/// Sajikan daftar resource kanonis terpaginasi (`GET /api/v1/resources/{resource}`).
pub async fn list_canonical_resources(
    query: ResourceListQuery,
) -> Result<Value, ResourceActionError> {
    if let Some(ref code) = query.integration_code
        && integration::find_visible_to_application(query.application_id, code)
            .await?
            .is_none()
    {
        return Err(ResourceActionError::NotFound);
    }

    let page = resource_record::paginate_visible(&query).await?;
    let now: Timestamp = laravel::now().into();

    let data: Vec<Value> = page.records.iter().map(format_canonical_record).collect();
    let stale = page.records.iter().any(|r| is_record_stale(r, now));
    let synced_at = page
        .records
        .iter()
        .map(|r| r.synced_at)
        .max()
        .map(|ts| ts.to_string());
    let checksum = compute_checksum(&Value::Array(data.clone()));

    Ok(json!({
        "data": data,
        "meta": {
            "page": page.page,
            "current_page": page.page,
            "per_page": page.per_page,
            "total": page.total,
            "last_page": page.last_page,
            "synced_at": synced_at,
            "stale": stale,
            "full_sync_required": page.full_sync_required,
            "checksum": checksum,
        }
    }))
}

/// Ambil satu record kanonis terisolasi `application_id` (`GET /api/v1/resources/{resource}/{external_id}`).
pub async fn get_canonical_resource(
    application_id: Uuid,
    resource: &str,
    external_id: &str,
    integration_code: Option<&str>,
) -> Result<Option<Value>, ResourceActionError> {
    if let Some(code) = integration_code
        && integration::find_visible_to_application(application_id, code)
            .await?
            .is_none()
    {
        return Ok(None);
    }

    let Some((record, resolved_int_code)) =
        resource_record::find_one_visible(application_id, resource, external_id, integration_code)
            .await?
    else {
        return Ok(None);
    };

    let now: Timestamp = laravel::now().into();
    Ok(Some(build_single_record_envelope(
        &record,
        resolved_int_code,
        now,
    )))
}

/// Alias v1 `GET /api/v1/si-asn/pegawai/{nip}` memakai data kanonis terisolasi aplikasi.
pub async fn get_si_asn_employee_by_nip(
    application_id: Uuid,
    nip: &str,
) -> Result<Option<Value>, ResourceActionError> {
    let Some((record, resolved_int_code)) =
        resource_record::find_si_asn_employee_visible(application_id, nip).await?
    else {
        return Ok(None);
    };

    let now: Timestamp = laravel::now().into();
    Ok(Some(build_single_record_envelope(
        &record,
        resolved_int_code,
        now,
    )))
}

/// Teruskan penandatanganan elektronik TTE lewat `AdapterRegistry` tunggal (Bagian G.10).
pub async fn execute_tte_sign(
    application_id: Uuid,
    payload: Value,
    registry: &AdapterRegistry,
    crypto_box: &CredentialBox,
    http: Client,
) -> Result<Value, TteSignError> {
    let integration = integration::find_visible_to_application(application_id, "tte")
        .await?
        .filter(|i| i.status == "active")
        .ok_or(TteSignError::NotFound)?;

    let endpoint = match integration_endpoint::find_by_code(integration.id, "sign").await? {
        Some(ep) => Some(ep),
        None => integration_endpoint::find_by_code(integration.id, "documents.sign").await?,
    }
    .filter(|ep| ep.direction == "outbound")
    .ok_or(TteSignError::EndpointNotFound)?;

    let adapter = registry
        .resolve_for(&integration)
        .map_err(|err| TteSignError::AdapterUnavailable(err.to_string()))?;

    let secrets = credentials::load_secret_bag(crypto_box, integration.id).await?;
    let resource = endpoint
        .resource
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "signatures".to_owned());

    let external_id = payload
        .get("external_id")
        .or_else(|| payload.get("document_id"))
        .or_else(|| payload.get("nik"))
        .and_then(|v| match v {
            Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| Uuid::now_v7().to_string());

    let integration_code = integration.code.clone();
    let result = adapter
        .push(
            AdapterContext {
                integration,
                secrets,
                endpoint,
                params: json!({}),
                pagination: None,
                http,
            },
            vec![CanonicalRecord {
                resource,
                external_id,
                payload,
            }],
        )
        .await?;

    Ok(json!({
        "data": {
            "integration": integration_code,
            "accepted": result.accepted,
            "failed": result.failed,
            "errors": result.errors,
        }
    }))
}
