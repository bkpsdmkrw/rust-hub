//! Middleware penegakan batas ukuran body maksimum 10 MB dan rate limit per aplikasi (Bagian J.3, T19).

use std::net::IpAddr;

use laravel::axum;
use laravel::http::{Middleware, Next, Request, Response, StatusCode, header};

use crate::actions::applications::AuthenticatedApplication;
use crate::http::problem::problem;
use crate::security::rate_limit::{
    RateLimitDecision, check_application_limit_with, check_key_limit_with,
    configured_per_minute, rate_limit_exceeded_response,
};

/// Batas maksimum ukuran body HTTP API (10 MB = 10 * 1024 * 1024 byte, Bagian J.3).
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Copy)]
struct BodyLimitChecked;

#[derive(Clone, Copy)]
struct RateLimitChecked;

/// Middleware penegak batas body 10 MB (`413 Payload Too Large`) dan rate limit per `application_id` (`429`).
#[derive(Debug, Clone, Copy)]
pub struct EnforceLimits {
    max_body_bytes: usize,
    rate_limit_override: Option<u32>,
    limit_unauthenticated_by_ip: bool,
}

impl Default for EnforceLimits {
    fn default() -> Self {
        Self::new()
    }
}

impl EnforceLimits {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_body_bytes: MAX_BODY_BYTES,
            rate_limit_override: None,
            limit_unauthenticated_by_ip: true,
        }
    }

    #[must_use]
    pub const fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = max_body_bytes;
        self
    }

    #[must_use]
    pub const fn with_rate_limit_per_minute(mut self, per_minute: u32) -> Self {
        self.rate_limit_override = Some(per_minute);
        self
    }

    #[must_use]
    pub const fn limit_unauthenticated_by_ip(mut self, enabled: bool) -> Self {
        self.limit_unauthenticated_by_ip = enabled;
        self
    }

    fn payload_too_large_response(&self, correlation_id: Option<&str>) -> Response {
        let mb = self.max_body_bytes / (1024 * 1024);
        let detail = if mb > 0 && self.max_body_bytes.is_multiple_of(1024 * 1024) {
            format!("Ukuran payload permintaan melebihi batas maksimum {mb} MB.")
        } else {
            format!(
                "Ukuran payload permintaan melebihi batas maksimum {} byte.",
                self.max_body_bytes
            )
        };

        problem(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload-too-large",
            "Payload Too Large",
            detail,
            correlation_id,
        )
    }

    async fn check_body_size(
        &self,
        mut request: Request,
        correlation_id: Option<&str>,
    ) -> Result<Request, Response> {
        if request.extension::<BodyLimitChecked>().is_some() {
            return Ok(request);
        }

        if let Some(len) = request
            .header(header::CONTENT_LENGTH)
            .and_then(|v| v.trim().parse::<usize>().ok())
            && len > self.max_body_bytes
        {
            return Err(self.payload_too_large_response(correlation_id));
        }

        if let Some(loaded_bytes) = request.content() {
            if loaded_bytes.len() > self.max_body_bytes {
                return Err(self.payload_too_large_response(correlation_id));
            }
            request.extensions_mut().insert(BodyLimitChecked);
            return Ok(request);
        }

        let is_multipart = request
            .header(header::CONTENT_TYPE)
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("multipart/form-data"));

        if !is_multipart
            && matches!(
                request.method().as_str(),
                "POST" | "PUT" | "PATCH" | "DELETE"
            )
        {
            let http_req = request.into_http();
            let (mut parts, body) = http_req.into_parts();
            let bytes = match axum::body::to_bytes(body, self.max_body_bytes).await {
                Ok(b) => b,
                Err(_) => return Err(self.payload_too_large_response(correlation_id)),
            };
            parts.extensions.insert(BodyLimitChecked);
            let rebuilt = axum::http::Request::from_parts(parts, axum::body::Body::from(bytes));
            return Ok(Request::from_http(rebuilt));
        }

        request.extensions_mut().insert(BodyLimitChecked);
        Ok(request)
    }
}

fn should_skip_limits(path: &str) -> bool {
    path == "/up" || path == "/api/v1/health" || path == "/health"
}

impl Middleware for EnforceLimits {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let path = request.path().to_owned();
        if should_skip_limits(&path) {
            return Ok(next.run(request).await);
        }

        let correlation_id = request.id().map(str::to_owned);

        request = match self.check_body_size(request, correlation_id.as_deref()).await {
            Ok(req) => req,
            Err(resp) => return Ok(resp),
        };

        let mut rate_headers: Option<(u32, u32)> = None;
        if request.extension::<RateLimitChecked>().is_none() {
            let per_minute = self
                .rate_limit_override
                .unwrap_or_else(configured_per_minute)
                .max(1);

            let decision = if let Some(auth) = request.extension::<AuthenticatedApplication>().cloned() {
                request.extensions_mut().insert(RateLimitChecked);
                check_application_limit_with(auth.application_id, per_minute).await
            } else if self.limit_unauthenticated_by_ip {
                let ip: IpAddr = request.ip();
                let key = format!("hub:ip:{ip}:{path}");
                request.extensions_mut().insert(RateLimitChecked);
                check_key_limit_with(&key, per_minute).await
            } else {
                Ok(RateLimitDecision::Allowed {
                    limit: per_minute,
                    remaining: per_minute,
                })
            };

            match decision {
                Ok(RateLimitDecision::Allowed { limit, remaining }) => {
                    rate_headers = Some((limit, remaining));
                }
                Ok(RateLimitDecision::Exceeded {
                    limit,
                    retry_after_secs,
                }) => {
                    return Ok(rate_limit_exceeded_response(
                        limit,
                        retry_after_secs,
                        correlation_id.as_deref(),
                    ));
                }
                Err(err) => {
                    eprintln!("[EnforceLimits] gagal memeriksa rate limit: {err}");
                }
            }
        }

        let mut response = next.run(request).await;
        if let Some((limit, remaining)) = rate_headers {
            response = response
                .with_header("X-RateLimit-Limit", limit.to_string())
                .with_header("X-RateLimit-Remaining", remaining.to_string());
        }

        Ok(response)
    }
}
