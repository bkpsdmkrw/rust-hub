//! Handler API CRUD langganan webhook per aplikasi (`/api/v1/webhooks/*`) & penerima webhook masuk (`/api/v1/webhooks/inbound/{code}`).

use std::net::IpAddr;

use laravel::http::{Json, Request, Response, StatusCode};
use laravel::routing::Params;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::actions::webhooks::{
    WebhookError, WebhookInboundError, create_subscription, delete_subscription, get_subscription,
    list_deliveries, list_subscriptions, receive_inbound_webhook, update_subscription,
};
use crate::crypto::CredentialBox;
use crate::http::handlers::api::{
    parse_positive_u32, parse_query_pairs, require_authenticated_app,
};
use crate::http::problem::problem;

#[derive(Deserialize)]
struct CreateWebhookRequest {
    event: String,
    target_url: String,
    secret: String,
    #[serde(default = "default_active")]
    active: bool,
}

const fn default_active() -> bool {
    true
}

#[derive(Deserialize)]
struct UpdateWebhookRequest {
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    target_url: Option<String>,
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    active: Option<bool>,
}

fn map_webhook_error(err: WebhookError, correlation_id: Option<&str>) -> Response {
    match err {
        WebhookError::Validation(msg) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
            "Unprocessable Entity",
            msg,
            correlation_id,
        ),
        WebhookError::Conflict(msg) => problem(
            StatusCode::CONFLICT,
            "conflict",
            "Conflict",
            msg,
            correlation_id,
        ),
        WebhookError::NotFound => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id,
        ),
        WebhookError::Crypto(_) | WebhookError::Internal(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan saat memproses langganan webhook.",
            correlation_id,
        ),
    }
}

fn client_ip_addr(request: &Request) -> Option<IpAddr> {
    request
        .header("x-forwarded-for")
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<IpAddr>().ok())
        .or_else(|| Some(request.ip()))
}

/// `GET /api/v1/webhooks` — daftar langganan webhook milik aplikasi pemanggil.
pub async fn index(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    match list_subscriptions(auth.application_id).await {
        Ok(items) => Response::new((StatusCode::OK, Json(json!({ "data": items })))),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `POST /api/v1/webhooks` — daftarkan langganan webhook baru untuk aplikasi pemanggil.
pub async fn store(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<CreateWebhookRequest>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON tidak valid atau field wajib (`event`, `target_url`, `secret`) belum diisi.",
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

    match create_subscription(
        auth.application_id,
        &payload.event,
        &payload.target_url,
        &payload.secret,
        payload.active,
        &crypto_box,
    )
    .await
    {
        Ok(created) => Response::new((StatusCode::CREATED, Json(json!({ "data": created })))),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `GET /api/v1/webhooks/{id}` — detail satu langganan webhook (milik aplikasi lain -> 404).
pub async fn show(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(sub_id) = Uuid::parse_str(id.trim()) else {
        return problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        );
    };

    match get_subscription(auth.application_id, sub_id).await {
        Ok(Some(sub)) => Response::new((StatusCode::OK, Json(json!({ "data": sub })))),
        Ok(None) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `PUT`/`PATCH /api/v1/webhooks/{id}` — perbarui langganan webhook milik aplikasi (milik aplikasi lain -> 404).
pub async fn update(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(sub_id) = Uuid::parse_str(id.trim()) else {
        return problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        );
    };

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload) = serde_json::from_slice::<UpdateWebhookRequest>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON pembaruan webhook tidak valid.",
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

    match update_subscription(
        auth.application_id,
        sub_id,
        payload.event.as_deref(),
        payload.target_url.as_deref(),
        payload.secret.as_deref(),
        payload.active,
        &crypto_box,
    )
    .await
    {
        Ok(Some(updated)) => Response::new((StatusCode::OK, Json(json!({ "data": updated })))),
        Ok(None) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `DELETE /api/v1/webhooks/{id}` — hapus langganan webhook milik aplikasi (milik aplikasi lain -> 404).
pub async fn destroy(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(sub_id) = Uuid::parse_str(id.trim()) else {
        return problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        );
    };

    match delete_subscription(auth.application_id, sub_id).await {
        Ok(true) => Response::new((StatusCode::NO_CONTENT, "")),
        Ok(false) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `GET /api/v1/webhooks/{id}/deliveries` — riwayat pengiriman webhook untuk satu langganan aplikasi.
pub async fn deliveries(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let Ok(sub_id) = Uuid::parse_str(id.trim()) else {
        return problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        );
    };

    let params = parse_query_pairs(request.uri().query());
    let limit = match parse_positive_u32(params.get("limit").map(String::as_str), 50, "limit") {
        Ok(n) => i64::from(n.clamp(1, 200)),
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

    match list_deliveries(auth.application_id, sub_id, limit).await {
        Ok(Some(items)) => Response::new((StatusCode::OK, Json(json!({ "data": items })))),
        Ok(None) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Langganan webhook tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(err) => map_webhook_error(err, correlation_id.as_deref()),
    }
}

/// `POST /api/v1/webhooks/inbound/{code}` — penerima webhook masuk terverifikasi HMAC-SHA256 (`PRD §2`, `§7.1`).
pub async fn inbound(Params(code): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let ts_header = request.header("x-hub-timestamp").map(str::to_owned);
    let sig_header = request.header("x-hub-signature-256").map(str::to_owned);
    let ip = client_ip_addr(&request);
    let raw_body = request.content().map_or(&[][..], |bytes| bytes.as_ref());

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Konfigurasi kunci enkripsi aplikasi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    match receive_inbound_webhook(
        &code,
        ts_header.as_deref(),
        sig_header.as_deref(),
        raw_body,
        correlation_id.as_deref(),
        ip,
        &crypto_box,
    )
    .await
    {
        Ok(summary) => Response::new((StatusCode::ACCEPTED, Json(json!({ "data": summary })))),
        Err(WebhookInboundError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(WebhookInboundError::Disabled(msg)) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "integration-disabled",
            "Unprocessable Entity",
            msg,
            correlation_id.as_deref(),
        ),
        Err(WebhookInboundError::InvalidSignature(msg)) => problem(
            StatusCode::UNAUTHORIZED,
            "invalid-signature",
            "Unauthorized",
            msg,
            correlation_id.as_deref(),
        ),
        Err(WebhookInboundError::InvalidPayload(msg)) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            msg,
            correlation_id.as_deref(),
        ),
        Err(WebhookInboundError::Crypto(_) | WebhookInboundError::Internal(_)) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan saat memproses webhook masuk.",
            correlation_id.as_deref(),
        ),
    }
}
