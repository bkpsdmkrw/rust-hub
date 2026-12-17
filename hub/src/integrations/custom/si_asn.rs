//! Adapter custom `si_asn` untuk integrasi SI-ASN BKN (Bagian G.10 & T07).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::http::client::PendingRequest;
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::integrations::adapter::{
    AdapterContext, AdapterError, AdapterOutput, CanonicalRecord, ConnectionStage, ConnectionTest,
    Cursor, IntegrationAdapter, PushResult, RawRecord, StageResult,
};

#[derive(Clone)]
struct CachedToken {
    access_token: String,
    expires_at_epoch: i64,
}

enum AuthMaterial {
    None,
    Header { name: String, value: String },
    Query { name: String, value: String },
    Bearer(String),
    Basic(String),
    SiasnOAuth2 {
        access_token: String,
        static_token: Option<String>,
    },
}

#[derive(Clone, Default)]
pub struct SiAsnAdapter {
    token_cache: Arc<RwLock<HashMap<Uuid, CachedToken>>>,
}

impl fmt::Debug for SiAsnAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SiAsnAdapter").finish_non_exhaustive()
    }
}

impl SiAsnAdapter {
    pub const KEY: &'static str = "si_asn";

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
                AdapterError::InvalidConfig("base_url integrasi SI-ASN belum diisi".to_owned())
            })?;

        if !raw.starts_with("https://") && !raw.starts_with("http://") {
            return Err(AdapterError::InvalidConfig(
                "base_url SI-ASN harus diawali http:// atau https://".to_owned(),
            ));
        }
        Ok(raw.trim_end_matches('/').to_owned())
    }

    async fn resolve_auth(
        &self,
        ctx: &AdapterContext,
        base_url: &str,
        force_refresh: bool,
    ) -> Result<(AuthMaterial, String), AdapterError> {
        match ctx.integration.auth_type.as_str() {
            "none" => Ok((AuthMaterial::None, "tanpa autentikasi".to_owned())),
            "api_key" => {
                let api_key = ctx.secrets.require("api_key")?.to_owned();
                let header_name = ctx
                    .integration
                    .config
                    .get("api_key_name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("X-API-Key")
                    .to_owned();
                let in_query = ctx
                    .integration
                    .config
                    .get("api_key_in")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("query"));
                if in_query {
                    Ok((
                        AuthMaterial::Query {
                            name: header_name,
                            value: api_key,
                        },
                        "API key query siap".to_owned(),
                    ))
                } else {
                    Ok((
                        AuthMaterial::Header {
                            name: header_name,
                            value: api_key,
                        },
                        "API key header siap".to_owned(),
                    ))
                }
            }
            "bearer" => {
                let token = ctx
                    .secrets
                    .get("token")
                    .or_else(|| ctx.secrets.get("access_token"))
                    .or_else(|| ctx.secrets.get("api_key"))
                    .ok_or_else(|| AdapterError::MissingSecret("token".to_owned()))?
                    .to_owned();
                Ok((AuthMaterial::Bearer(token), "Bearer token siap".to_owned()))
            }
            "basic" => {
                let username = ctx
                    .integration
                    .config
                    .get("username")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ctx.secrets.get("username"))
                    .ok_or_else(|| {
                        AdapterError::InvalidConfig("username SI-ASN belum diisi".to_owned())
                    })?;
                let password = ctx.secrets.require("password")?;
                let encoded = STANDARD.encode(format!("{username}:{password}"));
                Ok((
                    AuthMaterial::Basic(format!("Basic {encoded}")),
                    "Kredensial Basic siap".to_owned(),
                ))
            }
            "oauth2_cc" | "siasn_oauth2" => {
                let is_siasn_basic = ctx.integration.auth_type == "siasn_oauth2";
                if is_siasn_basic {
                    let token_url = Self::resolve_token_url(&ctx.integration, base_url);
                    let username = ctx
                        .integration
                        .config
                        .get("username")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| ctx.secrets.get("username"))
                        .ok_or_else(|| {
                            AdapterError::InvalidConfig("username SI-ASN belum diisi".to_owned())
                        })?;
                    let password = ctx.secrets.require("password")?;
                    let basic = STANDARD.encode(format!("{username}:{password}"));

                    let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
                    let resp = ctx
                        .http
                        .post(&token_url)
                        .header("authorization", &format!("Basic {basic}"))
                        .form(&[("grant_type", "client_credentials")])
                        .timeout(timeout_ms.milliseconds())
                        .await
                        .map_err(|err| {
                            AdapterError::AuthFailed(format!(
                                "gagal meminta token SI-ASN: {err}"
                            ))
                        })?;

                    let status = resp.status().as_u16();
                    if !resp.successful() {
                        return Err(AdapterError::AuthFailed(format!(
                            "endpoint token SI-ASN mengembalikan status {status}"
                        )));
                    }

                    let token_json: Value = resp.json().map_err(|err| {
                        AdapterError::AuthFailed(format!(
                            "respons token SI-ASN bukan JSON valid: {err}"
                        ))
                    })?;
                    let access_token = token_json
                        .get("access_token")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            AdapterError::AuthFailed(
                                "respons token SI-ASN tidak memuat access_token".to_owned(),
                            )
                        })?
                        .to_owned();

                    let static_token = ctx
                        .secrets
                        .get("static_token")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let expires_in = token_json
                        .get("expires_in")
                        .and_then(Value::as_i64)
                        .unwrap_or(3600);
                    let ttl = expires_in.saturating_sub(60).max(0);
                    let now_epoch = Timestamp::from(laravel::now()).as_second();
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

                    return Ok((
                        AuthMaterial::SiasnOAuth2 {
                            access_token,
                            static_token,
                        },
                        format!("token SI-ASN diterima, berlaku {expires_in} detik"),
                    ));
                }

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
                        return Ok((
                            AuthMaterial::Bearer(entry.access_token.clone()),
                            format!("token cache valid ({remaining} detik tersisa)"),
                        ));
                    }
                }

                let token_url = Self::resolve_token_url(&ctx.integration, base_url);
                let client_id = ctx
                    .integration
                    .config
                    .get("client_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ctx.secrets.get("client_id"))
                    .ok_or_else(|| {
                        AdapterError::InvalidConfig("client_id SI-ASN belum diisi".to_owned())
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
                    .map_err(|err| {
                        AdapterError::AuthFailed(format!("gagal meminta token SI-ASN: {err}"))
                    })?;

                let status = resp.status().as_u16();
                if !resp.successful() {
                    return Err(AdapterError::AuthFailed(format!(
                        "endpoint token SI-ASN mengembalikan status {status}"
                    )));
                }

                let token_json: Value = resp.json().map_err(|err| {
                    AdapterError::AuthFailed(format!(
                        "respons token SI-ASN bukan JSON valid: {err}"
                    ))
                })?;
                let access_token = token_json
                    .get("access_token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AdapterError::AuthFailed(
                            "respons token SI-ASN tidak memuat access_token".to_owned(),
                        )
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

                Ok((
                    AuthMaterial::Bearer(access_token),
                    format!("token diterima, berlaku {expires_in} detik"),
                ))
            }
            other => Err(AdapterError::InvalidConfig(format!(
                "auth_type `{other}` tidak didukung adapter si_asn"
            ))),
        }
    }

    fn apply_auth(
        req: PendingRequest,
        auth: &AuthMaterial,
        query: &mut Vec<(String, String)>,
    ) -> PendingRequest {
        match auth {
            AuthMaterial::None => req,
            AuthMaterial::Header { name, value } => req.header(name, value),
            AuthMaterial::Query { name, value } => {
                query.push((name.clone(), value.clone()));
                req
            }
            AuthMaterial::Bearer(token) => req.token(token),
            AuthMaterial::Basic(header_val) => req.header("authorization", header_val),
            AuthMaterial::SiasnOAuth2 { access_token, static_token } => {
                let mut req = req.token(access_token);
                if let Some(static_token) = static_token {
                    // BKN memakai header `Auth: bearer <STATIC_TOKEN>` (lowercase).
                    req = req.header("auth", &format!("bearer {static_token}"));
                }
                req
            }
        }
    }

    fn build_endpoint_url(
        base_url: &str,
        raw_path: &str,
        params: &Value,
    ) -> Result<(String, Vec<(String, String)>), AdapterError> {
        let trimmed = raw_path.trim();
        if trimmed.contains("://") {
            return Err(AdapterError::InvalidConfig(
                "endpoint.path tidak boleh mengandung URL absolut".to_owned(),
            ));
        }

        let mut path = if trimmed.is_empty() || trimmed == "/" {
            "/api/pns".to_owned()
        } else if trimmed.starts_with('/') {
            trimmed.to_owned()
        } else {
            format!("/{trimmed}")
        };

        let mut used_keys = HashSet::new();
        if let Some(obj) = params.as_object() {
            for (k, v) in obj {
                let placeholder = format!("{{{k}}}");
                if path.contains(&placeholder) {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        _ => {
                            return Err(AdapterError::InvalidConfig(format!(
                                "parameter path `{k}` harus skalar"
                            )));
                        }
                    };
                    path = path.replace(&placeholder, &s);
                    used_keys.insert(k.as_str());
                }
            }
        }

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

    fn resolve_token_url(integration: &crate::models::integration::Integration, base_url: &str) -> String {
        let token_url = integration
            .config
            .get("token_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                integration
                    .config
                    .get("token_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("/oauth/token");

        if token_url.starts_with("https://") || token_url.starts_with("http://") {
            token_url.to_owned()
        } else if token_url.starts_with('/') {
            format!("{base_url}{token_url}")
        } else {
            format!("{base_url}/{token_url}")
        }
    }

    fn extract_external_id(item: &Value) -> Option<String> {
        for key in ["id", "pns_id", "nipBaru", "nip_baru", "nip", "asn_id"] {
            match item.get(key) {
                Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.trim().to_owned()),
                Some(Value::Number(n)) => return Some(n.to_string()),
                _ => {}
            }
        }
        None
    }

    fn evict_cached_token(&self, integration_id: Uuid) {
        let mut cache = self
            .token_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        cache.remove(&integration_id);
    }

    async fn fetch_once(&self, ctx: &AdapterContext) -> Result<AdapterOutput, AdapterError> {
        let base_url = Self::resolve_base_url(ctx)?;
        let (auth, _) = self.resolve_auth(ctx, &base_url, false).await?;
        let (url, mut query) =
            Self::build_endpoint_url(&base_url, &ctx.endpoint.path, &ctx.params)?;

        let (page, per_page, offset, cursor_token) = match ctx.pagination.as_ref() {
            Some(Cursor::Page { page, per_page }) => {
                ((*page).max(1), (*per_page).clamp(1, 100), None, None)
            }
            Some(Cursor::Offset { offset, limit }) => {
                (1, (*limit).clamp(1, 100), Some(*offset), None)
            }
            Some(Cursor::Token { cursor, limit }) => {
                (1, limit.unwrap_or(100).clamp(1, 100), None, Some(cursor.clone()))
            }
            None => (1, 100, None, None),
        };

        if let Some(off) = offset {
            query.push(("offset".to_owned(), off.to_string()));
            query.push(("limit".to_owned(), per_page.to_string()));
        } else if let Some(tok) = cursor_token {
            query.push(("cursor".to_owned(), tok));
            query.push(("limit".to_owned(), per_page.to_string()));
        } else {
            query.push(("page".to_owned(), page.to_string()));
            query.push(("per_page".to_owned(), per_page.to_string()));
        }

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let req = Self::apply_auth(
            ctx.http
                .get(&url)
                .accept_json()
                .timeout(timeout_ms.milliseconds()),
            &auth,
            &mut query,
        )
        .query(&query);

        let resp = req.await.map_err(|err| AdapterError::Http {
            status: None,
            message: err.to_string(),
            retryable: true,
        })?;

        let status = resp.status().as_u16();
        if !resp.successful() {
            return Err(if status == 401 || status == 403 {
                AdapterError::AuthFailed(format!("SI-ASN menolak autentikasi ({status})"))
            } else if status == 429 || status >= 500 {
                AdapterError::Http {
                    status: Some(status),
                    message: format!("SI-ASN mengembalikan status {status}"),
                    retryable: true,
                }
            } else {
                AdapterError::Http {
                    status: Some(status),
                    message: format!("SI-ASN mengembalikan status {status}"),
                    retryable: false,
                }
            });
        }

        let body: Value = resp
            .json()
            .map_err(|err| AdapterError::Decode(format!("respons SI-ASN bukan JSON valid: {err}")))?;

        let items: Vec<Value> = match body.get("data") {
            Some(Value::Array(arr)) => arr.clone(),
            Some(obj @ Value::Object(_)) => vec![obj.clone()],
            None if body.is_array() => body.as_array().cloned().unwrap_or_default(),
            None if body.is_object() => vec![body.clone()],
            _ => {
                return Err(AdapterError::Decode(
                    "respons SI-ASN tidak memuat `data` yang valid".to_owned(),
                ));
            }
        };

        let records: Vec<RawRecord> = items
            .into_iter()
            .map(|item| RawRecord {
                external_id: Self::extract_external_id(&item),
                data: item,
            })
            .collect();

        let total_reported = body
            .get("total")
            .or_else(|| body.pointer("/meta/total"))
            .and_then(Value::as_u64);

        if let Some(off) = offset {
            let next_offset = off + records.len() as u64;
            let exhausted = match total_reported {
                Some(total) => next_offset >= total || records.is_empty(),
                None => records.len() < per_page as usize || records.is_empty(),
            };
            return Ok(AdapterOutput {
                records,
                next_cursor: (!exhausted).then_some(Cursor::Offset {
                    offset: next_offset,
                    limit: per_page,
                }),
                exhausted,
                total_reported,
            });
        }

        if let Some(next_tok) = body
            .get("next_cursor")
            .or_else(|| body.pointer("/meta/next_cursor"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(AdapterOutput {
                exhausted: records.is_empty(),
                next_cursor: (!records.is_empty()).then(|| Cursor::Token {
                    cursor: next_tok.to_owned(),
                    limit: Some(per_page),
                }),
                records,
                total_reported,
            });
        }

        let current_page = body
            .get("current_page")
            .or_else(|| body.pointer("/meta/current_page"))
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(page);
        let last_page = body
            .get("last_page")
            .or_else(|| body.pointer("/meta/last_page"))
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(current_page);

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

#[async_trait]
impl IntegrationAdapter for SiAsnAdapter {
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
        let auth = match self.resolve_auth(ctx, &base_url, true).await {
            Ok((auth, detail)) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Auth,
                    ok: true,
                    duration_ms: auth_start.elapsed().as_millis() as u64,
                    detail,
                });
                auth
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
        let (url, mut query) =
            match Self::build_endpoint_url(&base_url, &ctx.endpoint.path, &ctx.params) {
                Ok(res) => res,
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

        if !url.contains('{') {
            query.push(("page".to_owned(), "1".to_owned()));
            query.push(("per_page".to_owned(), "1".to_owned()));
        }

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let req = Self::apply_auth(
            ctx.http
                .get(&url)
                .accept_json()
                .timeout(timeout_ms.milliseconds()),
            &auth,
            &mut query,
        )
        .query(&query);

        match req.await {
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
                    detail: format!("gagal memanggil sampel SI-ASN: {err}"),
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
            "adapter si_asn hanya mendukung sinkronisasi inbound".to_owned(),
        ))
    }
}
