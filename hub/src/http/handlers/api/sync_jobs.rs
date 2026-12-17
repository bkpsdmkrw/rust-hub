//! Handler API pemicuan & pemantauan `sync_jobs` (`/api/v1/integrations/{code}/sync`, `/api/v1/sync-jobs`).

use laravel::http::{Json, Request, Response, StatusCode};
use laravel::routing::Params;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::actions::sync::{
    SyncActionError, get_sync_job_for_application, list_sync_jobs_for_application,
    trigger_sync_for_application,
};
use crate::http::handlers::api::{
    parse_positive_u32, parse_query_pairs, require_authenticated_app,
};
use crate::http::problem::problem;
use crate::models::sync_job::SyncJobListQuery;

#[derive(Deserialize)]
struct TriggerSyncRequest {
    endpoint: String,
    #[serde(default)]
    params: Option<Value>,
}

/// `POST /api/v1/integrations/{code}/sync` — antrekan sync inbound (idempoten lewat `Idempotency-Key`).
pub async fn trigger(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<TriggerSyncRequest>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON tidak valid atau field wajib `endpoint` belum diisi.",
            correlation_id.as_deref(),
        );
    };

    let endpoint_code = payload.endpoint.trim();
    if endpoint_code.is_empty() {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Field `endpoint` wajib diisi.",
            correlation_id.as_deref(),
        );
    }

    let idempotency_key = request
        .header("idempotency-key")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    match trigger_sync_for_application(
        auth.application_id,
        &code,
        endpoint_code,
        idempotency_key,
        payload.params.unwrap_or_else(|| json!({})),
        correlation_id.clone(),
    )
    .await
    {
        Ok((job, created)) => Response::new((
            StatusCode::ACCEPTED,
            Json(json!({
                "data": {
                    "job_id": job.id,
                    "integration": code,
                    "endpoint": job.endpoint_code,
                    "status": job.status,
                    "created": created,
                }
            })),
        )),
        Err(SyncActionError::IntegrationNotFound | SyncActionError::EndpointNotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi atau endpoint tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(SyncActionError::UnsupportedDirection(dir)) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            format!("Endpoint dengan arah `{dir}` tidak dapat disinkronkan secara inbound."),
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal menjadwalkan pekerjaan sinkronisasi.",
            correlation_id.as_deref(),
        ),
    }
}

/// `GET /api/v1/sync-jobs` — daftar pekerjaan sinkronisasi milik/terlihat oleh aplikasi.
pub async fn index(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let params = parse_query_pairs(request.uri().query());
    let page = match parse_positive_u32(params.get("page").map(String::as_str), 1, "page") {
        Ok(p) => p,
        Err(msg) => {
            return problem(
                StatusCode::BAD_REQUEST,
                "invalid-query",
                "Bad Request",
                msg,
                correlation_id.as_deref(),
            );
        }
    };
    let per_page =
        match parse_positive_u32(params.get("per_page").map(String::as_str), 20, "per_page") {
            Ok(p) => p.clamp(1, 100),
            Err(msg) => {
                return problem(
                    StatusCode::BAD_REQUEST,
                    "invalid-query",
                    "Bad Request",
                    msg,
                    correlation_id.as_deref(),
                );
            }
        };

    let status = params
        .get("status")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let integration_code = params
        .get("integration")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    match list_sync_jobs_for_application(SyncJobListQuery {
        application_id: auth.application_id,
        status,
        integration_code,
        page,
        per_page,
    })
    .await
    {
        Ok(body) => Response::new((StatusCode::OK, Json(body))),
        Err(SyncActionError::IntegrationNotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat daftar pekerjaan sinkronisasi.",
            correlation_id.as_deref(),
        ),
    }
}

/// `GET /api/v1/sync-jobs/{id}` — status dan ringkasan hitungan satu pekerjaan sinkronisasi.
pub async fn show(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(job_id) = Uuid::parse_str(id.trim()) else {
        return problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Pekerjaan sinkronisasi tidak ditemukan.",
            correlation_id.as_deref(),
        );
    };

    match get_sync_job_for_application(auth.application_id, job_id).await {
        Ok(Some(body)) => Response::new((StatusCode::OK, Json(body))),
        Ok(None) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Pekerjaan sinkronisasi tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat detail pekerjaan sinkronisasi.",
            correlation_id.as_deref(),
        ),
    }
}
