//! Adapter custom `sim_asn` untuk integrasi SIM-ASN BKPSDM Kabupaten Karawang (Bagian G).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::integrations::adapter::{
    AdapterContext, AdapterError, AdapterOutput, CanonicalRecord, ConnectionStage, ConnectionTest,
    Cursor, IntegrationAdapter, PushResult, RawRecord, StageResult,
};
use crate::models::field_mapping::NewFieldMapping;

/// Batas maksimum `per_page` SIM-ASN (Keputusan 9 Des 2026 / O-03).
pub const MAX_PER_PAGE: u32 = 100;

/// Nilai `employee_type` ASN yang dikonsumsi Corpu (`politisi` difilter keluar, O-08).
pub const VALID_ASN_EMPLOYEE_TYPES: &[&str] = &["pns", "pppk", "pppk_pw"];

#[derive(Clone)]
struct CachedToken {
    access_token: String,
    expires_at_epoch: i64,
}

#[derive(Clone, Default)]
pub struct SimAsnAdapter {
    token_cache: Arc<RwLock<HashMap<Uuid, CachedToken>>>,
}

impl fmt::Debug for SimAsnAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimAsnAdapter").finish_non_exhaustive()
    }
}

impl SimAsnAdapter {
    pub const KEY: &'static str = "sim_asn";

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn resolve_base_url(ctx: &AdapterContext) -> Result<String, AdapterError> {
        let raw = ctx
            .integration
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                ctx.integration
                    .config
                    .get("base_url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                AdapterError::InvalidConfig("base_url integrasi SIM-ASN belum diisi".to_owned())
            })?;

