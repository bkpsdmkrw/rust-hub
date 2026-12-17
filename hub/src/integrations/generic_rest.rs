//! Adapter `generic_rest`: 5 metode autentikasi & 3 gaya paginasi berbasis konfigurasi DB (Bagian F.2).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use laravel::http::Method;
use laravel::http::client::PendingRequest;
use laravel::time::{Timestamp, ToSpan as _};
use serde_json::Value;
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

#[derive(Clone, Default)]
pub struct GenericRestAdapter {
    token_cache: Arc<RwLock<HashMap<Uuid, CachedToken>>>,
}

impl fmt::Debug for GenericRestAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GenericRestAdapter").finish_non_exhaustive()
    }
}

impl GenericRestAdapter {
    pub const KEY: &'static str = "generic_rest";

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone)]
enum PaginationSpec {
    None,
    Page {
        page_param: String,
        per_page_param: String,
        default_per_page: u32,
        max_per_page: Option<u32>,
        items_path: String,
        last_page_path: String,
        total_path: String,
        id_field: String,
    },
    Offset {
        offset_param: String,
        limit_param: String,
        default_limit: u32,
        items_path: String,
        total_path: String,
        id_field: String,
    },
    Cursor {
        cursor_param: String,
        limit_param: String,
        default_limit: u32,
        items_path: String,
        next_cursor_path: String,
        total_path: String,
        id_field: String,
    },
}

enum AuthMaterial {
    None,
    Header { name: String, value: String },
    Query { name: String, value: String },
    Bearer(String),
    Basic { username: String, password: String },
}

fn config_str<'a>(config: &'a Value, key: &str) -> Option<&'a str> {
    config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn config_u32(config: &Value, key: &str) -> Option<u32> {
    config
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
}

fn resolve_base_url(ctx: &AdapterContext) -> Result<String, AdapterError> {
    let raw = ctx
        .integration
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| config_str(&ctx.integration.config, "base_url"))
        .ok_or_else(|| AdapterError::InvalidConfig("base_url integrasi belum diisi".to_owned()))?;

    if !raw.starts_with("https://") && !raw.starts_with("http://") {
        return Err(AdapterError::InvalidConfig(
            "base_url harus diawali http:// atau https://".to_owned(),
        ));
    }

    Ok(raw.trim_end_matches('/').to_owned())
}

fn parse_method(raw: &str, default_method: Method) -> Result<Method, AdapterError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(default_method);
    }
    Method::from_bytes(trimmed.to_ascii_uppercase().as_bytes())
        .map_err(|_| AdapterError::InvalidConfig(format!("metode HTTP tidak valid: {trimmed}")))
}

fn scalar_to_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn build_url_and_query(
    base_url: &str,
    raw_path: &str,
    params: &Value,
    include_unused_params_in_query: bool,
) -> Result<(String, Vec<(String, String)>), AdapterError> {
    let trimmed_path = raw_path.trim();
    if trimmed_path.contains("://") {
        return Err(AdapterError::InvalidConfig(
            "endpoint.path tidak boleh mengandung skema URL absolut".to_owned(),
        ));
    }

    let mut path = if trimmed_path.is_empty() {
        "/".to_owned()
    } else if trimmed_path.starts_with('/') {
        trimmed_path.to_owned()
    } else {
        format!("/{trimmed_path}")
    };

    let mut used_keys = HashSet::new();
    if let Some(obj) = params.as_object() {
        for (key, val) in obj {
            let placeholder = format!("{{{key}}}");
            if path.contains(&placeholder) {
                let replacement = scalar_to_string(val).ok_or_else(|| {
                    AdapterError::InvalidConfig(format!(
                        "parameter path `{key}` harus berupa nilai skalar"
                    ))
                })?;
                path = path.replace(&placeholder, &replacement);
                used_keys.insert(key.as_str());
            }
        }
    }

    if path.contains('{') && path.contains('}') {
        return Err(AdapterError::InvalidConfig(format!(
            "parameter path pada `{path}` belum terpenuhi"
        )));
    }

    let mut query = Vec::new();
    if include_unused_params_in_query && let Some(obj) = params.as_object() {
        let mut keys: Vec<&String> = obj.keys().collect();
        keys.sort();
        for key in keys {
            if used_keys.contains(key.as_str()) {
                continue;
            }
            if let Some(val_str) = scalar_to_string(&obj[key]) {
                query.push((key.clone(), val_str));
            }
        }
    }

    Ok((format!("{base_url}{path}"), query))
}

