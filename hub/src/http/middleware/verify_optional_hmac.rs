//! Middleware verifikasi HMAC tulis opsional (`X-Hub-Timestamp` + `X-Hub-Signature-256`) untuk operasi tulis API (`PRD §7.1`).

use laravel::http::{Method, Middleware, Next, Request, Response, StatusCode};
use laravel::time::Timestamp;

use crate::actions::applications::AuthenticatedApplication;
use crate::actions::credentials;
use crate::actions::webhooks::verify_timestamped_hmac;
use crate::crypto::CredentialBox;
use crate::http::problem::problem;
use crate::models::integration;

/// Verifikasi HMAC-SHA256 opsional pada endpoint tulis `/api/v1/integrations/{code}*`
/// apabila pemanggil menyertakan `X-Hub-Signature-256` atau `X-Hub-Timestamp`.
#[derive(Debug, Clone, Copy, Default)]
pub struct VerifyOptionalWriteHmac;

fn extract_integration_code_from_path(path: &str) -> Option<&str> {
    let parts: Vec<&str> = path
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match parts.as_slice() {
        ["api", "v1", "integrations", code, ..] | ["integrations", code, ..] => {
            let trimmed = code.trim();
            if trimmed.is_empty() || trimmed == "tte" {
                None
            } else {
                Some(trimmed)
            }
        }
        _ => None,
    }
}

impl Middleware for VerifyOptionalWriteHmac {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let is_write = matches!(
            *request.method(),
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        );
        if !is_write {
            return Ok(next.run(request).await);
        }

        let ts_header = request.header("x-hub-timestamp").map(str::to_owned);
        let sig_header = request.header("x-hub-signature-256").map(str::to_owned);
        if ts_header.is_none() && sig_header.is_none() {
            return Ok(next.run(request).await);
        }

        let correlation_id = request.id().map(str::to_owned);
        let Some(code) = extract_integration_code_from_path(request.path()) else {
            return Ok(next.run(request).await);
        };

        let Some(auth) = request.extension::<AuthenticatedApplication>() else {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Unauthorized",
                "Identitas aplikasi tidak tersedia.",
                correlation_id.as_deref(),
            ));
        };

        let Some(integ) =
            integration::find_visible_to_application(auth.application_id, code).await?
        else {
            return Ok(next.run(request).await);
        };

        let Ok(crypto_box) = CredentialBox::from_config() else {
            return Ok(problem(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
                "Internal Server Error",
                "Konfigurasi kunci enkripsi aplikasi tidak valid.",
                correlation_id.as_deref(),
            ));
        };

        let Ok(secrets) = credentials::load_secret_bag(&crypto_box, integ.id).await else {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "invalid-signature",
                "Unauthorized",
                "Gagal memuat secret penandatanganan permintaan.",
                correlation_id.as_deref(),
            ));
        };

        let active_secret = secrets
            .get("signing_secret")
            .or_else(|| secrets.get("webhook_secret"));
        let fallback_secret = secrets
            .get_fallback("signing_secret")
            .or_else(|| secrets.get_fallback("webhook_secret"));

        let Some(secret) = active_secret else {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "invalid-signature",
                "Unauthorized",
                "Integrasi belum memiliki slot `signing_secret` atau `webhook_secret` untuk verifikasi HMAC.",
                correlation_id.as_deref(),
            ));
        };

        request.load_input().await?;
        let raw_body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
        let now_epoch = Timestamp::from(laravel::now()).as_second();

        if let Err(msg) = verify_timestamped_hmac(
            secret,
            fallback_secret,
            ts_header.as_deref(),
            sig_header.as_deref(),
            raw_body,
            now_epoch,
        ) {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "invalid-signature",
                "Unauthorized",
                msg,
                correlation_id.as_deref(),
            ));
        }

        Ok(next.run(request).await)
    }
}
