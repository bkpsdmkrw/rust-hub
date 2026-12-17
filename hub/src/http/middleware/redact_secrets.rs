//! Middleware penjaga respons HTTP agar tidak pernah membocorkan secret/kredensial (T05, Bagian E.4 & J.2).

use laravel::axum;
use laravel::http::header::HeaderName;
use laravel::http::{HeaderValue, Middleware, Next, Request, Response, header};
use serde_json::Value;

use crate::security::redaction;

const MAX_INSPECT_BYTES: usize = 16 * 1024 * 1024;

/// Middleware yang memastikan header dan body JSON respons tersamarkan dari field sensitif.
#[derive(Debug, Clone, Copy, Default)]
pub struct RedactSecrets;

fn is_exempt_from_body_redaction(path: &str) -> bool {
    path == "/api/v1/apps/token"
        || path == "/api/v1/oauth/token"
        || path.ends_with("/apps/token")
        || path.ends_with("/oauth/token")
        || (path.starts_with("/portal/aplikasi/") && path.ends_with("/kredensial"))
}

fn is_auth_session_path(path: &str) -> bool {
    path.starts_with("/masuk")
        || path.starts_with("/keluar")
        || path.starts_with("/api/v1/oauth/")
        || path.starts_with("/api/v1/auth/")
}

fn is_json_content_type(headers: &laravel::http::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            let lower = ct.to_ascii_lowercase();
            lower.contains("application/json") || lower.contains("+json")
        })
}

fn sanitize_response_headers(
    headers: &mut laravel::http::HeaderMap,
    allow_set_cookie: bool,
) {
    let sensitive_names: Vec<HeaderName> = headers
        .keys()
        .filter(|name| {
            let lower = name.as_str().to_ascii_lowercase();
            if lower == "set-cookie" && allow_set_cookie {
                return false;
            }
            redaction::is_sensitive_field(&lower)
        })
        .cloned()
        .collect();

    for name in sensitive_names {
        headers.insert(name, HeaderValue::from_static(redaction::REDACTED_VALUE));
    }
}

impl Middleware for RedactSecrets {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let path = request.path().to_owned();
        let skip_body_redaction = is_exempt_from_body_redaction(&path);
        let allow_set_cookie = !path.starts_with("/api/") || is_auth_session_path(&path);

        let response = next.run(request).await;
        let http_resp = response.into_http();
        let (mut parts, body) = http_resp.into_parts();

        sanitize_response_headers(&mut parts.headers, allow_set_cookie);

        if skip_body_redaction || !is_json_content_type(&parts.headers) {
            return Ok(Response::from_http(axum::http::Response::from_parts(parts, body)));
        }

        let bytes = match axum::body::to_bytes(body, MAX_INSPECT_BYTES).await {
            Ok(b) => b,
            Err(err) => {
                eprintln!("[RedactSecrets] gagal membaca body respons JSON untuk inspeksi redaksi: {err}");
                return Ok(Response::from_http(axum::http::Response::from_parts(
                    parts,
                    axum::body::Body::empty(),
                )));
            }
        };

        if let Ok(mut json_val) = serde_json::from_slice::<Value>(&bytes) {
            redaction::redact_json_in_place(&mut json_val);
            if let Ok(serialized) = serde_json::to_vec(&json_val) {
                parts.headers.remove(header::CONTENT_LENGTH);
                return Ok(Response::from_http(axum::http::Response::from_parts(
                    parts,
                    axum::body::Body::from(serialized),
                )));
            }
        }

        Ok(Response::from_http(axum::http::Response::from_parts(
            parts,
            axum::body::Body::from(bytes),
        )))
    }
}
