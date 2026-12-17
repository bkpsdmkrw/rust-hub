//! Handler HTTP API manajemen integrasi, uji koneksi 4 tahap, kredensial write-only,
//! edit integrasi platform (`If-Match`), endpoint/mapping/pratinjau, dan laporan usage (T09, T10, T16).

use std::net::IpAddr;

use laravel::container::Inject;
use laravel::http::client::Client;
use laravel::http::{Json, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::actions::connection_test::{self, ConnectionTestError};
use crate::actions::integrations_manage::{
    CreateIntegrationInput, FieldMappingInput, IntegrationManageError, ManageActor,
    StoreCredentialInput, UpdateIntegrationInput, UpsertEndpointInput, delete_integration,
    get_application_usage_report, get_integration_detail, list_integrations_for_actor,
    preview_mappings, replace_field_mappings, upsert_endpoint, upsert_integration_credential,
    upsert_value_lookup,
};
use crate::crypto::CredentialBox;
use crate::integrations::registry::AdapterRegistry;
use crate::http::handlers::api::{parse_query_pairs, require_authenticated_app};
use crate::http::problem::problem;

#[derive(Deserialize)]
struct UpdateIntegrationBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    base_url: Option<Option<String>>,
    #[serde(default)]
    auth_type: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    timeout_ms: Option<i32>,
    #[serde(default)]
    retry_policy: Option<Value>,
    #[serde(default)]
    config: Option<Value>,
}

#[derive(Deserialize)]
struct StoreCredentialBody {
    slot: String,
    value: String,
    #[serde(default)]
    rotate: bool,
    #[serde(default)]
    expires_at: Option<String>,
}

#[derive(Deserialize)]
struct ReplaceMappingsBody {
    mappings: Vec<FieldMappingInput>,
}

#[derive(Deserialize)]
struct UpsertLookupBody {
    name: String,
    mapping: Value,
}

#[derive(Deserialize)]
struct PreviewMappingBody {
    endpoint: String,
    #[serde(default)]
    samples: Option<Vec<Value>>,
    #[serde(default)]
    params: Option<Value>,
}

fn client_ip(request: &Request) -> Option<IpAddr> {
    request
        .header("x-forwarded-for")
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<IpAddr>().ok())
}

fn map_manage_error(err: IntegrationManageError, correlation_id: Option<&str>) -> Response {
    match err {
        IntegrationManageError::Validation(msg) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
            "Unprocessable Entity",
            msg,
            correlation_id,
        ),
        IntegrationManageError::NotFound => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi tidak ditemukan.",
            correlation_id,
        ),
        IntegrationManageError::Forbidden(msg) => problem(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Forbidden",
            msg,
            correlation_id,
        ),
        IntegrationManageError::PreconditionRequired(msg) => problem(
            StatusCode::PRECONDITION_REQUIRED,
            "precondition-required",
            "Precondition Required",
            msg,
            correlation_id,
        ),
        IntegrationManageError::Conflict(msg) => problem(
            StatusCode::CONFLICT,
            "conflict",
            "Conflict",
            msg,
            correlation_id,
        ),
        IntegrationManageError::ActivationBlocked(msg) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "activation-blocked",
            "Unprocessable Entity",
            msg,
            correlation_id,
        ),
        IntegrationManageError::Adapter(err) => problem(
            StatusCode::BAD_GATEWAY,
            "adapter-error",
            "Bad Gateway",
            err.to_string(),
            correlation_id,
        ),
        IntegrationManageError::Credentials(_) | IntegrationManageError::Internal(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan internal saat memproses integrasi.",
            correlation_id,
        ),
    }
}

