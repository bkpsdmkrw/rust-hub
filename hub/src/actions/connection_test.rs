//! Uji koneksi 4 tahap (`DNS -> TLS -> Auth -> Sample`) dengan SSRF guard dan pencatatan `integration_logs` (T06, Bagian G.5).

use std::fmt;
use std::time::Instant;

use async_trait::async_trait;
use laravel::http::client::Client;
use laravel::time::ToSpan as _;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::actions::audit::{self, RecordAuditEventInput};
use crate::actions::credentials::{self, CredentialActionError};
use crate::crypto::CredentialBox;
use crate::integrations::adapter::{
    AdapterContext, ConnectionStage, ConnectionTest, StageResult,
};
use crate::integrations::registry::AdapterRegistry;
use crate::models::integration::{self, Integration};
use crate::models::integration_endpoint::{self, IntegrationEndpoint};
use crate::models::integration_log::{self, NewIntegrationLog};
use crate::security::redaction;
use crate::security::ssrf::{
    self, DnsResolver, SsrfPolicy, SystemDnsResolver, ValidatedTarget,
};

#[derive(Debug)]
pub enum ConnectionTestError {
    NotFound,
    AdapterUnavailable(String),
    Credentials(CredentialActionError),
    Internal(laravel::Error),
}

impl fmt::Display for ConnectionTestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("Integrasi tidak ditemukan."),
            Self::AdapterUnavailable(msg) => write!(f, "Adapter integrasi tidak tersedia: {msg}"),
            Self::Credentials(err) => write!(f, "Gagal memuat kredensial integrasi: {err}"),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for ConnectionTestError {}

impl From<laravel::Error> for ConnectionTestError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

impl From<CredentialActionError> for ConnectionTestError {
    fn from(err: CredentialActionError) -> Self {
        Self::Credentials(err)
    }
}

/// Hasil lengkap uji koneksi 4 tahap beserta status akhir integrasi.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ConnectionTestOutcome {
    pub integration_id: Uuid,
    pub integration_code: String,
    pub previous_status: String,
    pub status: String,
    pub ok: bool,
    pub stages: Vec<StageResult>,
    pub correlation_id: String,
}

/// Abstraksi verifikasi tahap TLS agar dapat diuji deterministik tanpa jaringan eksternal.
#[async_trait]
pub trait TlsVerifier: Send + Sync {
    async fn verify(
        &self,
        target: &ValidatedTarget,
        http: &Client,
        timeout_ms: i32,
    ) -> StageResult;
}

/// Verifikator TLS nyata menggunakan `Client` ter-pin DNS dan validasi sertifikat rustls.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpTlsVerifier;

#[async_trait]
impl TlsVerifier for HttpTlsVerifier {
    async fn verify(
        &self,
        target: &ValidatedTarget,
        http: &Client,
        timeout_ms: i32,
    ) -> StageResult {
        let start = Instant::now();
        if target.scheme == "http" && target.used_local_dev_bypass {
            return StageResult {
                stage: ConnectionStage::Tls,
                ok: true,
                duration_ms: start.elapsed().as_millis() as u64,
                detail: "Mode local-dev HTTP aktif (tanpa TLS)".to_owned(),
            };
        }

        let timeout = i64::from(timeout_ms.max(1000));
        match http
            .head(&target.url)
            .timeout(timeout.milliseconds())
            .await
        {
            Ok(resp) => StageResult {
                stage: ConnectionStage::Tls,
                ok: true,
                duration_ms: start.elapsed().as_millis() as u64,
                detail: format!("TLS handshake valid (HTTP {})", resp.status().as_u16()),
            },
            Err(err) => StageResult {
                stage: ConnectionStage::Tls,
                ok: false,
                duration_ms: start.elapsed().as_millis() as u64,
                detail: sanitize_stage_detail(&format!("verifikasi TLS gagal: {err}")),
            },
        }
    }
}

/// Mock verifikator TLS untuk pengujian unit/integrasi tanpa handshake jaringan nyata.
#[derive(Debug, Clone)]
pub struct MockTlsVerifier {
    ok: bool,
    detail: String,
}