fn parse_pagination_spec(raw: Option<&Value>) -> Result<PaginationSpec, AdapterError> {
    let Some(val) = raw.filter(|v| !v.is_null()) else {
        return Ok(PaginationSpec::None);
    };
    let style = config_str(val, "style").unwrap_or("page");

    match style {
        "none" => Ok(PaginationSpec::None),
        "page" => Ok(PaginationSpec::Page {
            page_param: config_str(val, "page_param")
                .unwrap_or("page")
                .to_owned(),
            per_page_param: config_str(val, "per_page_param")
                .unwrap_or("per_page")
                .to_owned(),
            default_per_page: config_u32(val, "default_per_page")
                .or_else(|| config_u32(val, "size"))
                .unwrap_or(100)
                .max(1),
            max_per_page: config_u32(val, "max_per_page"),
            items_path: config_str(val, "items_path")
                .or_else(|| config_str(val, "data_path"))
                .unwrap_or("data")
                .to_owned(),
            last_page_path: config_str(val, "last_page_path")
                .unwrap_or("last_page")
                .to_owned(),
            total_path: config_str(val, "total_path")
                .unwrap_or("total")
                .to_owned(),
            id_field: config_str(val, "id_field").unwrap_or("id").to_owned(),
        }),
        "offset" => Ok(PaginationSpec::Offset {
            offset_param: config_str(val, "offset_param")
                .unwrap_or("offset")
                .to_owned(),
            limit_param: config_str(val, "limit_param")
                .unwrap_or("limit")
                .to_owned(),
            default_limit: config_u32(val, "default_limit").unwrap_or(100).max(1),
            items_path: config_str(val, "items_path")
                .unwrap_or("data")
                .to_owned(),
            total_path: config_str(val, "total_path")
                .unwrap_or("total")
                .to_owned(),
            id_field: config_str(val, "id_field").unwrap_or("id").to_owned(),
        }),
        "cursor" => Ok(PaginationSpec::Cursor {
            cursor_param: config_str(val, "cursor_param")
                .unwrap_or("cursor")
                .to_owned(),
            limit_param: config_str(val, "limit_param")
                .unwrap_or("limit")
                .to_owned(),
            default_limit: config_u32(val, "default_limit").unwrap_or(100).max(1),
            items_path: config_str(val, "items_path")
                .unwrap_or("data")
                .to_owned(),
            next_cursor_path: config_str(val, "next_cursor_path")
                .unwrap_or("next_cursor")
                .to_owned(),
            total_path: config_str(val, "total_path")
                .unwrap_or("total")
                .to_owned(),
            id_field: config_str(val, "id_field").unwrap_or("id").to_owned(),
        }),
        other => Err(AdapterError::InvalidConfig(format!(
            "gaya paginasi `{other}` tidak didukung"
        ))),
    }
}

fn extract_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Some(root);
    }

    let mut current = root;
    for segment in trimmed.split('.') {
        current = current.get(segment)?;
    }
    Some(current)
}

fn extract_records(
    body: &Value,
    items_path: &str,
    id_field: &str,
) -> Result<Vec<RawRecord>, AdapterError> {
    let items_val = if body.is_array() {
        body
    } else {
        extract_path(body, items_path).ok_or_else(|| {
            AdapterError::Decode(format!("path item `{items_path}` tidak ditemukan di respons"))
        })?
    };

    let arr = items_val
        .as_array()
        .ok_or_else(|| AdapterError::Decode(format!("field `{items_path}` harus berupa array")))?;

    Ok(arr
        .iter()
        .map(|item| {
            let external_id = extract_path(item, id_field).and_then(scalar_to_string);
            RawRecord {
                external_id,
                data: item.clone(),
            }
        })
        .collect())
}

