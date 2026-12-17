//! Middleware audit otomatis untuk operasi tulis dan panggilan gateway (T05, Bagian B.2 #4).
//!
// TODO(O-05): Kebijakan retensi integration_logs dan data pribadi ASN menunggu keputusan BKPSDM + Diskominfo

use std::time::Instant;

use laravel::http::{Method, Middleware, Next, Request, Response};
use serde_json::{Value, json};

use crate::actions::applications::AuthenticatedApplication;
use crate::actions::audit::{RecordAuditEventInput, record_audit_event};
use crate::security::redaction;

/// Middleware pencatat `audit_events` untuk operasi tulis dan gateway API.
#[derive(Debug, Clone, Copy, Default)]
pub struct AuditGateway;

fn is_gateway_read_path(path: &str) -> bool {
    path.starts_with("/api/v1/resources/")
        || path.starts_with("/api/v1/sim-asn/")
        || path.starts_with("/api/v1/si-asn/")
        || path.starts_with("/api/v1/tte/")
        || path.starts_with("/api/v1/integrations/tte/")
}

fn should_audit(method: &Method, path: &str) -> bool {
    if path == "/up" || path == "/api/v1/health" || path == "/health" {
        return false;
    }

    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) || is_gateway_read_path(path)
}

fn infer_target(path: &str) -> (String, String) {
    let trimmed = path.trim_start_matches('/');
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();

    match parts.as_slice() {
        ["api", "v1", "integrations", code, ..] => ("integration".to_owned(), (*code).to_owned()),
        ["api", "v1", "resources", resource, id, ..] => {
            (format!("resource:{resource}"), (*id).to_owned())
        }
        ["api", "v1", "resources", resource] => {
            ("resource".to_owned(), (*resource).to_owned())
        }
        ["api", "v1", "webhooks", id, ..] => ("webhook".to_owned(), (*id).to_owned()),
        ["api", "v1", "sync-jobs", id, ..] => ("sync_job".to_owned(), (*id).to_owned()),
        ["api", "v1", "apps", sub, ..] => ("application".to_owned(), (*sub).to_owned()),
        ["api", "v1", "sim-asn", ..] => ("gateway:sim_asn".to_owned(), path.to_owned()),
        ["api", "v1", "si-asn", ..] => ("gateway:si_asn".to_owned(), path.to_owned()),
        ["api", "v1", "tte", ..] => ("gateway:tte".to_owned(), path.to_owned()),
        _ => ("gateway_route".to_owned(), path.to_owned()),
    }
}

impl Middleware for AuditGateway {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let method = request.method().clone();
        let path = request.path().to_owned();

        if !should_audit(&method, &path) {
            return Ok(next.run(request).await);
        }

        let started = Instant::now();
        let correlation_id = request.id().map(str::to_owned);
        let ip = request.ip();
        let redacted_headers = redaction::redact_headers(request.headers());
        let query_redacted = request
            .uri()
            .query()
            .map(|q| redaction::redact_url(&format!("{path}?{q}")));

        let (actor_type, actor_id) = match request.extension::<AuthenticatedApplication>() {
            Some(auth) => (
                "application".to_owned(),
                Some(auth.application_id.to_string()),
            ),
            None => ("system".to_owned(), None),
        };

        let request_body_redacted: Option<Value> = request
            .content()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .map(|val| redaction::redact_json(&val));

        let response = next.run(request).await;
        let status = response.status().as_u16();
        let duration_ms = started.elapsed().as_millis() as u64;

        let (target_type, target_id) = infer_target(&path);
        let action = format!("gateway.{}", method.as_str().to_ascii_lowercase());

        let changes = json!({
            "method": method.as_str(),
            "path": path,
            "query_url": query_redacted,
            "headers": redacted_headers,
            "request_body": request_body_redacted,
            "response_status": status,
            "duration_ms": duration_ms,
        });

        if let Err(err) = record_audit_event(RecordAuditEventInput {
            actor_type,
            actor_id,
            action,
            target_type,
            target_id,
            changes: Some(changes),
            ip: Some(ip),
            correlation_id,
        })
        .await
        {
            eprintln!("[AuditGateway] gagal mencatat audit_events: {err}");
        }

        Ok(response)
    }
}