impl MockTlsVerifier {
    #[must_use]
    pub fn pass(detail: impl Into<String>) -> Self {
        Self {
            ok: true,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn fail(detail: impl Into<String>) -> Self {
        Self {
            ok: false,
            detail: detail.into(),
        }
    }
}

#[async_trait]
impl TlsVerifier for MockTlsVerifier {
    async fn verify(
        &self,
        _target: &ValidatedTarget,
        _http: &Client,
        _timeout_ms: i32,
    ) -> StageResult {
        StageResult {
            stage: ConnectionStage::Tls,
            ok: self.ok,
            duration_ms: 1,
            detail: sanitize_stage_detail(&self.detail),
        }
    }
}

const fn stage_phase(stage: ConnectionStage) -> &'static str {
    match stage {
        ConnectionStage::Dns => "connection_test.dns",
        ConnectionStage::Tls => "connection_test.tls",
        ConnectionStage::Auth => "connection_test.auth",
        ConnectionStage::Sample => "connection_test.sample",
    }
}

fn sanitize_stage_detail(raw: &str) -> String {
    let redacted = redaction::redact_url(raw);
    // Hindari membocorkan alamat IP internal dalam pesan kesalahan.
    for private_prefix in [
        "127.",
        "10.",
        "192.168.",
        "169.254.",
        "100.64.",
        "::1",
        "fc00:",
        "fd00:",
        "fe80:",
        "::ffff:",
    ] {
        if redacted.contains(private_prefix) {
            return "Koneksi ditolak atau gagal mencapai jaringan tujuan.".to_owned();
        }
    }
    redacted
}

fn extract_base_url(integration: &Integration) -> Option<String> {
    integration
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            integration
                .config
                .get("base_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned)
}

async fn log_stage(
    integration: &Integration,
    correlation_id: &str,
    stage: &StageResult,
    safe_url: Option<&str>,
) -> laravel::Result<()> {
    let duration = i32::try_from(stage.duration_ms).unwrap_or(i32::MAX);
    let request_meta = safe_url.map(|url| {
        redaction::redact_json(&json!({
            "integration_code": integration.code,
            "adapter_key": integration.adapter_key,
            "url": url,
        }))
    });
    let response_meta = redaction::redact_json(&json!({
        "stage": stage.stage,
        "ok": stage.ok,
        "detail": sanitize_stage_detail(&stage.detail),
    }));

    integration_log::insert(&NewIntegrationLog {
        application_id: integration.application_id,
        integration_id: Some(integration.id),
        correlation_id: Some(correlation_id.to_owned()),
        phase: stage_phase(stage.stage).to_owned(),
        request_meta,
        response_meta: Some(response_meta),
        duration_ms: Some(duration),
        status: if stage.ok { "ok" } else { "failed" }.to_owned(),
    })
    .await?;

    Ok(())
}

async fn pick_test_endpoint(integration_id: Uuid) -> laravel::Result<IntegrationEndpoint> {
    let endpoints = integration_endpoint::list_by_integration(integration_id).await?;
    if let Some(ep) = endpoints
        .iter()
        .find(|e| e.direction == "inbound")
        .or_else(|| endpoints.first())
    {
        return Ok(ep.clone());
    }

    let integration = integration::find_by_id(integration_id).await?;
    let fallback_path = match integration.as_ref() {
        Some(i) if i.adapter_key == "si_asn" => "/pns/data-utama/{nipBaru}".to_owned(),
        _ => "/".to_owned(),
    };

    Ok(IntegrationEndpoint {
        id: Uuid::nil(),
        integration_id,
        code: "health".to_owned(),
        method: "GET".to_owned(),
        path: fallback_path,
        direction: "inbound".to_owned(),
        resource: None,
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
}

fn has_all_four_stages_passed(stages: &[StageResult]) -> bool {
    let required = [
        ConnectionStage::Dns,
        ConnectionStage::Tls,
        ConnectionStage::Auth,
        ConnectionStage::Sample,
    ];
    required.iter().all(|req| {
        stages
            .iter()
            .find(|s| s.stage == *req)
            .is_some_and(|s| s.ok)
    })
}

/// Jalankan uji koneksi 4 tahap berdasarkan `integration_id` dengan resolver dan verifikator sistem.
pub async fn test_integration_connection(
    integration_id: Uuid,
    registry: &AdapterRegistry,
    crypto_box: &CredentialBox,
    correlation_id: Option<String>,
) -> Result<ConnectionTestOutcome, ConnectionTestError> {
    let integration = integration::find_by_id(integration_id)
        .await?
        .ok_or(ConnectionTestError::NotFound)?;

    let resolver = SystemDnsResolver;
    let tls = HttpTlsVerifier;
    let policy = SsrfPolicy::from_env();

    test_integration_connection_with_deps(
        integration,
        registry,
        crypto_box,
        &resolver,
        &tls,
        policy,
        None,
        correlation_id,
    )
    .await
}

/// Jalankan uji koneksi 4 tahap untuk integrasi yang boleh diakses `application_id` (isolasi ADR-004).
pub async fn test_integration_connection_for_application(
    application_id: Uuid,
    integration_code: &str,
    registry: &AdapterRegistry,
    crypto_box: &CredentialBox,
    correlation_id: Option<String>,
) -> Result<ConnectionTestOutcome, ConnectionTestError> {
    let integration = integration::find_visible_to_application(application_id, integration_code)
        .await?
        .ok_or(ConnectionTestError::NotFound)?;

    let resolver = SystemDnsResolver;
    let tls = HttpTlsVerifier;
    let policy = SsrfPolicy::from_env();

    test_integration_connection_with_deps(
        integration,
        registry,
        crypto_box,
        &resolver,
        &tls,
        policy,
        None,
        correlation_id,
    )
    .await
}

/// Jalankan uji koneksi 4 tahap dengan dependensi DNS, TLS, kebijakan SSRF, dan HTTP client yang dapat diinjeksi.
#[allow(clippy::too_many_arguments)]
pub async fn test_integration_connection_with_deps(
    integration: Integration,
    registry: &AdapterRegistry,
    crypto_box: &CredentialBox,
    resolver: &dyn DnsResolver,
    tls_verifier: &dyn TlsVerifier,
    ssrf_policy: SsrfPolicy,
    http_override: Option<Client>,
    correlation_id: Option<String>,
) -> Result<ConnectionTestOutcome, ConnectionTestError> {
    let correlation_id = correlation_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| Uuid::now_v7().to_string());
    let previous_status = integration.status.clone();
    let mut stages: Vec<StageResult> = Vec::with_capacity(4);

    let Some(raw_base_url) = extract_base_url(&integration) else {
        let dns_fail = StageResult {
            stage: ConnectionStage::Dns,
            ok: false,
            duration_ms: 0,
            detail: "base_url integrasi belum diisi.".to_owned(),
        };
        log_stage(&integration, &correlation_id, &dns_fail, None).await?;
        stages.push(dns_fail);
        return finalize_test(integration, previous_status, stages, correlation_id).await;
    };

    // Tahap 1: DNS + SSRF Guard
    let dns_start = Instant::now();
    let target = match ssrf::validate_outgoing_url(&raw_base_url, resolver, &ssrf_policy).await {
        Ok(validated) => {
            let detail = if validated.used_test_domain {
                format!("{} -> domain uji tervalidasi", validated.host)
            } else {
                format!(
                    "{} -> teresolusi ({} alamat publik)",
                    validated.host,
                    validated.pinned_addrs.len()
                )
            };
            let stage = StageResult {
                stage: ConnectionStage::Dns,
                ok: true,
                duration_ms: dns_start.elapsed().as_millis() as u64,
                detail,
            };
            log_stage(
                &integration,
                &correlation_id,
                &stage,
                Some(&redaction::redact_url(&validated.url)),
            )
            .await?;
            stages.push(stage);
            validated
        }
        Err(err) => {
            let stage = StageResult {
                stage: ConnectionStage::Dns,
                ok: false,
                duration_ms: dns_start.elapsed().as_millis() as u64,
                detail: err.safe_message(),
            };
            log_stage(
                &integration,
                &correlation_id,
                &stage,
                Some(&redaction::redact_url(&raw_base_url)),
            )
            .await?;
            stages.push(stage);
            return finalize_test(integration, previous_status, stages, correlation_id).await;
        }
    };

    let http_client = http_override.unwrap_or_else(|| target.build_pinned_client(&ssrf_policy));
    let safe_url = redaction::redact_url(&target.url);

    // Tahap 2: TLS
    let tls_stage = tls_verifier
        .verify(&target, &http_client, integration.timeout_ms)
        .await;
    let tls_ok = tls_stage.ok;
    log_stage(&integration, &correlation_id, &tls_stage, Some(&safe_url)).await?;
    stages.push(tls_stage);

    if !tls_ok {
        return finalize_test(integration, previous_status, stages, correlation_id).await;
    }

    // Tahap 3 & 4: Auth -> Sample via adapter
    let adapter = registry
        .resolve_for(&integration)
        .map_err(|err| ConnectionTestError::AdapterUnavailable(err.to_string()))?;
    let secrets = credentials::load_secret_bag(crypto_box, integration.id).await?;
    let endpoint = pick_test_endpoint(integration.id).await?;

    // Endpoint berparameter (mis. `/api/pegawai/{id}`) memakai parameter uji/jadwal bila tersedia.
    let test_params = integration
        .config
        .get("connection_test_params")
        .or_else(|| integration.config.get("schedule_params"))
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));

    let adapter_result: ConnectionTest = adapter
        .test(&AdapterContext {
            integration: integration.clone(),
            secrets,
            endpoint,
            params: test_params,
            pagination: None,
            http: http_client,
        })
        .await;

    for mut stage in adapter_result.stages {
        stage.detail = sanitize_stage_detail(&stage.detail);
        log_stage(&integration, &correlation_id, &stage, Some(&safe_url)).await?;
        stages.push(stage);
    }

    let auth_rejected = stages.iter().any(|s| {
        !s.ok
            && (s.stage == ConnectionStage::Auth
                || (s.stage == ConnectionStage::Sample
                    && (s.detail.contains("HTTP 401") || s.detail.contains("HTTP 403"))))
    });
    if auth_rejected && let Ok(rolled_back) = credentials::rollback_failed_rotations(integration.id).await
        && rolled_back > 0
    {
        let _ = audit::record_audit_event(RecordAuditEventInput {
            actor_type: integration
                .application_id
                .map_or_else(|| "system".to_owned(), |_| "application".to_owned()),
            actor_id: integration.application_id.map(|id| id.to_string()),
            action: "credential.rotation_rolled_back".to_owned(),
            target_type: "integration".to_owned(),
            target_id: integration.id.to_string(),
            changes: Some(json!({
                "integration_code": integration.code,
                "rolled_back_slots": rolled_back,
                "reason": "auth_stage_failed",
            })),
            ip: None,
            correlation_id: Some(correlation_id.clone()),
        })
        .await;
    }

    finalize_test(integration, previous_status, stages, correlation_id).await
}

async fn finalize_test(
    integration: Integration,
    previous_status: String,
    stages: Vec<StageResult>,
    correlation_id: String,
) -> Result<ConnectionTestOutcome, ConnectionTestError> {
    let all_ok = has_all_four_stages_passed(&stages);
    let ready_to_activate = if all_ok {
        crate::actions::integrations_manage::validate_activation_readiness(&integration, true)
            .await
            .is_ok()
    } else {
        false
    };
    let next_status = if all_ok && ready_to_activate {
        "active"
    } else if all_ok {
        "testing"
    } else if previous_status == "draft" {
        "draft"
    } else {
        "testing"
    };

    let updated = integration::update_status(integration.id, next_status)
        .await?
        .unwrap_or(integration);

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: updated
            .application_id
            .map_or_else(|| "system".to_owned(), |_| "application".to_owned()),
        actor_id: updated.application_id.map(|id| id.to_string()),
        action: "integration.tested".to_owned(),
        target_type: "integration".to_owned(),
        target_id: updated.id.to_string(),
        changes: Some(json!({
            "ok": all_ok,
            "status": {
                "from": previous_status,
                "to": updated.status,
            }
        })),
        ip: None,
        correlation_id: Some(correlation_id.clone()),
    })
    .await;

    Ok(ConnectionTestOutcome {
        integration_id: updated.id,
        integration_code: updated.code,
        previous_status,
        status: updated.status,
        ok: all_ok,
        stages,
        correlation_id,
    })
}