fn apply_pagination_query(
    spec: &PaginationSpec,
    cursor: Option<&Cursor>,
    query: &mut Vec<(String, String)>,
) -> Result<(), AdapterError> {
    match spec {
        PaginationSpec::None => Ok(()),
        PaginationSpec::Page {
            page_param,
            per_page_param,
            default_per_page,
            max_per_page,
            ..
        } => {
            let (page, mut per_page) = match cursor {
                Some(Cursor::Page { page, per_page }) => (*page, *per_page),
                None => (1, *default_per_page),
                Some(_) => {
                    return Err(AdapterError::InvalidConfig(
                        "cursor tidak sesuai dengan gaya paginasi `page`".to_owned(),
                    ));
                }
            };
            if let Some(max) = max_per_page {
                per_page = per_page.min(*max);
            }
            query.push((page_param.clone(), page.to_string()));
            query.push((per_page_param.clone(), per_page.to_string()));
            Ok(())
        }
        PaginationSpec::Offset {
            offset_param,
            limit_param,
            default_limit,
            ..
        } => {
            let (offset, limit) = match cursor {
                Some(Cursor::Offset { offset, limit }) => (*offset, *limit),
                None => (0, *default_limit),
                Some(_) => {
                    return Err(AdapterError::InvalidConfig(
                        "cursor tidak sesuai dengan gaya paginasi `offset`".to_owned(),
                    ));
                }
            };
            query.push((offset_param.clone(), offset.to_string()));
            query.push((limit_param.clone(), limit.to_string()));
            Ok(())
        }
        PaginationSpec::Cursor {
            cursor_param,
            limit_param,
            default_limit,
            ..
        } => {
            match cursor {
                Some(Cursor::Token { cursor: tok, limit }) => {
                    let lim = limit.unwrap_or(*default_limit);
                    query.push((cursor_param.clone(), tok.clone()));
                    query.push((limit_param.clone(), lim.to_string()));
                }
                None => {
                    query.push((limit_param.clone(), default_limit.to_string()));
                }
                Some(_) => {
                    return Err(AdapterError::InvalidConfig(
                        "cursor tidak sesuai dengan gaya paginasi `cursor`".to_owned(),
                    ));
                }
            }
            Ok(())
        }
    }
}

