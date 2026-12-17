//! Pembatasan laju permintaan per `application_id` (Bagian J.3, T19).
//!
//! Batas default adalah 60 permintaan/menit dan dapat dikonfigurasi lewat
//! variabel lingkungan `HUB_RATE_LIMIT_PER_MINUTE`.

use std::fmt;

use laravel::http::{Response, StatusCode};
use laravel::rate_limit::{self, Limit, Quota};
use uuid::Uuid;

use crate::http::problem::problem;

/// Batas laju permintaan default per menit per aplikasi (Bagian J.3).
pub const DEFAULT_RATE_LIMIT_PER_MINUTE: u32 = 60;

/// Konfigurasi rate limiter HUB yang dibaca dari `HUB_RATE_LIMIT_PER_MINUTE`.
#[derive(Debug, Clone, laravel::config::Section)]
pub struct RateLimitConfig {
    #[env("HUB_RATE_LIMIT_PER_MINUTE", default = 60)]
    pub per_minute: u32,
}

/// Hasil pengecekan kuota rate limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    Allowed {
        limit: u32,
        remaining: u32,
    },
    Exceeded {
        limit: u32,
        retry_after_secs: u64,
    },
}

#[derive(Debug)]
pub enum RateLimitError {
    Internal(laravel::Error),
}

impl fmt::Display for RateLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Internal(err) => write!(f, "kesalahan rate limiter: {err}"),
        }
    }
}

impl std::error::Error for RateLimitError {}

impl From<laravel::Error> for RateLimitError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

/// Ambil nilai batas permintaan/menit aktif dari konfigurasi aplikasi atau env.
#[must_use]
pub fn configured_per_minute() -> u32 {
    if laravel::context::Context::current().is_some()
        && let Some(cfg) = laravel::config().get::<RateLimitConfig>()
        && cfg.per_minute > 0
    {
        return cfg.per_minute;
    }

    if let Ok(raw) = std::env::var("HUB_RATE_LIMIT_PER_MINUTE")
        && let Ok(parsed) = raw.trim().parse::<u32>()
        && parsed > 0
    {
        return parsed;
    }

    DEFAULT_RATE_LIMIT_PER_MINUTE
}

/// Periksa dan konsumsi 1 kuota untuk satu `application_id` memakai batas terkonfigurasi.
pub async fn check_application_limit(
    application_id: Uuid,
) -> Result<RateLimitDecision, RateLimitError> {
    check_application_limit_with(application_id, configured_per_minute()).await
}

/// Periksa dan konsumsi 1 kuota untuk satu `application_id` dengan batas eksplisit per menit.
pub async fn check_application_limit_with(
    application_id: Uuid,
    per_minute: u32,
) -> Result<RateLimitDecision, RateLimitError> {
    let key = format!("hub:app:{application_id}");
    check_key_limit_with(&key, per_minute).await
}

/// Periksa dan konsumsi 1 kuota untuk kunci rate limit generik (mis. per `application_id` atau IP).
pub async fn check_key_limit_with(
    key: &str,
    per_minute: u32,
) -> Result<RateLimitDecision, RateLimitError> {
    let limit_val = per_minute.max(1);
    let outcome = rate_limit::attempt(key, Limit::per_minute(limit_val)).await?;

    match outcome {
        Ok(Quota { .. }) => {
            let quota = outcome.unwrap();
            Ok(RateLimitDecision::Allowed {
                limit: quota.limit(),
                remaining: quota.remaining(),
            })
        }
        Err(too_many) => {
            let dur = too_many.retry_after();
            let secs = dur.as_secs() + u64::from(dur.subsec_nanos() > 0);
            Ok(RateLimitDecision::Exceeded {
                limit: too_many.limit(),
                retry_after_secs: secs.max(1),
            })
        }
    }
}

/// Bangun respons `429 Too Many Requests` sesuai RFC 9457 Problem Details beserta header `Retry-After`.
pub fn rate_limit_exceeded_response(
    limit: u32,
    retry_after_secs: u64,
    correlation_id: Option<&str>,
) -> Response {
    let retry_after_secs = retry_after_secs.max(1);
    problem(
        StatusCode::TOO_MANY_REQUESTS,
        "rate-limit-exceeded",
        "Too Many Requests",
        format!(
            "Batas laju permintaan ({limit} permintaan/menit) terlampaui. Coba lagi dalam {retry_after_secs} detik."
        ),
        correlation_id,
    )
    .with_header("Retry-After", retry_after_secs.to_string())
    .with_header("X-RateLimit-Limit", limit.to_string())
    .with_header("X-RateLimit-Remaining", "0")
}