        if !raw.starts_with("https://") && !raw.starts_with("http://") {
            return Err(AdapterError::InvalidConfig(
                "base_url SIM-ASN harus diawali http:// atau https://".to_owned(),
            ));
        }
        Ok(raw.trim_end_matches('/').to_owned())
    }

    async fn acquire_token(
        &self,
        ctx: &AdapterContext,
        base_url: &str,
        force_refresh: bool,
    ) -> Result<(String, i64), AdapterError> {
        let now_epoch = Timestamp::from(laravel::now()).as_second();
        if !force_refresh {
            let cache = self
                .token_cache
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = cache.get(&ctx.integration.id)
                && now_epoch < entry.expires_at_epoch
            {
                let remaining = entry.expires_at_epoch - now_epoch + 60;
                return Ok((entry.access_token.clone(), remaining));
            }
        }

        let token_path = ctx
            .integration
            .config
            .get("token_path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("/oauth/token");
        let token_url = if token_path.starts_with("https://") || token_path.starts_with("http://") {
            token_path.to_owned()
        } else if token_path.starts_with('/') {
            format!("{base_url}{token_path}")
        } else {
            format!("{base_url}/{token_path}")
        };

        let client_id = ctx
            .integration
            .config
            .get("client_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| ctx.secrets.get("client_id"))
            .ok_or_else(|| {
                AdapterError::InvalidConfig("client_id SIM-ASN belum diisi".to_owned())
            })?;
        let client_secret = ctx.secrets.require("client_secret")?;
        let scope = ctx
            .integration
            .config
            .get("scope")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("*");

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let resp = ctx
            .http
            .post(&token_url)
            .accept_json()
            .timeout(timeout_ms.milliseconds())
            .json(json!({
                "grant_type": "client_credentials",
                "client_id": client_id,
                "client_secret": client_secret,
                "scope": scope,
            }))
            .await
            .map_err(|err| AdapterError::AuthFailed(format!("gagal meminta token SIM-ASN: {err}")))?;

        let status = resp.status().as_u16();
        if !resp.successful() {
            return Err(AdapterError::AuthFailed(format!(
                "endpoint token SIM-ASN mengembalikan status {status}"
            )));
        }

        let token_json: Value = resp.json().map_err(|err| {
            AdapterError::AuthFailed(format!("respons token SIM-ASN bukan JSON valid: {err}"))
        })?;
        let access_token = token_json
            .get("access_token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AdapterError::AuthFailed("respons token SIM-ASN tidak memuat access_token".to_owned())
            })?
            .to_owned();

        let expires_in = token_json
            .get("expires_in")
            .and_then(Value::as_i64)
            .unwrap_or(3600);
        let ttl = expires_in.saturating_sub(60).max(0);
        if !force_refresh && ttl > 0 {
            let mut cache = self
                .token_cache
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            cache.insert(
                ctx.integration.id,
                CachedToken {
                    access_token: access_token.clone(),
                    expires_at_epoch: now_epoch + ttl,
                },
            );
        }

        Ok((access_token, expires_in))
    }

    fn resolve_page_and_size(ctx: &AdapterContext) -> Result<(u32, u32), AdapterError> {
        let configured_size = ctx
            .integration
            .config
            .get("page_size")
            .and_then(Value::as_u64)
            .or_else(|| {
                ctx.endpoint
                    .pagination
                    .as_ref()
                    .and_then(|p| p.get("size").or_else(|| p.get("default_per_page")))
                    .and_then(Value::as_u64)
            })
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(MAX_PER_PAGE);

        let (page, per_page) = match ctx.pagination.as_ref() {
            Some(Cursor::Page { page, per_page }) => (*page, *per_page),
            None => (1, configured_size),
            Some(_) => {
                return Err(AdapterError::InvalidConfig(
                    "adapter sim_asn hanya mendukung Cursor::Page".to_owned(),
                ));
            }
        };

        Ok((page.max(1), per_page.clamp(1, MAX_PER_PAGE)))
    }

    fn build_endpoint_url(
        base_url: &str,
        endpoint_path: &str,
        params: &Value,
    ) -> Result<(String, Vec<(String, String)>), AdapterError> {
        let trimmed = endpoint_path.trim();
        if trimmed.contains("://") {
            return Err(AdapterError::InvalidConfig(
                "endpoint.path tidak boleh mengandung URL absolut".to_owned(),
            ));
        }
        let mut path = if trimmed.is_empty() {
            "/api/pegawai".to_owned()
        } else if trimmed.starts_with('/') {
            trimmed.to_owned()
        } else {
            format!("/{trimmed}")
        };

        // Substitusi placeholder path, mis. `/api/pegawai/{id}` + params {"id": 123}.
        let mut used_keys: HashSet<String> = HashSet::new();
        if let Some(obj) = params.as_object() {
            for (key, val) in obj {
                let placeholder = format!("{{{key}}}");
                if !path.contains(&placeholder) {
                    continue;
                }
                let replacement = match val {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => {
                        return Err(AdapterError::InvalidConfig(format!(
                            "parameter path `{key}` harus berupa nilai skalar"
                        )));
                    }
                };
                path = path.replace(&placeholder, &replacement);
                used_keys.insert(key.clone());
            }
        }
        if path.contains('{') && path.contains('}') {
            return Err(AdapterError::InvalidConfig(format!(
                "parameter path pada `{path}` belum terpenuhi"
            )));
        }

        // Sisa params non-path dikirim sebagai query string (kecuali page/per_page).
        let mut query = Vec::new();
        if let Some(obj) = params.as_object() {
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            for key in keys {
                if used_keys.contains(key.as_str()) || key == "page" || key == "per_page" {
                    continue;
                }
                match &obj[key] {
                    Value::String(s) => query.push((key.clone(), s.clone())),
                    Value::Number(n) => query.push((key.clone(), n.to_string())),
                    Value::Bool(b) => query.push((key.clone(), b.to_string())),
                    _ => {}
                }
            }
        }

        Ok((format!("{base_url}{path}"), query))
    }
}