fn build_paginated_output(
    spec: &PaginationSpec,
    cursor: Option<&Cursor>,
    body: &Value,
) -> Result<AdapterOutput, AdapterError> {
    match spec {
        PaginationSpec::None => {
            let records = if body.is_array() {
                extract_records(body, "", "id")?
            } else if body.get("data").is_some_and(Value::is_array) {
                extract_records(body, "data", "id")?
            } else {
                vec![RawRecord {
                    external_id: body.get("id").and_then(scalar_to_string),
                    data: body.clone(),
                }]
            };
            let total_reported = Some(records.len() as u64);
            Ok(AdapterOutput {
                records,
                next_cursor: None,
                exhausted: true,
                total_reported,
            })
        }
        PaginationSpec::Page {
            default_per_page,
            max_per_page,
            items_path,
            last_page_path,
            total_path,
            id_field,
            ..
        } => {
            let (page, mut per_page) = match cursor {
                Some(Cursor::Page { page, per_page }) => (*page, *per_page),
                None => (1, *default_per_page),
                Some(_) => unreachable!(),
            };
            if let Some(max) = max_per_page {
                per_page = per_page.min(*max);
            }
            let records = extract_records(body, items_path, id_field)?;
            let total_reported = extract_path(body, total_path).and_then(Value::as_u64);
            let last_page = extract_path(body, last_page_path)
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());

            let exhausted = match last_page {
                Some(last) => page >= last || records.is_empty(),
                None => records.len() < per_page as usize || records.is_empty(),
            };
            let next_cursor = if exhausted {
                None
            } else {
                Some(Cursor::Page {
                    page: page + 1,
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
        PaginationSpec::Offset {
            default_limit,
            items_path,
            total_path,
            id_field,
            ..
        } => {
            let (offset, limit) = match cursor {
                Some(Cursor::Offset { offset, limit }) => (*offset, *limit),
                None => (0, *default_limit),
                Some(_) => unreachable!(),
            };
            let records = extract_records(body, items_path, id_field)?;
            let total_reported = extract_path(body, total_path).and_then(Value::as_u64);
            let next_offset = offset + records.len() as u64;

            let exhausted = match total_reported {
                Some(total) => next_offset >= total || records.is_empty(),
                None => records.len() < limit as usize || records.is_empty(),
            };
            let next_cursor = if exhausted {
                None
            } else {
                Some(Cursor::Offset {
                    offset: next_offset,
                    limit,
                })
            };

            Ok(AdapterOutput {
                records,
                next_cursor,
                exhausted,
                total_reported,
            })
        }
        PaginationSpec::Cursor {
            default_limit,
            items_path,
            next_cursor_path,
            total_path,
            id_field,
            ..
        } => {
            let limit = match cursor {
                Some(Cursor::Token { limit: Some(l), .. }) => *l,
                _ => *default_limit,
            };
            let records = extract_records(body, items_path, id_field)?;
            let total_reported = extract_path(body, total_path).and_then(Value::as_u64);
            let next_tok = extract_path(body, next_cursor_path)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

            let exhausted = next_tok.is_none() || records.is_empty();
            let next_cursor = if exhausted {
                None
            } else {
                next_tok.map(|cursor| Cursor::Token {
                    cursor,
                    limit: Some(limit),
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
}

fn classify_http_status(status: u16, detail: &str) -> AdapterError {
    if status == 401 || status == 403 {
        AdapterError::AuthFailed(format!("server eksternal menolak autentikasi ({status})"))
    } else if status == 429 || status >= 500 {
        AdapterError::Http {
            status: Some(status),
            message: detail.to_owned(),
            retryable: true,
        }
    } else {
        AdapterError::Http {
            status: Some(status),
            message: detail.to_owned(),
            retryable: false,
        }
    }
}

impl GenericRestAdapter {
    async fn resolve_auth(
        &self,
        ctx: &AdapterContext,
        base_url: &str,
        force_refresh: bool,
    ) -> Result<AuthMaterial, AdapterError> {
        let auth_type = ctx.integration.auth_type.as_str();
        let config = &ctx.integration.config;

        match auth_type {
            "none" => Ok(AuthMaterial::None),
            "api_key" => {
                let secret = ctx.secrets.require("api_key")?.to_owned();
                let position = config_str(config, "api_key_in").unwrap_or("header");
                match position {
                    "header" => {
                        let name = config_str(config, "api_key_name")
                            .unwrap_or("X-API-Key")
                            .to_owned();
                        Ok(AuthMaterial::Header {
                            name,
                            value: secret,
                        })
                    }
                    "query" => {
                        let name = config_str(config, "api_key_name")
                            .unwrap_or("api_key")
                            .to_owned();
                        Ok(AuthMaterial::Query {
                            name,
                            value: secret,
                        })
                    }
                    other => Err(AdapterError::InvalidConfig(format!(
                        "posisi api_key_in `{other}` harus `header` atau `query`"
                    ))),
                }
            }
            "bearer" => {
                let secret = ctx
                    .secrets
                    .get("token")
                    .or_else(|| ctx.secrets.get("bearer_token"))
                    .ok_or_else(|| AdapterError::MissingSecret("token".to_owned()))?
                    .to_owned();
                Ok(AuthMaterial::Bearer(secret))
            }
            "basic" => {
                let username = config_str(config, "username")
                    .or_else(|| ctx.secrets.get("username"))
                    .ok_or_else(|| {
                        AdapterError::InvalidConfig("username basic auth belum diisi".to_owned())
                    })?
                    .to_owned();
                let password = ctx.secrets.require("password")?.to_owned();
                Ok(AuthMaterial::Basic { username, password })
            }
            "oauth2_cc" => {
                let now_epoch = Timestamp::from(laravel::now()).as_second();
                if !force_refresh {
                    let cache = self
                        .token_cache
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(entry) = cache.get(&ctx.integration.id)
                        && now_epoch < entry.expires_at_epoch
                    {
                        return Ok(AuthMaterial::Bearer(entry.access_token.clone()));
                    }
                }

                let token_url = if let Some(explicit) = config_str(config, "token_url") {
                    if explicit.starts_with("https://") || explicit.starts_with("http://") {
                        explicit.to_owned()
                    } else {
                        let path = if explicit.starts_with('/') {
                            explicit.to_owned()
                        } else {
                            format!("/{explicit}")
                        };
                        format!("{base_url}{path}")
                    }
                } else {
                    let path = config_str(config, "token_path").unwrap_or("/oauth/token");
                    let normalized = if path.starts_with('/') {
                        path.to_owned()
                    } else {
                        format!("/{path}")
                    };
                    format!("{base_url}{normalized}")
                };

                let client_id = config_str(config, "client_id")
                    .or_else(|| ctx.secrets.get("client_id"))
                    .ok_or_else(|| {
                        AdapterError::InvalidConfig("client_id oauth2_cc belum diisi".to_owned())
                    })?;
                let client_secret = ctx.secrets.require("client_secret")?;
                let scope = config_str(config, "scope").unwrap_or("");
                let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));

                let mut body_map = serde_json::Map::new();
                body_map.insert(
                    "grant_type".to_owned(),
                    Value::String("client_credentials".to_owned()),
                );
                body_map.insert("client_id".to_owned(), Value::String(client_id.to_owned()));
                body_map.insert(
                    "client_secret".to_owned(),
                    Value::String(client_secret.to_owned()),
                );
                if !scope.is_empty() {
                    body_map.insert("scope".to_owned(), Value::String(scope.to_owned()));
                }

                let req = ctx
                    .http
                    .post(&token_url)
                    .accept_json()
                    .timeout(timeout_ms.milliseconds());
                let req = if config_str(config, "token_encoding") == Some("form") {
                    req.form(&body_map)
                } else {
                    req.json(Value::Object(body_map))
                };

                let resp = req.await.map_err(|err| {
                    AdapterError::AuthFailed(format!("permintaan token gagal: {err}"))
                })?;
                let status = resp.status().as_u16();
                if !resp.successful() {
                    return Err(AdapterError::AuthFailed(format!(
                        "token endpoint mengembalikan status {status}"
                    )));
                }

                let token_json: Value = resp.json().map_err(|err| {
                    AdapterError::AuthFailed(format!("respons token bukan JSON valid: {err}"))
                })?;
                let access_token = token_json
                    .get("access_token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AdapterError::AuthFailed("respons tidak memuat access_token".to_owned())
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
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    cache.insert(
                        ctx.integration.id,
                        CachedToken {
                            access_token: access_token.clone(),
                            expires_at_epoch: now_epoch + ttl,
                        },
                    );
                }

                Ok(AuthMaterial::Bearer(access_token))
            }
            other => Err(AdapterError::InvalidConfig(format!(
                "auth_type `{other}` tidak didukung"
            ))),
        }
    }

    fn evict_cached_token(&self, integration_id: Uuid) {
        let mut cache = self
            .token_cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.remove(&integration_id);
    }

    fn apply_auth_to_request(
        auth: &AuthMaterial,
        req: PendingRequest,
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
            AuthMaterial::Basic { username, password } => req.basic_auth(username, password),
        }
    }
}

#[async_trait]
impl IntegrationAdapter for GenericRestAdapter {
    fn key(&self) -> &'static str {
        Self::KEY
    }

    async fn test(&self, ctx: &AdapterContext) -> ConnectionTest {
        let mut stages = Vec::new();
        let base_url = match resolve_base_url(ctx) {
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
            Ok(auth) => {
                stages.push(StageResult {
                    stage: ConnectionStage::Auth,
                    ok: true,
                    duration_ms: auth_start.elapsed().as_millis() as u64,
                    detail: format!("autentikasi `{}` siap", ctx.integration.auth_type),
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
        let method = match parse_method(&ctx.endpoint.method, Method::GET) {
            Ok(m) => m,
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

        let (url, mut query) = match build_url_and_query(
            &base_url,
            &ctx.endpoint.path,
            &ctx.params,
            matches!(method, Method::GET | Method::HEAD | Method::DELETE),
        ) {
            Ok(parts) => parts,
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

        if let Ok(spec) = parse_pagination_spec(ctx.endpoint.pagination.as_ref()) {
            let sample_cursor = match &spec {
                PaginationSpec::Page { .. } => Some(Cursor::Page {
                    page: 1,
                    per_page: 1,
                }),
                PaginationSpec::Offset { .. } => Some(Cursor::Offset {
                    offset: 0,
                    limit: 1,
                }),
                PaginationSpec::Cursor { .. } => Some(Cursor::Token {
                    cursor: String::new(),
                    limit: Some(1),
                }),
                PaginationSpec::None => None,
            };
            if let Some(Cursor::Token { .. }) = sample_cursor {
                if let PaginationSpec::Cursor { limit_param, .. } = &spec {
                    query.push((limit_param.clone(), "1".to_owned()));
                }
            } else {
                let _ = apply_pagination_query(&spec, sample_cursor.as_ref(), &mut query);
            }
        }

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let req = ctx
            .http
            .request(method, &url)
            .accept_json()
            .timeout(timeout_ms.milliseconds());
        let mut req = Self::apply_auth_to_request(&auth, req, &mut query);
        if !query.is_empty() {
            req = req.query(&query);
        }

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
                    detail: format!("gagal menghubungi endpoint contoh: {err}"),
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

impl GenericRestAdapter {
    async fn fetch_once(&self, ctx: &AdapterContext) -> Result<AdapterOutput, AdapterError> {
        let base_url = resolve_base_url(ctx)?;
        let method = parse_method(&ctx.endpoint.method, Method::GET)?;
        let spec = parse_pagination_spec(ctx.endpoint.pagination.as_ref())?;
        let auth = self.resolve_auth(ctx, &base_url, false).await?;

        let include_params_in_query = matches!(method, Method::GET | Method::HEAD | Method::DELETE);
        let (url, mut query) = build_url_and_query(
            &base_url,
            &ctx.endpoint.path,
            &ctx.params,
            include_params_in_query,
        )?;
        apply_pagination_query(&spec, ctx.pagination.as_ref(), &mut query)?;

        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));
        let req = ctx
            .http
            .request(method.clone(), &url)
            .accept_json()
            .timeout(timeout_ms.milliseconds());
        let mut req = Self::apply_auth_to_request(&auth, req, &mut query);
        if !query.is_empty() {
            req = req.query(&query);
        }
        if !include_params_in_query && !ctx.params.is_null() {
            req = req.json(&ctx.params);
        }

        let resp = req.await.map_err(|err| AdapterError::Http {
            status: None,
            message: err.to_string(),
            retryable: true,
        })?;

        let status = resp.status().as_u16();
        if !resp.successful() {
            return Err(classify_http_status(
                status,
                &format!("endpoint mengembalikan status {status}"),
            ));
        }

        let body: Value = resp
            .json()
            .map_err(|err| AdapterError::Decode(format!("respons bukan JSON valid: {err}")))?;

        build_paginated_output(&spec, ctx.pagination.as_ref(), &body)
    }

    async fn push_once(
        &self,
        ctx: &AdapterContext,
        records: &[CanonicalRecord],
    ) -> Result<PushResult, AdapterError> {
        let base_url = resolve_base_url(ctx)?;
        let method = if ctx.endpoint.method.trim().eq_ignore_ascii_case("GET") {
            Method::POST
        } else {
            parse_method(&ctx.endpoint.method, Method::POST)?
        };
        let auth = self.resolve_auth(ctx, &base_url, false).await?;
        let (url, base_query) =
            build_url_and_query(&base_url, &ctx.endpoint.path, &ctx.params, false)?;
        let timeout_ms = i64::from(ctx.integration.timeout_ms.max(1000));

        let mut accepted = 0_usize;
        let mut failed = 0_usize;
        let mut errors = Vec::new();

        for record in records {
            let mut query = base_query.clone();
            let req = ctx
                .http
                .request(method.clone(), &url)
                .accept_json()
                .timeout(timeout_ms.milliseconds())
                .json(record.payload.clone());
            let mut req = Self::apply_auth_to_request(&auth, req, &mut query);
            if !query.is_empty() {
                req = req.query(&query);
            }

            match req.await {
                Ok(resp) if resp.successful() => {
                    accepted += 1;
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if status == 401 || status == 403 {
                        return Err(classify_http_status(status, "autentikasi ditolak"));
                    }
                    failed += 1;
                    errors.push(format!("{}: HTTP {status}", record.external_id));
                }
                Err(err) => {
                    failed += 1;
                    errors.push(format!("{}: {err}", record.external_id));
                }
            }
        }

        Ok(PushResult {
            accepted,
            failed,
            errors,
        })
    }
}
