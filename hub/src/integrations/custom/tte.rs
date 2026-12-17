//! Adapter custom `tte` untuk layanan Tanda Tangan Elektronik (Bagian G.10 & T07).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::http::Method;
use laravel::http::client::PendingRequest;
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::integrations::adapter::{
    AdapterContext, AdapterError, AdapterOutput, CanonicalRecord, ConnectionStage, ConnectionTest,
    IntegrationAdapter, PushResult, StageResult,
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
}

#[derive(Clone, Default)]
pub struct TteAdapter {
    token_cache: Arc<RwLock<HashMap<Uuid, CachedToken>>>,
}

impl fmt::Debug for TteAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TteAdapter").finish_non_exhaustive()
    }
}

impl TteAdapter {
    pub const KEY: &'static str = "tte";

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
                AdapterError::InvalidConfig("base_url integrasi TTE belum diisi".to_owned())
            })?;

        if !raw.starts_with("https://") && !raw.starts_with("http://") {
            return Err(AdapterError::InvalidConfig(
                "base_url TTE harus diawali http:// atau https://".to_owned(),
            ));
        }
        Ok(raw.trim_end_matches('/').to_owned())
    }

    fn build_url(base_url: &str, raw_path: &str, default_path: &str) -> Result<String, AdapterError> {
        let trimmed = raw_path.trim();
        if trimmed.contains("://") {
            return Err(AdapterError::InvalidConfig(
                "endpoint.path tidak boleh mengandung URL absolut".to_owned(),
            ));
        }
        let path = if trimmed.is_empty() {
            default_path.to_owned()
        } else if trimmed.starts_with('/') {
            trimmed.to_owned()
        } else {
            format!("/{trimmed}")
        };
        Ok(format!("{base_url}{path}"))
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
                let key_name = ctx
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
                            name: key_name,
                            value: api_key,
                        },
                        "API key query siap".to_owned(),
                    ))
                } else {
                    Ok((
                        AuthMaterial::Header {
                            name: key_name,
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
                        AdapterError::InvalidConfig("username Basic auth TTE belum diisi".to_owned())
                    })?;
                let password = ctx.secrets.require("password")?;
                let encoded = STANDARD.encode(format!("{username}:{password}"));
                Ok((
                    AuthMaterial::Basic(format!("Basic {encoded}")),
                    "Kredensial Basic TTE siap".to_owned(),
                ))
            }
            "oauth2_cc" => {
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

                let token_path = ctx
                    .integration
                    .config
                    .get("token_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("/oauth/token");
                let token_url = Self::build_url(base_url, token_path, "/oauth/token")?;

                let client_id = ctx
                    .integration
                    .config
                    .get("client_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| ctx.secrets.get("client_id"))
                    .ok_or_else(|| {
                        AdapterError::InvalidConfig("client_id TTE belum diisi".to_owned())
                    })?;
                let client_secret = ctx.secrets.require("client_secret")?;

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
                    }))
                    .await
                    .map_err(|err| {
                        AdapterError::AuthFailed(format!("gagal meminta token TTE: {err}"))
                    })?;

                let status = resp.status().as_u16();
                if !resp.successful() {
                    return Err(AdapterError::AuthFailed(format!(
                        "endpoint token TTE mengembalikan status {status}"
                    )));
                }

                let token_json: Value = resp.json().map_err(|err| {
                    AdapterError::AuthFailed(format!("respons token TTE bukan JSON valid: {err}"))
                })?;
                let access_token = token_json
                    .get("access_token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AdapterError::AuthFailed(
                            "respons token TTE tidak memuat access_token".to_owned(),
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
                "auth_type `{other}` tidak didukung adapter tte"
            ))),
        }
    }

    fn apply_auth(req: PendingRequest, auth: &AuthMaterial) -> PendingRequest {
        match auth {
            AuthMaterial::None => req,
            AuthMaterial::Header { name, value } => req.header(name, value),
            AuthMaterial::Query { name, value } => req.query([(name.as_str(), value.as_str())]),
            AuthMaterial::Bearer(token) => req.token(token),
            AuthMaterial::Basic(header_val) => req.header("authorization", header_val),
        }
    }

    fn evict_cached_token(&self, integration_id: Uuid) {
        let mut cache = self
            .token_cache
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        cache.remove(&integration_id);
    }

    async fn push_once(
        &self,
        ctx: &AdapterContext,
        records: &[CanonicalRecord],
    ) -> Result<PushResult, AdapterError> {
        if records.is_empty() {
            return Err(AdapterError::InvalidConfig(
                "minimal satu dokumen diperlukan untuk operasi TTE".to_owned(),
            ));
        }

        let base_url = Self::resolve_base_url(ctx)?;
        let (auth, _) = self.resolve_auth(ctx, &base_url, false).await?;
        let url = Self::build_url(&base_url, &ctx.endpoint.path, "/api/v1/sign")?;

        let raw_method = ctx.endpoint.method.trim();
        let method = if raw_method.is_empty() {
            Method::POST
        } else {
            Method::from_bytes(raw_method.to_ascii_uppercase().as_bytes()).map_err(|_| {
                AdapterError::InvalidConfig(format!("metode HTTP tidak valid: {raw_method}"))
            })?
        };

        let passphrase = ctx.secrets.get("passphrase").map(str::to_owned);
        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));

        let mut accepted = 0_usize;
        let mut failed = 0_usize;
        let mut errors = Vec::new();

        for record in records {
            let mut body = record.payload.clone();
            if let (Some(pp), Value::Object(obj)) = (&passphrase, &mut body) {
                obj.entry("passphrase".to_owned())
                    .or_insert_with(|| Value::String(pp.clone()));
            }

            let req = Self::apply_auth(
                ctx.http
                    .request(method.clone(), &url)
                    .accept_json()
                    .timeout(timeout_ms.milliseconds())
                    .json(body),
                &auth,
            );

            let resp = req.await.map_err(|err| AdapterError::Http {
                status: None,
                message: err.to_string(),
                retryable: true,
            })?;

            let status = resp.status().as_u16();
            if resp.successful() {
                accepted += 1;
            } else if status == 401 || status == 403 {
                return Err(AdapterError::AuthFailed(format!(
                    "layanan TTE menolak autentikasi ({status})"
                )));
            } else if status == 429 || status >= 500 {
                return Err(AdapterError::Http {
                    status: Some(status),
                    message: format!("layanan TTE mengembalikan status {status}"),
                    retryable: true,
                });
            } else if status >= 400 {
                return Err(AdapterError::Http {
                    status: Some(status),
                    message: format!("permintaan TTE ditolak ({status})"),
                    retryable: false,
                });
            } else {
                failed += 1;
                errors.push(format!("dokumen `{}` gagal dengan status {status}", record.external_id));
            }
        }

        Ok(PushResult {
            accepted,
            failed,
            errors,
        })
    }
}