/// `GET /api/v1/integrations` — daftar integrasi milik aplikasi pemanggil + platform.
pub async fn index(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    match list_integrations_for_actor(Some(auth.application_id)).await {
        Ok(items) => {
            let data: Vec<Value> = items
                .into_iter()
                .map(|i| {
                    let ownership = if i.application_id.is_none() {
                        "platform"
                    } else {
                        "application"
                    };
                    let etag = i.updated_at.to_string();
                    json!({
                        "integration": i,
                        "ownership": ownership,
                        "etag": etag,
                    })
                })
                .collect();
            Response::new((StatusCode::OK, Json(json!({ "data": data }))))
        }
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `POST /api/v1/integrations` — buat integrasi baru milik aplikasi pemanggil (status awal `draft`).
pub async fn store(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(mut payload) = serde_json::from_slice::<CreateIntegrationInput>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON pembuatan integrasi tidak valid.",
            correlation_id.as_deref(),
        );
    };
    payload.application_id = Some(auth.application_id);

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match crate::actions::integrations_manage::create_integration(actor, payload).await {
        Ok(created) => {
            let etag = created.updated_at.to_string();
            Response::new((
                StatusCode::CREATED,
                Json(json!({ "data": created, "etag": etag })),
            ))
            .with_header("ETag", format!("\"{etag}\""))
        }
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `GET /api/v1/integrations/{code}` — detail integrasi + ringkasan kesehatan 24 jam (milik app lain -> 404).
pub async fn show(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    match get_integration_detail(Some(auth.application_id), &code).await {
        Ok(Some(detail)) => {
            let etag = detail.etag.clone();
            Response::new((StatusCode::OK, Json(json!({ "data": detail }))))
                .with_header("ETag", format!("\"{etag}\""))
        }
        Ok(None) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `POST /api/v1/integrations/{code}/test` — uji koneksi 4 tahap (`DNS -> TLS -> Auth -> Sample`).
pub async fn test_connection(
    Params(code): Params<String>,
    registry: Inject<AdapterRegistry>,
    request: Request,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Konfigurasi kunci enkripsi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    match connection_test::test_integration_connection_for_application(
        auth.application_id,
        &code,
        &registry,
        &crypto_box,
        correlation_id.clone(),
    )
    .await
    {
        Ok(result) => Response::new((StatusCode::OK, Json(json!({ "data": result })))),
        Err(ConnectionTestError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => problem(
            StatusCode::BAD_GATEWAY,
            "connection-test-failed",
            "Bad Gateway",
            err.to_string(),
            correlation_id.as_deref(),
        ),
    }
}

/// `PUT`/`PATCH /api/v1/integrations/{code}` — ubah integrasi sendiri atau platform (wajib `If-Match`, konflik -> 409).
pub async fn update(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let if_match = request.header("if-match").map(str::to_owned);
    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<UpdateIntegrationBody>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON pembaruan integrasi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match crate::actions::integrations_manage::update_integration(
        actor,
        &code,
        if_match.as_deref(),
        true,
        UpdateIntegrationInput {
            name: payload.name,
            category: payload.category,
            base_url: payload.base_url,
            auth_type: payload.auth_type,
            status: payload.status,
            timeout_ms: payload.timeout_ms,
            retry_policy: payload.retry_policy,
            config: payload.config,
        },
    )
    .await
    {
        Ok(updated) => {
            let etag = updated.updated_at.to_string();
            Response::new((
                StatusCode::OK,
                Json(json!({ "data": updated, "etag": etag })),
            ))
            .with_header("ETag", format!("\"{etag}\""))
        }
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `DELETE /api/v1/integrations/{code}` — hapus integrasi milik aplikasi sendiri; platform -> 403.
pub async fn destroy(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match delete_integration(actor, &code).await {
        Ok(()) => Response::new((StatusCode::NO_CONTENT, "")),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `PUT /api/v1/integrations/{code}/credentials` — simpan/rotasi kredensial write-only tanpa mengembalikan plaintext.
pub async fn put_credentials(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<StoreCredentialBody>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON kredensial tidak valid (`slot` dan `value` wajib diisi).",
            correlation_id.as_deref(),
        );
    };

    let expires_at = match payload
        .expires_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match raw.parse::<Timestamp>() {
            Ok(ts) => Some(ts),
            Err(_) => {
                return problem(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation-error",
                    "Unprocessable Entity",
                    "Format `expires_at` harus berupa timestamp ISO-8601/RFC 3339.",
                    correlation_id.as_deref(),
                );
            }
        },
        None => None,
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Konfigurasi kunci enkripsi aplikasi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match upsert_integration_credential(
        actor,
        &code,
        StoreCredentialInput {
            slot: payload.slot,
            value: payload.value,
            rotate: payload.rotate,
            expires_at,
        },
        &crypto_box,
    )
    .await
    {
        Ok(cred) => Response::new((StatusCode::OK, Json(json!({ "data": cred })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `PUT /api/v1/integrations/{code}/endpoints` — tambah/ubah endpoint integrasi.
pub async fn put_endpoint(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<UpsertEndpointInput>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON endpoint tidak valid.",
            correlation_id.as_deref(),
        );
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match upsert_endpoint(actor, &code, payload).await {
        Ok(ep) => Response::new((StatusCode::OK, Json(json!({ "data": ep })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `PUT /api/v1/integrations/{code}/endpoints/{endpoint_code}/mappings` — ganti daftar mapping field endpoint.
pub async fn put_mappings(
    Params((code, endpoint_code)): Params<(String, String)>,
    request: Request,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<ReplaceMappingsBody>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON `mappings` tidak valid.",
            correlation_id.as_deref(),
        );
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match replace_field_mappings(actor, &code, &endpoint_code, payload.mappings).await {
        Ok(saved) => Response::new((StatusCode::OK, Json(json!({ "data": saved })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `PUT /api/v1/integrations/{code}/lookups` — simpan/perbarui tabel `value_lookups`.
pub async fn put_lookup(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<UpsertLookupBody>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON `value_lookups` tidak valid.",
            correlation_id.as_deref(),
        );
    };

    let actor = ManageActor::Application {
        application_id: auth.application_id,
        correlation_id: correlation_id.clone(),
        ip: client_ip(&request),
    };

    match upsert_value_lookup(actor, &code, &payload.name, payload.mapping).await {
        Ok(saved) => Response::new((StatusCode::OK, Json(json!({ "data": saved })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `POST /api/v1/integrations/{code}/preview` — pratinjau pemetaan maks 5 baris dengan masking field sensitif.
pub async fn preview(
    Params(code): Params<String>,
    registry: Inject<AdapterRegistry>,
    request: Request,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<PreviewMappingBody>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON pratinjau tidak valid (`endpoint` wajib diisi).",
            correlation_id.as_deref(),
        );
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Konfigurasi kunci enkripsi aplikasi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    match preview_mappings(
        Some(auth.application_id),
        &code,
        &payload.endpoint,
        payload.samples,
        payload.params,
        &registry,
        &crypto_box,
        Client::new(),
    )
    .await
    {
        Ok(result) => Response::new((StatusCode::OK, Json(json!({ "data": result })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}

/// `GET /api/v1/reports/usage` — laporan pemakaian API, sinkronisasi, & webhook per periode untuk aplikasi pemanggil.
pub async fn usage_report(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let params = parse_query_pairs(request.uri().query());
    let now: Timestamp = laravel::now().into();
    let default_from =
        Timestamp::from_second(now.as_second().saturating_sub(30 * 86_400)).unwrap_or(now);

    let parse_period_ts = |raw: Option<&str>, fallback: Timestamp, field: &str| -> Result<Timestamp, Response> {
        let Some(s) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
            return Ok(fallback);
        };
        if let Ok(ts) = s.parse::<Timestamp>() {
            return Ok(ts);
        }
        // Terima juga format YYYY-MM-DD
        if s.len() == 10
            && let Ok(ts) = format!("{s}T00:00:00Z").parse::<Timestamp>()
        {
            return Ok(ts);
        }
        Err(problem(
            StatusCode::BAD_REQUEST,
            "invalid-query",
            "Bad Request",
            format!("Parameter `{field}` harus berupa timestamp ISO-8601 atau tanggal YYYY-MM-DD."),
            correlation_id.as_deref(),
        ))
    };

    let from = match parse_period_ts(params.get("from").map(String::as_str), default_from, "from") {
        Ok(ts) => ts,
        Err(resp) => return resp,
    };
    let to = match parse_period_ts(params.get("to").map(String::as_str), now, "to") {
        Ok(ts) => ts,
        Err(resp) => return resp,
    };

    match get_application_usage_report(auth.application_id, from, to).await {
        Ok(report) => Response::new((StatusCode::OK, Json(json!({ "data": report })))),
        Err(err) => map_manage_error(err, correlation_id.as_deref()),
    }
}