#[async_trait]
impl IntegrationAdapter for SimAsnAdapter {
    fn key(&self) -> &'static str {
        Self::KEY
    }

    async fn test(&self, ctx: &AdapterContext) -> ConnectionTest {
        let mut stages = Vec::new();
        let base_url = match Self::resolve_base_url(ctx) {
            Ok(url) => url,
            Err(err) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Auth,
                    ok: false,
                    duration_ms: 0,
                    detail: err.to_string(),
                });
                return ConnectionTest::from_stages(stages);
            }
        };

        let auth_start = Instant::now();
        let token = match self.acquire_token(ctx, &base_url, true).await {
            Ok((token, expires_in)) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Auth,
                    ok: true,
                    duration_ms: auth_start.elapsed().as_millis() as u64,
                    detail: format!("token diterima, berlaku {expires_in} detik"),
                });
                token
            }
            Err(err) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Auth,
                    ok: false,
                    duration_ms: auth_start.elapsed().as_millis() as u64,
                    detail: err.to_string(),
                });
                return ConnectionTest::from_stages(stages);
            }
        };

        let sample_start = Instant::now();
        let (url, extra_query) =
            match Self::build_endpoint_url(&base_url, &ctx.endpoint.path, &ctx.params) {
                Ok(v) => v,
                Err(err) => {
                    stages.push(StageResult {
                        stage: ConnectionStage::Sample,
                        ok: false,
                        duration_ms: sample_start.elapsed().as_millis() as u64,
                        detail: err.to_string(),
                    });
                    return ConnectionTest::from_stages(stages);
                }
            };

        let mut query = vec![
            ("page".to_owned(), "1".to_owned()),
            ("per_page".to_owned(), "1".to_owned()),
        ];
        query.extend(extra_query);

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        match ctx
            .http
            .get(&url)
            .token(&token)
            .accept_json()
            .timeout(timeout_ms.milliseconds())
            .query(&query)
            .await
        {
            Ok(resp) => {
                let status = resp.status().as_u16();
                stages.push(StageResult {
                    stage: ConnectionStage::Sample,
                    ok: resp.successful(),
                    duration_ms: sample_start.elapsed().as_millis() as u64,
                    detail: format!("HTTP {status}"),
                });
            }
            Err(err) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Sample,
                    ok: false,
                    duration_ms: sample_start.elapsed().as_millis() as u64,
                    detail: format!("gagal memanggil sampel pegawai: {err}"),
                });
            }
        }

        ConnectionTest::from_stages(stages)
    }

    async fn fetch(&self, ctx: AdapterContext) -> Result<AdapterOutput, AdapterError> {
        match self.fetch_once(&ctx).await {
            Err(AdapterError::AuthFailed(err)) => {
                let Some(promoted) = ctx.secrets.with_fallbacks_promoted() else {
                    return Err(AdapterError::AuthFailed(err));
                };
                self.evict_cached_token(ctx.integration.id);
                let mut retry_ctx = ctx;
                retry_ctx.secrets = promoted;
                self.fetch_once(&retry_ctx).await
            }
            other => other,
        }
    }

    async fn push(
        &self,
        _ctx: AdapterContext,
        _records: Vec<CanonicalRecord>,
    ) -> Result<PushResult, AdapterError> {
        Err(AdapterError::UnsupportedOperation(
            "adapter sim_asn hanya mendukung sinkronisasi inbound".to_owned(),
        ))
    }
}

impl SimAsnAdapter {
    fn evict_cached_token(&self, integration_id: Uuid) {
        let mut cache = self
            .token_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        cache.remove(&integration_id);
    }

    async fn fetch_once(&self, ctx: &AdapterContext) -> Result<AdapterOutput, AdapterError> {
        let base_url = Self::resolve_base_url(ctx)?;
        let (page, per_page) = Self::resolve_page_and_size(ctx)?;
        let (token, _) = self.acquire_token(ctx, &base_url, false).await?;
        let (url, extra_query) =
            Self::build_endpoint_url(&base_url, &ctx.endpoint.path, &ctx.params)?;

        let mut query = vec![
            ("page".to_owned(), page.to_string()),
            ("per_page".to_owned(), per_page.to_string()),
        ];
        query.extend(extra_query);

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let resp = ctx
            .http
            .get(&url)
            .token(&token)
            .accept_json()
            .timeout(timeout_ms.milliseconds())
            .query(&query)
            .await
            .map_err(|err| AdapterError::Http {
                status: None,
                message: err.to_string(),
                retryable: true,
            })?;

        let status = resp.status().as_u16();
        if !resp.successful() {
            return Err(if status == 401 || status == 403 {
                AdapterError::AuthFailed(format!("SIM-ASN menolak token ({status})"))
            } else if status == 429 || status >= 500 {
                AdapterError::Http {
                    status: Some(status),
                    message: format!("SIM-ASN mengembalikan status {status}"),
                    retryable: true,
                }
            } else {
                AdapterError::Http {
                    status: Some(status),
                    message: format!("SIM-ASN mengembalikan status {status}"),
                    retryable: false,
                }
            });
        }

        let body: Value = resp
            .json()
            .map_err(|err| AdapterError::Decode(format!("respons SIM-ASN bukan JSON valid: {err}")))?;

        let items = body
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| AdapterError::Decode("paginator SIM-ASN tidak memuat array `data`".to_owned()))?;

        let current_page = body
            .get("current_page")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(page);
        let last_page = body
            .get("last_page")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(current_page);
        let total_reported = body.get("total").and_then(Value::as_u64);