#[async_trait]
impl IntegrationAdapter for TteAdapter {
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
        let sample_path = ctx
            .integration
            .config
            .get("health_path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(if ctx.endpoint.method.eq_ignore_ascii_case("GET") {
                ctx.endpoint.path.as_str()
            } else {
                "/api/v1/health"
            });

        let url = match Self::build_url(&base_url, sample_path, "/api/v1/health") {
            Ok(u) => u,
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

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let req = Self::apply_auth(
            ctx.http
                .get(&url)
                .accept_json()
                .timeout(timeout_ms.milliseconds()),
            &auth,
        );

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
                    detail: format!("gagal memeriksa layanan TTE: {err}"),
                });
            }
        }

        ConnectionTest::from_stages(stages)
    }

    async fn fetch(&self, _ctx: AdapterContext) -> Result<AdapterOutput, AdapterError> {
        Err(AdapterError::UnsupportedOperation(
            "adapter tte hanya mendukung operasi outbound penandatanganan".to_owned(),
        ))
    }

    async fn push(
        &self,
        ctx: AdapterContext,
        records: Vec<CanonicalRecord>,
    ) -> Result<PushResult, AdapterError> {
        match self.push_once(&ctx, &records).await {
            Err(AdapterError::AuthFailed(err)) => {
                let Some(promoted) = ctx.secrets.with_fallbacks_promoted() else {
                    return Err(AdapterError::AuthFailed(err));
                };
                self.evict_cached_token(ctx.integration.id);
                let mut retry_ctx = ctx;
                retry_ctx.secrets = promoted;
                self.push_once(&retry_ctx, &records).await
            }
            other => other,
        }
    }
}