        let records = items
            .iter()
            .map(|item| RawRecord {
                external_id: item.get("id").and_then(Value::as_str).map(str::to_owned),
                data: item.clone(),
            })
            .collect();

        // Bagian G.6 & G.7b #5: berhenti saat current_page >= last_page, bukan saat data kosong.
        let exhausted = current_page >= last_page;
        let next_cursor = if exhausted {
            None
        } else {
            Some(Cursor::Page {
                page: current_page + 1,
                per_page,
            })
        };

        Ok(AdapterOutput {
            records,
            next_cursor,
            exhausted,
            total_reported,
        })
    }
}

/// Daftar mapping kanonis `employees` terverifikasi dari sampel nyata SIM-ASN (Bagian G.6).
#[must_use]
pub fn default_employee_field_mappings(endpoint_id: Uuid) -> Vec<NewFieldMapping> {
    type MappingSpec = (
        &'static str,
        &'static str,
        Option<&'static str>,
        bool,
        Option<&'static str>,
    );
    let spec: &[MappingSpec] = &[
        ("id", "external_id", Some("trim"), true, None),
        ("jenis", "employee_type", Some("trim|lower"), true, None),
        ("nip", "employee_number", Some("trim"), false, None),
        ("nip_lama", "legacy_employee_number", Some("trim"), false, None),
        ("pns_id", "national_employee_id", Some("trim"), false, None),
        ("nama", "full_name", Some("trim"), true, None),
        ("nama_lengkap", "full_name_with_titles", Some("trim"), false, None),
        ("gelar_depan", "title_prefix", Some("trim"), false, None),
        ("gelar_belakang", "title_suffix", Some("trim"), false, None),
        ("jenis_kelamin", "gender", Some("trim|lower"), false, None),
        ("tempat_lahir", "birth_place", Some("trim"), false, None),
        ("tanggal_lahir", "birth_date", Some("iso8601_date"), false, None),
        ("agama", "religion", Some("trim|lower"), false, None),
        ("status", "employment_status", Some("trim|lower"), false, None),
        (
            "tanggal_mulai_bekerja",
            "started_at",
            Some("iso8601_date"),
            false,
            None,
        ),
        (
            "tanggal_selesai_bekerja",
            "ended_at",
            Some("iso8601_date"),
            false,
            None,
        ),
        (
            "tanggal_pensiun.tanggal_pensiun",
            "retirement_date",
            Some("iso8601_date"),
            false,
            None,
        ),
        ("masa_kerja", "years_of_service", None, false, None),
        ("skpd.id", "organization_external_id", None, false, None),
        ("skpd.nama", "organization_name", Some("trim"), false, None),
        (
            "skpd.singkatan",
            "organization_short_name",
            Some("trim"),
            false,
            None,
        ),
        ("skpd.jenis", "organization_type", Some("trim|lower"), false, None),
        ("unit_kerja.id", "unit_external_id", None, false, None),
        ("unit_kerja.nama", "unit_name", Some("trim"), false, None),
        ("custom_fields", "custom_fields", None, false, Some("[]")),
    ];

    spec.iter()
        .map(
            |(source_path, target_path, transform, is_required, default_value)| NewFieldMapping {
                id: Uuid::now_v7(),
                endpoint_id,
                source_path: (*source_path).to_owned(),
                target_path: (*target_path).to_owned(),
                transform: transform.map(str::to_owned),
                is_required: *is_required,
                default_value: default_value.map(str::to_owned),
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::SimAsnAdapter;
    use serde_json::json;

    #[test]
    fn build_endpoint_url_substitutes_path_params_and_forwards_query() {
        let (url, query) = SimAsnAdapter::build_endpoint_url(
            "https://example.test",
            "/api/pegawai/{id}",
            &json!({ "id": 123, "expand": "skpd", "page": 9 }),
        )
        .expect("URL harus terbentuk");

        assert_eq!(url, "https://example.test/api/pegawai/123");
        assert!(query.contains(&("expand".to_owned(), "skpd".to_owned())));
        assert!(!query.iter().any(|(k, _)| k == "id" || k == "page"));
    }

    #[test]
    fn build_endpoint_url_rejects_unfilled_placeholder() {
        let result = SimAsnAdapter::build_endpoint_url(
            "https://example.test",
            "/api/pegawai/{id}",
            &json!({}),
        );
        assert!(result.is_err());
    }
}
