//! Handler portal admin & self-service BKPSDM HUB (T09, T10, T16, T21).
//!
//! Seluruh rute dilindungi oleh `AuthenticatePortalAdmin` dan pengecekan RBAC
//! (`hub_admin`, `hub_operator`, `hub_auditor`), serta mencatat `audit_events`
//! untuk setiap operasi tulis.

use std::collections::HashMap;
use std::net::IpAddr;

use laravel::container::Inject;
use laravel::db;
use laravel::http::client::Client;
use laravel::http::{Json, Query, Redirect, Request, Response, StatusCode};
use laravel::inertia::{self, Inertia, ValidationErrors, props};
use laravel::routing::Params;
use laravel::time::{Timestamp, ToSpan as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::actions::applications::{
    AppAuthError, IssueCredentialInput, RegisterApplicationInput, issue_credential,
    register_application, revoke_credential, update_application_redirect_uris,
    update_application_status, update_credential_scopes,
};
use crate::actions::audit::{
    self, IntegrationLogFilter, RecordAuditEventInput, query_audit_events, query_integration_logs,
};
use crate::actions::connection_test::{self, ConnectionTestError};
use crate::actions::integrations_manage::{
    CreateIntegrationInput, FieldMappingInput, IntegrationManageError, ManageActor,
    StoreCredentialInput, UpdateIntegrationInput, UpsertEndpointInput, add_field_mapping,
    create_integration, delete_endpoint, delete_field_mapping, delete_integration,
    delete_value_lookup, get_integration_detail, preview_mappings, update_integration,
    upsert_endpoint, upsert_integration_credential, upsert_value_lookup,
};
use crate::actions::portal_auth::AuthenticatedPortalAdmin;
use crate::actions::sync::{self, SyncActionError, TriggerSyncInput};
use crate::actions::webhooks::{self, WebhookError};
use crate::crypto::CredentialBox;
use crate::http::problem::problem;
use crate::integrations::registry::AdapterRegistry;
use crate::models::audit_event::AuditEventFilter;
use crate::models::{
    adapter, application, application_credential, field_mapping, integration,
    integration_endpoint,
};

fn client_ip_addr(request: &Request) -> Option<IpAddr> {
    request
        .header("x-forwarded-for")
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<IpAddr>().ok())
        .or_else(|| Some(request.ip()))
}

fn wants_raw_json(request: &Request) -> bool {
    request.wants_json() && request.header("x-inertia").is_none()
}

fn portal_admin_from_request(request: &Request) -> Result<AuthenticatedPortalAdmin, Response> {
    if let Some(admin) = request.extension::<AuthenticatedPortalAdmin>() {
        return Ok(admin.clone());
    }
    let correlation_id = request.id().map(str::to_owned);
    if wants_raw_json(request) {
        Err(problem(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Unauthorized",
            "Sesi admin portal HUB diperlukan.",
            correlation_id.as_deref(),
        ))
    } else {
        Err(Response::new(
            Redirect::to("/masuk").with("error", "Silakan masuk ke portal HUB terlebih dahulu."),
        ))
    }
}

fn require_portal_role(
    request: &Request,
    allowed: &[&str],
) -> Result<AuthenticatedPortalAdmin, Response> {
    let admin = portal_admin_from_request(request)?;
    if admin.has_any_role(allowed) {
        return Ok(admin);
    }

    let correlation_id = request.id().map(str::to_owned);
    let msg = format!(
        "Peran {} tidak memiliki izin untuk melakukan perubahan ini.",
        admin.role
    );
    if wants_raw_json(request) {
        Err(problem(
            StatusCode::FORBIDDEN,
            "portal-role-denied",
            "Forbidden",
            msg,
            correlation_id.as_deref(),
        ))
    } else {
        Err(Response::new(Redirect::back().with("error", msg)))
    }
}

fn manage_actor(admin: &AuthenticatedPortalAdmin, request: &Request) -> ManageActor {
    ManageActor::HubAdmin {
        admin_id: admin.id,
        correlation_id: request.id().map(str::to_owned),
        ip: client_ip_addr(request),
    }
}

fn parse_body<T: serde::de::DeserializeOwned>(request: &Request) -> Option<T> {
    let bytes = request.content()?;
    let content_type = request
        .header("content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();

    if content_type.contains("application/x-www-form-urlencoded") {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut map = Map::new();
        for pair in text.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let key = crate::http::handlers::portal::auth::percent_decode(k);
                let val = crate::http::handlers::portal::auth::percent_decode(v);
                map.insert(key, Value::String(val));
            }
        }
        serde_json::from_value(Value::Object(map)).ok()
    } else {
        serde_json::from_slice::<T>(bytes).ok()
    }
}

fn inertia_error_redirect(
    inertia: Option<Inertia>,
    request: &Request,
    fallback_path: &str,
    field: &str,
    msg: &str,
    status_code: StatusCode,
    slug: &str,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    if wants_raw_json(request) {
        return problem(
            status_code,
            slug,
            status_code.canonical_reason().unwrap_or("Error"),
            msg,
            correlation_id.as_deref(),
        );
    }
    if let Some(inertia) = inertia {
        inertia.with_errors(ValidationErrors::new().with(field, msg));
    }
    // Hindari Redirect::back() ke URL aksi POST-only (mis. /pratinjau), yang bisa memicu 405 saat browser GET.
    Response::new(Redirect::to(fallback_path).with("error", msg))
}

fn portal_ok_redirect(
    request: &Request,
    fallback_path: &str,
    message: &str,
    json_data: Value,
) -> Response {
    if wants_raw_json(request) {
        return Response::new((StatusCode::OK, Json(json!({ "data": json_data }))));
    }
    // Gunakan redirect eksplisit ke halaman detail (bukan back()) agar aksi POST
    // tidak meninggalkan URL aksi (mis. /mapping) di history browser, yang bisa
    // menyebabkan GET berikutnya ke endpoint POST-only -> 405.
    Response::new(Redirect::to(fallback_path).with("status", message))
}

fn parse_date_start(raw: Option<&str>) -> Option<Timestamp> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 10 {
        format!("{trimmed}T00:00:00Z").parse::<Timestamp>().ok()
    } else {
        trimmed.parse::<Timestamp>().ok()
    }
}

fn parse_date_end(raw: Option<&str>) -> Option<Timestamp> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 10 {
        format!("{trimmed}T23:59:59Z").parse::<Timestamp>().ok()
    } else {
        trimmed.parse::<Timestamp>().ok()
    }
}

fn split_list_text(raw: &str) -> Vec<String> {
    raw.split(['\n', ',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn validate_redirect_uri(uri: &str) -> Result<(), String> {
    let trimmed = uri.trim();
    if trimmed.starts_with("https://") {
        return Ok(());
    }
    if trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://127.0.0.1")
    {
        return Ok(());
    }
    Err(format!(
        "redirect_uri `{trimmed}` wajib memakai skema https:// (kecuali localhost/127.0.0.1)."
    ))
}

#[derive(Debug, Clone, Serialize)]
struct PortalIntegrationSummaryRow {
    id: Uuid,
    application_id: Option<Uuid>,
    application_code: Option<String>,
    application_name: Option<String>,
    adapter_key: String,
    adapter_name: String,
    code: String,
    name: String,
    category: String,
    base_url: Option<String>,
    auth_type: String,
    status: String,
    timeout_ms: i32,
    config: Value,
    endpoint_count: i64,
    active_credential_count: i64,
    updated_at: String,
    created_at: String,
}

async fn load_portal_integration_rows(
    q: Option<&str>,
    status: Option<&str>,
    adapter_key: Option<&str>,
    limit: i64,
) -> laravel::Result<Vec<PortalIntegrationSummaryRow>> {
    load_portal_integration_rows_scoped(q, status, adapter_key, None, limit).await
}

async fn load_portal_integration_rows_scoped(
    q: Option<&str>,
    status: Option<&str>,
    adapter_key: Option<&str>,
    visible_application_id: Option<Uuid>,
    limit: i64,
) -> laravel::Result<Vec<PortalIntegrationSummaryRow>> {
    let q_pat = q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));
    let q_ref = q_pat.as_deref();
    let status_ref = status.map(str::trim).filter(|s| !s.is_empty());
    let adapter_ref = adapter_key.map(str::trim).filter(|s| !s.is_empty());
    let limit = limit.clamp(1, 200);

    let rows = db::query!(
        "SELECT
            i.id, i.application_id, a.code AS application_code, a.name AS application_name,
            i.adapter_key, ad.name AS adapter_name, i.code, i.name, i.category, i.base_url,
            i.auth_type, i.status, i.timeout_ms, i.config, i.updated_at, i.created_at,
            (SELECT COUNT(*)::bigint FROM integration_endpoints e WHERE e.integration_id = i.id) AS endpoint_count,
            (SELECT COUNT(*)::bigint FROM credentials c WHERE c.integration_id = i.id AND c.status = 'active') AS active_credential_count
         FROM integrations i
         INNER JOIN adapters ad ON ad.key = i.adapter_key
         LEFT JOIN applications a ON a.id = i.application_id
         WHERE (CAST({q_ref} AS text) IS NULL OR i.code ILIKE CAST({q_ref} AS text) OR i.name ILIKE CAST({q_ref} AS text))
           AND (CAST({status_ref} AS text) IS NULL OR i.status = CAST({status_ref} AS text))
           AND (CAST({adapter_ref} AS text) IS NULL OR i.adapter_key = CAST({adapter_ref} AS text))
           AND (CAST({visible_application_id} AS uuid) IS NULL OR i.application_id = CAST({visible_application_id} AS uuid) OR i.application_id IS NULL)
         ORDER BY i.updated_at DESC, i.code ASC
         LIMIT {limit}"
    )
    .select()
    .await?;

    rows.iter()
        .map(|row| {
            let updated_at: Timestamp = row.try_get("updated_at")?;
            let created_at: Timestamp = row.try_get("created_at")?;
            Ok(PortalIntegrationSummaryRow {
                id: row.try_get("id")?,
                application_id: row.try_get("application_id")?,
                application_code: row.try_get("application_code")?,
                application_name: row.try_get("application_name")?,
                adapter_key: row.try_get("adapter_key")?,
                adapter_name: row.try_get("adapter_name")?,
                code: row.try_get("code")?,
                name: row.try_get("name")?,
                category: row.try_get("category")?,
                base_url: row.try_get("base_url")?,
                auth_type: row.try_get("auth_type")?,
                status: row.try_get("status")?,
                timeout_ms: row.try_get("timeout_ms")?,
                config: row.try_get("config")?,
                endpoint_count: row.try_get("endpoint_count")?,
                active_credential_count: row.try_get("active_credential_count")?,
                updated_at: updated_at.to_string(),
                created_at: created_at.to_string(),
            })
        })
        .collect()
}

// ============================================================================
// 1. Dasbor Portal (/portal)
// ============================================================================

#[derive(Debug, Serialize)]
struct ExpiringCredentialItem {
    id: Uuid,
    integration_id: Uuid,
    integration_code: String,
    integration_name: String,
    slot: String,
    key_version: String,
    expires_at: String,
    days_remaining: i64,
}

#[derive(Debug, Serialize)]
struct RunningSyncJobItem {
    id: Uuid,
    integration_code: String,
    integration_name: String,
    endpoint_code: String,
    status: String,
    started_at: Option<String>,
    created_at: String,
    counts: Value,
}

#[laravel::query]
#[derive(Debug, Clone, Default)]
pub struct DashboardQuery {
    #[serde(default)]
    pub application: Option<String>,
}

/// `GET /portal` — Ringkasan operasional admin portal HUB (mendukung filter `?application=<code>`).
pub async fn dashboard(
    Query(query): Query<DashboardQuery>,
    request: Request,
) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let all_apps = application::list_all().await?;
    let selected_app = query
        .application
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|code| all_apps.iter().find(|a| a.code == code));
    let filter_app_id = selected_app.map(|a| a.id);
    let selected_application = selected_app.map(|a| a.code.clone());
    let application_options: Vec<Value> = all_apps
        .iter()
        .map(|a| json!({ "code": a.code, "name": a.name }))
        .collect();

    let integ_counts = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE status = 'active')::bigint AS active,
            COUNT(*) FILTER (WHERE status = 'testing')::bigint AS testing,
            COUNT(*) FILTER (WHERE status = 'draft')::bigint AS draft,
            COUNT(*) FILTER (WHERE status = 'disabled')::bigint AS disabled
         FROM integrations
         WHERE (CAST({filter_app_id} AS uuid) IS NULL OR application_id = CAST({filter_app_id} AS uuid) OR application_id IS NULL)"
    )
    .select_one()
    .await?
    .expect("COUNT integrations harus mengembalikan satu baris");

    let app_counts = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE status = 'active')::bigint AS active,
            COUNT(*) FILTER (WHERE status = 'suspended')::bigint AS suspended
         FROM applications
         WHERE (CAST({filter_app_id} AS uuid) IS NULL OR id = CAST({filter_app_id} AS uuid))"
    )
    .select_one()
    .await?
    .expect("COUNT applications harus mengembalikan satu baris");

    let sync_24h = db::query!(
        "SELECT
            COUNT(*)::bigint AS total,
            COUNT(*) FILTER (WHERE s.status = 'succeeded')::bigint AS succeeded,
            COUNT(*) FILTER (WHERE s.status = 'partial')::bigint AS partial,
            COUNT(*) FILTER (WHERE s.status = 'failed')::bigint AS failed,
            COUNT(*) FILTER (WHERE s.status = 'running')::bigint AS running,
            COUNT(*) FILTER (WHERE s.status = 'pending')::bigint AS pending
         FROM sync_jobs s
         INNER JOIN integrations i ON i.id = s.integration_id
         WHERE s.created_at >= now() - interval '24 hours'
           AND (
               CAST({filter_app_id} AS uuid) IS NULL
               OR i.application_id = CAST({filter_app_id} AS uuid)
               OR (i.application_id IS NULL AND (s.requested_by IS NULL OR s.requested_by = CAST({filter_app_id} AS uuid)))
           )"
    )
    .select_one()
    .await?
    .expect("COUNT sync_jobs 24h harus mengembalikan satu baris");

    let total_24h: i64 = sync_24h.try_get("total")?;
    let succeeded_24h: i64 = sync_24h.try_get("succeeded")?;
    let partial_24h: i64 = sync_24h.try_get("partial")?;
    let failed_24h: i64 = sync_24h.try_get("failed")?;
    let completed_24h = succeeded_24h + partial_24h + failed_24h;
    let success_rate_pct = if completed_24h > 0 {
        ((succeeded_24h + partial_24h) * 100) / completed_24h
    } else {
        100
    };

    let expiring_rows = db::query!(
        "SELECT
            c.id, c.integration_id, i.code AS integration_code, i.name AS integration_name,
            c.slot, c.key_version, c.expires_at,
            GREATEST(0, FLOOR(EXTRACT(EPOCH FROM (c.expires_at - now())) / 86400))::bigint AS days_remaining
         FROM credentials c
         INNER JOIN integrations i ON i.id = c.integration_id
         WHERE c.status = 'active'
           AND c.expires_at IS NOT NULL
           AND c.expires_at <= now() + interval '30 days'
           AND (CAST({filter_app_id} AS uuid) IS NULL OR i.application_id = CAST({filter_app_id} AS uuid) OR i.application_id IS NULL)
         ORDER BY c.expires_at ASC
         LIMIT 20"
    )
    .select()
    .await?;

    let mut expiring_credentials = Vec::with_capacity(expiring_rows.len());
    for row in expiring_rows {
        let exp: Timestamp = row.try_get("expires_at")?;
        expiring_credentials.push(ExpiringCredentialItem {
            id: row.try_get("id")?,
            integration_id: row.try_get("integration_id")?,
            integration_code: row.try_get("integration_code")?,
            integration_name: row.try_get("integration_name")?,
            slot: row.try_get("slot")?,
            key_version: row.try_get("key_version")?,
            expires_at: exp.to_string(),
            days_remaining: row.try_get("days_remaining")?,
        });
    }

    let running_rows = db::query!(
        "SELECT
            j.id, i.code AS integration_code, i.name AS integration_name,
            j.endpoint_code, j.status, j.started_at, j.created_at, j.counts
         FROM sync_jobs j
         INNER JOIN integrations i ON i.id = j.integration_id
         WHERE j.status IN ('running', 'pending')
           AND (
               CAST({filter_app_id} AS uuid) IS NULL
               OR i.application_id = CAST({filter_app_id} AS uuid)
               OR (i.application_id IS NULL AND (j.requested_by IS NULL OR j.requested_by = CAST({filter_app_id} AS uuid)))
           )
         ORDER BY j.created_at DESC
         LIMIT 15"
    )
    .select()
    .await?;

    let mut running_jobs = Vec::with_capacity(running_rows.len());
    for row in running_rows {
        let started: Option<Timestamp> = row.try_get("started_at")?;
        let created: Timestamp = row.try_get("created_at")?;
        running_jobs.push(RunningSyncJobItem {
            id: row.try_get("id")?,
            integration_code: row.try_get("integration_code")?,
            integration_name: row.try_get("integration_name")?,
            endpoint_code: row.try_get("endpoint_code")?,
            status: row.try_get("status")?,
            started_at: started.map(|ts| ts.to_string()),
            created_at: created.to_string(),
            counts: row.try_get("counts")?,
        });
    }

    let recent_integrations =
        load_portal_integration_rows_scoped(None, None, None, filter_app_id, 8).await?;
    let now_str = Timestamp::from(laravel::now()).to_string();

    let payload = json!({
        "integrations": {
            "total": integ_counts.try_get::<i64>("total")?,
            "active": integ_counts.try_get::<i64>("active")?,
            "testing": integ_counts.try_get::<i64>("testing")?,
            "draft": integ_counts.try_get::<i64>("draft")?,
            "disabled": integ_counts.try_get::<i64>("disabled")?,
        },
        "applications": {
            "total": app_counts.try_get::<i64>("total")?,
            "active": app_counts.try_get::<i64>("active")?,
            "suspended": app_counts.try_get::<i64>("suspended")?,
        },
        "sync_24h": {
            "total": total_24h,
            "succeeded": succeeded_24h,
            "partial": partial_24h,
            "failed": failed_24h,
            "running": sync_24h.try_get::<i64>("running")?,
            "pending": sync_24h.try_get::<i64>("pending")?,
            "success_rate_pct": success_rate_pct,
        },
        "expiring_credentials": expiring_credentials,
        "running_jobs": running_jobs,
        "recent_integrations": recent_integrations,
        "application_options": application_options,
        "selected_application": selected_application,
        "generated_at": now_str,
    });

    Ok(Response::new(inertia::render(
        "Portal/Dashboard",
        props! {
            dashboard => payload,
        },
    )))
}

// ============================================================================
// 2. Aplikasi Konsumen & Kredensial (/portal/aplikasi)
// ============================================================================

#[derive(Debug, Serialize)]
struct PortalApplicationItem {
    id: Uuid,
    code: String,
    name: String,
    owner_unit: String,
    description: Option<String>,
    status: String,
    redirect_uris: Vec<String>,
    integration_count: i64,
    credentials: Vec<application_credential::ApplicationCredentialRecord>,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Deserialize)]
struct CreateApplicationForm {
    #[serde(default)]
    code: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    owner_unit: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    redirect_uris_text: String,
    #[serde(default)]
    redirect_uris: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct IssueAppCredentialForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    scopes_text: String,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    expires_days: Option<Value>,
}

/// `GET /portal/aplikasi` — Daftar aplikasi konsumen dan kredensial mesinnya.
pub async fn applications_index(request: Request) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let apps = application::list_all().await?;
    let mut items = Vec::with_capacity(apps.len());
    for app in apps {
        let creds = application_credential::list_by_application_id(app.id).await?;
        let app_id = app.id;
        let count_row = db::query!(
            "SELECT COUNT(*)::bigint AS total FROM integrations WHERE application_id = {app_id}"
        )
        .select_one()
        .await?;
        let integration_count: i64 = count_row
            .map(|r| r.try_get("total"))
            .transpose()?
            .unwrap_or(0);

        items.push(PortalApplicationItem {
            id: app.id,
            code: app.code,
            name: app.name,
            owner_unit: app.owner_unit,
            description: app.description,
            status: app.status,
            redirect_uris: app.redirect_uris,
            integration_count,
            credentials: creds,
            created_at: app.created_at.to_string(),
            updated_at: app.updated_at.to_string(),
        });
    }

    Ok(Response::new(inertia::render(
        "Portal/Applications",
        props! {
            applications => items,
        },
    )))
}

/// `POST /portal/aplikasi` — Daftarkan aplikasi baru (`hub_admin` only).
pub async fn applications_store(inertia: Option<Inertia>, request: Request) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<CreateApplicationForm>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "code",
            "Payload pendaftaran aplikasi tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let uris = match payload.redirect_uris {
        Some(list) => list
            .into_iter()
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty())
            .collect(),
        None => split_list_text(&payload.redirect_uris_text),
    };

    for uri in &uris {
        if let Err(msg) = validate_redirect_uri(uri) {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "redirect_uris",
                &msg,
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation-error",
            );
        }
    }

    let created = match register_application(RegisterApplicationInput {
        code: payload.code.clone(),
        name: payload.name.clone(),
        owner_unit: payload.owner_unit.clone(),
        description: payload.description.clone(),
    })
    .await
    {
        Ok(app) => app,
        Err(AppAuthError::Validation(msg)) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "code",
                &msg,
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation-error",
            );
        }
        Err(_) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "code",
                "Gagal mendaftarkan aplikasi.",
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
            );
        }
    };

    let updated = if uris.is_empty() {
        created
    } else {
        match application::update_redirect_uris(created.id, &uris).await {
            Ok(Some(app)) => app,
            _ => created,
        }
    };

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "application.created".to_owned(),
        target_type: "application".to_owned(),
        target_id: updated.id.to_string(),
        changes: Some(json!({
            "code": updated.code,
            "name": updated.name,
            "owner_unit": updated.owner_unit,
            "redirect_uris": updated.redirect_uris,
        })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    portal_ok_redirect(
        &request,
        "/portal/aplikasi",
        "Aplikasi konsumen berhasil didaftarkan.",
        json!(updated),
    )
}

/// `POST /portal/aplikasi/{id}/kredensial` — Terbitkan kredensial baru (`client_secret` tampil sekali).
pub async fn applications_issue_credential(
    Params(app_id): Params<Uuid>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(app)) = application::find_by_id(app_id).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "name",
            "Aplikasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let Some(payload) = parse_body::<IssueAppCredentialForm>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "name",
            "Payload kredensial tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let scopes = match payload.scopes {
        Some(list) => list
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        None => split_list_text(&payload.scopes_text),
    };

    let expires_days = payload.expires_days.and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    });
    let expires_at = expires_days
        .filter(|d| *d > 0)
        .map(|d| Timestamp::from(laravel::now()) + d.days());

    let issued = match issue_credential(IssueCredentialInput {
        application_id: app.id,
        name: payload.name,
        scopes,
        expires_at,
    })
    .await
    {
        Ok(issued) => issued,
        Err(AppAuthError::Validation(msg)) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "name",
                &msg,
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation-error",
            );
        }
        Err(_) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "name",
                "Gagal menerbitkan kredensial aplikasi.",
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
            );
        }
    };

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "application_credential.issued".to_owned(),
        target_type: "application_credential".to_owned(),
        target_id: issued.credential.id.to_string(),
        changes: Some(json!({
            "application_code": app.code,
            "client_id": issued.credential.client_id,
            "scopes": issued.credential.scopes,
        })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    let flash_secret = json!({
        "application_code": app.code,
        "credential_name": issued.credential.name,
        "client_id": issued.credential.client_id,
        "client_secret": issued.client_secret,
    });

    if wants_raw_json(&request) {
        return Response::new((StatusCode::CREATED, Json(json!({ "data": flash_secret }))));
    }

    if let Some(inertia) = inertia {
        inertia.flash("issued_secret", flash_secret);
    }

    Response::new(
        Redirect::to("/portal/aplikasi")
            .with("status", "Kredensial aplikasi diterbitkan. Simpan client_secret sekarang."),
    )
}

/// `POST /portal/aplikasi/{id}/kredensial/{cred_id}/cabut` — Cabut kredensial & gugurkan JWT.
pub async fn applications_revoke_credential(
    Params((app_id, cred_id)): Params<(Uuid, Uuid)>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(cred_with_app)) = application_credential::find_with_application_by_id(cred_id).await
    else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "credential",
            "Kredensial tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    if cred_with_app.credential.application_id != app_id {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "credential",
            "Kredensial tidak ditemukan pada aplikasi ini.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    }

    let Ok(revoked) = revoke_credential(cred_id).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "credential",
            "Gagal mencabut kredensial aplikasi.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        );
    };

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "application_credential.revoked".to_owned(),
        target_type: "application_credential".to_owned(),
        target_id: revoked.id.to_string(),
        changes: Some(json!({
            "application_code": cred_with_app.application_code,
            "client_id": revoked.client_id,
            "token_version": revoked.token_version,
        })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    portal_ok_redirect(
        &request,
        "/portal/aplikasi",
        "Kredensial aplikasi dicabut dan seluruh token aktif langsung tidak berlaku.",
        json!(revoked),
    )
}

#[derive(Debug, Deserialize)]
struct UpdateApplicationStatusForm {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    redirect_uris_text: Option<String>,
    #[serde(default)]
    redirect_uris: Option<Vec<String>>,
}

/// `POST /portal/aplikasi/{id}/status` — Ubah status dan/atau `redirect_uris` aplikasi (`hub_admin` only).
pub async fn applications_update_status(
    Params(app_id): Params<Uuid>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(existing)) = application::find_by_id(app_id).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "status",
            "Aplikasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let Some(payload) = parse_body::<UpdateApplicationStatusForm>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "status",
            "Payload pembaruan aplikasi tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let mut updated = existing.clone();
    if let Some(status_raw) = payload.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match update_application_status(app_id, status_raw).await {
            Ok(app) => updated = app,
            Err(AppAuthError::Validation(msg)) => {
                return inertia_error_redirect(
                    inertia,
                    &request,
                    "/portal/aplikasi",
                    "status",
                    &msg,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation-error",
                );
            }
            Err(_) => {
                return inertia_error_redirect(
                    inertia,
                    &request,
                    "/portal/aplikasi",
                    "status",
                    "Gagal memperbarui status aplikasi.",
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal-error",
                );
            }
        }
    }

    let uris_opt = match payload.redirect_uris {
        Some(list) => Some(
            list.into_iter()
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty())
                .collect::<Vec<_>>(),
        ),
        None => payload
            .redirect_uris_text
            .as_deref()
            .map(split_list_text),
    };

    if let Some(uris) = uris_opt {
        match update_application_redirect_uris(app_id, uris).await {
            Ok(app) => updated = app,
            Err(AppAuthError::Validation(msg)) => {
                return inertia_error_redirect(
                    inertia,
                    &request,
                    "/portal/aplikasi",
                    "redirect_uris",
                    &msg,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation-error",
                );
            }
            Err(_) => {
                return inertia_error_redirect(
                    inertia,
                    &request,
                    "/portal/aplikasi",
                    "redirect_uris",
                    "Gagal memperbarui redirect_uris aplikasi.",
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal-error",
                );
            }
        }
    }

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "application.updated".to_owned(),
        target_type: "application".to_owned(),
        target_id: updated.id.to_string(),
        changes: Some(json!({
            "code": updated.code,
            "status": { "from": existing.status, "to": updated.status },
            "redirect_uris": updated.redirect_uris,
        })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    portal_ok_redirect(
        &request,
        "/portal/aplikasi",
        "Konfigurasi aplikasi berhasil diperbarui.",
        json!(updated),
    )
}

#[derive(Debug, Deserialize)]
struct UpdateCredentialScopesForm {
    #[serde(default)]
    scopes_text: String,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

/// `POST /portal/aplikasi/{id}/kredensial/{cred_id}/scope` — Perbarui daftar scope & naikkan `token_version` (`hub_admin` only).
pub async fn applications_update_credential_scopes(
    Params((app_id, cred_id)): Params<(Uuid, Uuid)>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(cred_with_app)) = application_credential::find_with_application_by_id(cred_id).await
    else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "scopes",
            "Kredensial tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    if cred_with_app.credential.application_id != app_id {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "scopes",
            "Kredensial tidak ditemukan pada aplikasi ini.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    }

    let Some(payload) = parse_body::<UpdateCredentialScopesForm>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/aplikasi",
            "scopes",
            "Payload scope kredensial tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let scopes = match payload.scopes {
        Some(list) => list
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        None => split_list_text(&payload.scopes_text),
    };

    let updated = match update_credential_scopes(cred_id, scopes).await {
        Ok(rec) => rec,
        Err(AppAuthError::Validation(msg)) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "scopes",
                &msg,
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation-error",
            );
        }
        Err(_) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/aplikasi",
                "scopes",
                "Gagal memperbarui scope kredensial.",
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
            );
        }
    };

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "application_credential.scopes_updated".to_owned(),
        target_type: "application_credential".to_owned(),
        target_id: updated.id.to_string(),
        changes: Some(json!({
            "application_code": cred_with_app.application_code,
            "client_id": updated.client_id,
            "scopes": { "from": cred_with_app.credential.scopes, "to": updated.scopes },
            "token_version": updated.token_version,
        })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    portal_ok_redirect(
        &request,
        "/portal/aplikasi",
        "Scope kredensial diperbarui dan versi token dinaikkan.",
        json!(updated),
    )
}

// ============================================================================
// 3. Integrasi, Schema Dinamis, Kredensial Write-Only & Mapping
// ============================================================================

#[laravel::query]
#[derive(Debug, Clone, Default)]
pub struct IntegrationListQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub adapter: Option<String>,
}

/// `GET /portal/integrasi` — Daftar integrasi & skema adapter untuk wizard dinamis T09.
pub async fn integrations_index(
    Query(query): Query<IntegrationListQuery>,
    request: Request,
) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let integrations = load_portal_integration_rows(
        query.q.as_deref(),
        query.status.as_deref(),
        query.adapter.as_deref(),
        100,
    )
    .await?;
    let adapters = adapter::list_all().await?;
    let apps = application::list_all().await?;
    let app_choices: Vec<Value> = apps
        .into_iter()
        .map(|a| json!({ "id": a.id, "code": a.code, "name": a.name }))
        .collect();

    Ok(Response::new(inertia::render(
        "Portal/Integrations",
        props! {
            integrations => integrations,
            adapters => adapters,
            applications => app_choices,
            filters => json!({
                "q": query.q.unwrap_or_default(),
                "status": query.status.unwrap_or_default(),
                "adapter": query.adapter.unwrap_or_default(),
            }),
        },
    )))
}

#[derive(Debug, Deserialize)]
struct PortalCreateIntegrationBody {
    #[serde(default)]
    application_id: Option<Uuid>,
    adapter_key: String,
    code: String,
    name: String,
    #[serde(default = "default_category")]
    category: String,
    #[serde(default)]
    base_url: Option<String>,
    auth_type: String,
    #[serde(default)]
    timeout_ms: Option<i32>,
    #[serde(default)]
    config: Value,
}

fn default_category() -> String {
    "directory".to_owned()
}

/// `POST /portal/integrasi` — Buat integrasi baru dari `config_schema`.
pub async fn integrations_store(inertia: Option<Inertia>, request: Request) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalCreateIntegrationBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Payload integrasi tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let actor = manage_actor(&admin, &request);
    let config = if payload.config.is_null() {
        json!({})
    } else {
        payload.config
    };

    match create_integration(
        actor,
        CreateIntegrationInput {
            application_id: payload.application_id,
            adapter_key: payload.adapter_key,
            code: payload.code,
            name: payload.name,
            category: payload.category,
            base_url: payload.base_url,
            auth_type: payload.auth_type,
            timeout_ms: payload.timeout_ms,
            retry_policy: None,
            config,
        },
    )
    .await
    {
        Ok(created) => {
            if wants_raw_json(&request) {
                return Response::new((StatusCode::CREATED, Json(json!({ "data": created }))));
            }
            Response::new(
                Redirect::to(format!("/portal/integrasi/{}", created.code))
                    .with("status", "Integrasi baru disimpan sebagai draf."),
            )
        }
        Err(IntegrationManageError::Validation(msg)) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            &msg,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
        Err(IntegrationManageError::Conflict(msg)) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            &msg,
            StatusCode::CONFLICT,
            "conflict",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            &err.to_string(),
            StatusCode::BAD_REQUEST,
            "manage-error",
        ),
    }
}

/// `GET /portal/integrasi/{code}` — Halaman detail integrasi, schema form, kredensial write-only, uji 4 tahap, dan mapping.
pub async fn integration_detail(
    Params(code): Params<String>,
    request: Request,
) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let detail = match get_integration_detail(None, &code).await {
        Ok(Some(d)) => d,
        Ok(None) => return Ok(Response::new(inertia::render("Error", props! { status => 404 }))),
        Err(err) => return Err(laravel::Error::msg(err.to_string())),
    };

    let Some(adapter_row) = adapter::find_by_key(&detail.integration.adapter_key).await? else {
        return Ok(Response::new(inertia::render("Error", props! { status => 404 })));
    };

    let mut endpoints = Vec::with_capacity(detail.endpoints.len());
    let mut mappings = Vec::new();
    for ep_sum in &detail.endpoints {
        endpoints.push(ep_sum.endpoint.clone());
        let mut ep_maps = field_mapping::list_by_endpoint(ep_sum.endpoint.id).await?;
        mappings.append(&mut ep_maps);
    }

    let app_info = match detail.integration.application_id {
        Some(app_id) => application::find_by_id(app_id).await?,
        None => None,
    };

    let integ_prop = PortalIntegrationSummaryRow {
        id: detail.integration.id,
        application_id: detail.integration.application_id,
        application_code: app_info.as_ref().map(|a| a.code.clone()),
        application_name: app_info.as_ref().map(|a| a.name.clone()),
        adapter_key: detail.integration.adapter_key.clone(),
        adapter_name: adapter_row.name.clone(),
        code: detail.integration.code.clone(),
        name: detail.integration.name.clone(),
        category: detail.integration.category.clone(),
        base_url: detail.integration.base_url.clone(),
        auth_type: detail.integration.auth_type.clone(),
        status: detail.integration.status.clone(),
        timeout_ms: detail.integration.timeout_ms,
        config: detail.integration.config.clone(),
        endpoint_count: i64::try_from(endpoints.len()).unwrap_or(0),
        active_credential_count: i64::try_from(
            detail
                .credentials
                .iter()
                .filter(|c| c.status == "active")
                .count(),
        )
        .unwrap_or(0),
        updated_at: detail.integration.updated_at.to_string(),
        created_at: detail.integration.created_at.to_string(),
    };

    Ok(Response::new(inertia::render(
        "Portal/IntegrationDetail",
        props! {
            integration => integ_prop,
            adapter => adapter_row,
            credentials => detail.credentials,
            endpoints => endpoints,
            mappings => mappings,
            lookups => detail.value_lookups,
        },
    )))
}

#[derive(Debug, Deserialize)]
struct PortalUpdateIntegrationBody {
    #[serde(default)]
    if_match: Option<String>,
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
    config: Option<Value>,
}

/// `PUT /portal/integrasi/{code}` — Perbarui konfigurasi integrasi dengan `If-Match`.
pub async fn integration_update(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalUpdateIntegrationBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "name",
            "Payload pembaruan integrasi tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    if matches!(payload.status.as_deref(), Some("active" | "disabled")) && !admin.has_role("hub_admin")
    {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "status",
            "Hanya hub_admin yang dapat mengaktifkan atau menonaktifkan integrasi.",
            StatusCode::FORBIDDEN,
            "portal-role-denied",
        );
    }

    let if_match = request
        .header("if-match")
        .map(str::to_owned)
        .or(payload.if_match);

    let actor = manage_actor(&admin, &request);
    match update_integration(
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
            retry_policy: None,
            config: payload.config,
        },
    )
    .await
    {
        Ok(updated) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Konfigurasi integrasi berhasil diperbarui.",
            json!(updated),
        ),
        Err(IntegrationManageError::Conflict(msg)) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "if_match",
            &msg,
            StatusCode::CONFLICT,
            "conflict",
        ),
        Err(IntegrationManageError::PreconditionRequired(msg)) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "if_match",
            &msg,
            StatusCode::PRECONDITION_REQUIRED,
            "precondition-required",
        ),
        Err(IntegrationManageError::ActivationBlocked(msg)) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "status",
            &msg,
            StatusCode::UNPROCESSABLE_ENTITY,
            "activation-blocked",
        ),
        Err(IntegrationManageError::Validation(msg)) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "config",
            &msg,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
        Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "config",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalStoreCredentialBody {
    slot: String,
    value: String,
    #[serde(default)]
    rotate: bool,
    #[serde(default)]
    expires_days: Option<Value>,
}

/// `POST /portal/integrasi/{code}/kredensial` — Simpan atau rotasi kredensial write-only (`hub_admin` only per PRD §3).
pub async fn integration_store_credential(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalStoreCredentialBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "value",
            "Payload kredensial tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "value",
            "Konfigurasi kunci enkripsi APP_KEY tidak valid.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "crypto-config-error",
        );
    };

    let expires_days = payload.expires_days.and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    });
    let expires_at = expires_days
        .filter(|d| *d > 0)
        .map(|d| Timestamp::from(laravel::now()) + d.days());

    let actor = manage_actor(&admin, &request);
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
        Ok(cred) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Kredensial berhasil disimpan dan dienkripsi (write-only).",
            json!(cred),
        ),
        Err(IntegrationManageError::Validation(msg)) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "value",
            &msg,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
        Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "slot",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "value",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

/// `POST /portal/integrasi/{code}/uji-koneksi` — Uji koneksi 4 tahap (`DNS -> TLS -> Auth -> Sample`).
pub async fn integration_test_connection(
    Params(code): Params<String>,
    registry: Inject<AdapterRegistry>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(integ)) = integration::find_by_code(&code).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "connection_test",
            "Konfigurasi kunci enkripsi tidak valid.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "crypto-config-error",
        );
    };

    let correlation_id = request.id().map(str::to_owned);
    match connection_test::test_integration_connection(
        integ.id,
        &registry,
        &crypto_box,
        correlation_id.clone(),
    )
    .await
    {
        Ok(outcome) => {
            let _ = audit::record_audit_event(RecordAuditEventInput {
                actor_type: "hub_admin".to_owned(),
                actor_id: Some(admin.id.to_string()),
                action: "integration.connection_tested".to_owned(),
                target_type: "integration".to_owned(),
                target_id: integ.id.to_string(),
                changes: Some(json!({
                    "integration_code": integ.code,
                    "ok": outcome.ok,
                    "status": outcome.status,
                })),
                ip: client_ip_addr(&request),
                correlation_id,
            })
            .await;

            let result_json = json!({
                "ok": outcome.ok,
                "integration_status": outcome.status,
                "tested_at": Timestamp::from(laravel::now()).to_string(),
                "stages": outcome.stages,
            });

            if wants_raw_json(&request) {
                return Response::new((StatusCode::OK, Json(json!({ "data": result_json }))));
            }

            if let Some(inertia) = inertia {
                inertia.flash("connection_test", result_json);
            }

            let flash_key = if outcome.ok { "status" } else { "warning" };
            let flash_msg = if outcome.ok {
                "Uji koneksi 4 tahap berhasil seluruhnya."
            } else {
                "Uji koneksi selesai dengan tahap gagal. Periksa rincian tahap."
            };

            Response::new(
                Redirect::to(format!("/portal/integrasi/{code}")).with(flash_key, flash_msg),
            )
        }
        Err(ConnectionTestError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "connection_test",
            &err.to_string(),
            StatusCode::BAD_REQUEST,
            "connection-test-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalUpsertEndpointBody {
    code: String,
    method: String,
    path: String,
    direction: String,
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    pagination_json: Option<String>,
    #[serde(default)]
    pagination: Option<Value>,
}

/// `POST /portal/integrasi/{code}/endpoint` — Tambah atau perbarui endpoint integrasi.
pub async fn integration_upsert_endpoint(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalUpsertEndpointBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "code",
            "Payload endpoint tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let pagination = match payload.pagination {
        Some(v) => Some(v),
        None => payload
            .pagination_json
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
    };

    let actor = manage_actor(&admin, &request);
    match upsert_endpoint(
        actor,
        &code,
        UpsertEndpointInput {
            code: payload.code,
            method: payload.method,
            path: payload.path,
            direction: payload.direction,
            resource: payload.resource,
            pagination,
            request_schema: None,
            response_schema: None,
        },
    )
    .await
    {
        Ok(ep) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Endpoint integrasi berhasil disimpan.",
            json!(ep),
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "endpoint",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalAddMappingBody {
    endpoint_id: Uuid,
    source_path: String,
    target_path: String,
    #[serde(default)]
    transform: Option<String>,
    #[serde(default)]
    is_required: bool,
    #[serde(default)]
    default_value: Option<String>,
}

/// `POST /portal/integrasi/{code}/mapping` — Tambah `field_mappings` pada endpoint.
pub async fn integration_add_mapping(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalAddMappingBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "source_path",
            "Payload field mapping tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let Ok(Some(integ)) = integration::find_by_code(&code).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let endpoints = integration_endpoint::list_by_integration(integ.id)
        .await
        .unwrap_or_default();
    let Some(endpoint) = endpoints.into_iter().find(|ep| ep.id == payload.endpoint_id) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "endpoint_id",
            "Endpoint tidak ditemukan pada integrasi ini.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let actor = manage_actor(&admin, &request);
    match add_field_mapping(
        actor,
        &code,
        &endpoint.code,
        FieldMappingInput {
            source_path: payload.source_path,
            target_path: payload.target_path,
            transform: payload.transform,
            is_required: payload.is_required,
            default_value: payload.default_value,
        },
    )
    .await
    {
        Ok(created) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Field mapping berhasil ditambahkan.",
            json!(created),
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "source_path",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalUpsertLookupBody {
    name: String,
    #[serde(default)]
    mapping_json: Option<String>,
    #[serde(default)]
    mapping: Option<Value>,
}

/// `POST /portal/integrasi/{code}/lookup` — Simpan `value_lookups`.
pub async fn integration_upsert_lookup(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalUpsertLookupBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "name",
            "Payload value lookup tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let mapping = match payload.mapping {
        Some(v) => v,
        None => match payload
            .mapping_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        {
            Some(v) => v,
            None => {
                return inertia_error_redirect(
                    inertia,
                    &request,
                    &format!("/portal/integrasi/{code}"),
                    "mapping",
                    "JSON tabel lookup tidak valid.",
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation-error",
                );
            }
        },
    };

    let actor = manage_actor(&admin, &request);
    match upsert_value_lookup(actor, &code, &payload.name, mapping).await {
        Ok(saved) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Value lookup berhasil disimpan.",
            json!(saved),
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "name",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalPreviewMappingBody {
    endpoint_code: String,
    #[serde(default)]
    samples_json: Option<String>,
    #[serde(default)]
    samples: Option<Vec<Value>>,
    #[serde(default)]
    params_json: Option<String>,
    #[serde(default)]
    params: Option<Value>,
}

/// `GET /portal/integrasi/{code}/pratinjau` — fallback aman saat browser menavigasi ke URL pratinjau.
pub async fn integration_preview_redirect(Params(code): Params<String>, request: Request) -> Response {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"]) {
        return resp;
    }
    Response::new(Redirect::to(format!("/portal/integrasi/{code}")))
}

/// `POST /portal/integrasi/{code}/pratinjau` — Pratinjau maks 5 baris mapping teredaksi.
pub async fn integration_preview_mapping(
    Params(code): Params<String>,
    registry: Inject<AdapterRegistry>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return resp;
    }

    let Some(payload) = parse_body::<PortalPreviewMappingBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "samples",
            "Payload pratinjau tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let samples = match payload.samples {
        Some(list) => Some(list),
        None => payload
            .samples_json
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()),
    };

    let params = match payload.params {
        Some(v) => Some(v),
        None => payload
            .params_json
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "samples",
            "Konfigurasi kunci enkripsi tidak valid.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "crypto-config-error",
        );
    };

    match preview_mappings(
        None,
        &code,
        &payload.endpoint_code,
        samples,
        params,
        &registry,
        &crypto_box,
        Client::new(),
    )
    .await
    {
        Ok(result) => {
            if wants_raw_json(&request) {
                return Response::new((StatusCode::OK, Json(json!({ "data": result }))));
            }

            // Render langsung (tanpa flash session) agar payload preview tidak membengkakkan cookie session.
            let detail = match get_integration_detail(None, &code).await {
                Ok(Some(d)) => d,
                Ok(None) => return Response::new(inertia::render("Error", props! { status => 404 })),
                Err(err) => {
                    return inertia_error_redirect(
                        inertia,
                        &request,
                        &format!("/portal/integrasi/{code}"),
                        "samples",
                        &err.to_string(),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "preview-error",
                    );
                }
            };
            let Some(adapter_row) = (match adapter::find_by_key(&detail.integration.adapter_key).await {
                Ok(v) => v,
                Err(err) => {
                    return inertia_error_redirect(
                        inertia,
                        &request,
                        &format!("/portal/integrasi/{code}"),
                        "samples",
                        &err.to_string(),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "preview-error",
                    );
                }
            }) else {
                return Response::new(inertia::render("Error", props! { status => 404 }));
            };

            let mut endpoints = Vec::with_capacity(detail.endpoints.len());
            let mut mappings = Vec::new();
            for ep_sum in &detail.endpoints {
                endpoints.push(ep_sum.endpoint.clone());
                match field_mapping::list_by_endpoint(ep_sum.endpoint.id).await {
                    Ok(mut ep_maps) => mappings.append(&mut ep_maps),
                    Err(err) => {
                        return inertia_error_redirect(
                            inertia,
                            &request,
                            &format!("/portal/integrasi/{code}"),
                            "samples",
                            &err.to_string(),
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "preview-error",
                        );
                    }
                }
            }
            let app_info = match detail.integration.application_id {
                Some(app_id) => match application::find_by_id(app_id).await {
                    Ok(v) => v,
                    Err(err) => {
                        return inertia_error_redirect(
                            inertia,
                            &request,
                            &format!("/portal/integrasi/{code}"),
                            "samples",
                            &err.to_string(),
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "preview-error",
                        );
                    }
                },
                None => None,
            };
            let integ_prop = PortalIntegrationSummaryRow {
                id: detail.integration.id,
                application_id: detail.integration.application_id,
                application_code: app_info.as_ref().map(|a| a.code.clone()),
                application_name: app_info.as_ref().map(|a| a.name.clone()),
                adapter_key: detail.integration.adapter_key.clone(),
                adapter_name: adapter_row.name.clone(),
                code: detail.integration.code.clone(),
                name: detail.integration.name.clone(),
                category: detail.integration.category.clone(),
                base_url: detail.integration.base_url.clone(),
                auth_type: detail.integration.auth_type.clone(),
                status: detail.integration.status.clone(),
                timeout_ms: detail.integration.timeout_ms,
                config: detail.integration.config.clone(),
                endpoint_count: i64::try_from(endpoints.len()).unwrap_or(0),
                active_credential_count: i64::try_from(
                    detail.credentials.iter().filter(|c| c.status == "active").count(),
                )
                .unwrap_or(0),
                updated_at: detail.integration.updated_at.to_string(),
                created_at: detail.integration.created_at.to_string(),
            };

            Response::new(
                inertia::render(
                    "Portal/IntegrationDetail",
                    props! {
                        integration => integ_prop,
                        adapter => adapter_row,
                        credentials => detail.credentials,
                        endpoints => endpoints,
                        mappings => mappings,
                        lookups => detail.value_lookups,
                        preview_rows => result.rows,
                        preview_source_samples => result.source_samples,
                        preview_recommended_mappings => result.recommended_mappings,
                    },
                )
                .with("status", "Pratinjau/fetch sumber berhasil (maks 5 baris)."),
            )
        }
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "samples",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "preview-error",
        ),
    }
}

/// `DELETE /portal/integrasi/{code}` — Hapus integrasi (`hub_admin` only).
pub async fn integration_destroy(
    Params(code): Params<String>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let actor = manage_actor(&admin, &request);
    match delete_integration(actor, &code).await {
        Ok(()) => {
            if wants_raw_json(&request) {
                return Response::new((StatusCode::OK, Json(json!({ "deleted": true }))));
            }
            Response::new(
                Redirect::to("/portal/integrasi").with("status", "Integrasi berhasil dihapus."),
            )
        }
        Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/integrasi",
            "code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "code",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

/// `DELETE /portal/integrasi/{code}/endpoint/{endpoint_code}` — Hapus endpoint integrasi.
pub async fn integration_delete_endpoint(
    Params((code, endpoint_code)): Params<(String, String)>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let actor = manage_actor(&admin, &request);
    match delete_endpoint(actor, &code, &endpoint_code).await {
        Ok(true) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Endpoint integrasi berhasil dihapus.",
            json!({ "deleted": true }),
        ),
        Ok(false) | Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "endpoint",
            "Integrasi atau endpoint tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "endpoint",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

/// `DELETE /portal/integrasi/{code}/endpoint/{endpoint_code}/mapping/{mapping_id}` — Hapus pemetaan field.
pub async fn integration_delete_mapping(
    Params((code, endpoint_code, mapping_id)): Params<(String, String, Uuid)>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let actor = manage_actor(&admin, &request);
    match delete_field_mapping(actor, &code, &endpoint_code, mapping_id).await {
        Ok(true) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Pemetaan field berhasil dihapus.",
            json!({ "deleted": true }),
        ),
        Ok(false) | Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "mapping",
            "Integrasi, endpoint, atau field mapping tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "mapping",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

/// `DELETE /portal/integrasi/{code}/lookup/{name}` — Hapus tabel value lookup.
pub async fn integration_delete_lookup(
    Params((code, name)): Params<(String, String)>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let actor = manage_actor(&admin, &request);
    match delete_value_lookup(actor, &code, &name).await {
        Ok(true) => portal_ok_redirect(
            &request,
            &format!("/portal/integrasi/{code}"),
            "Tabel value lookup berhasil dihapus.",
            json!({ "deleted": true }),
        ),
        Ok(false) | Err(IntegrationManageError::NotFound) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "lookup",
            "Integrasi atau tabel value lookup tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            &format!("/portal/integrasi/{code}"),
            "lookup",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

// ============================================================================
// 4. Riwayat Sinkronisasi (/portal/sinkronisasi)
// ============================================================================

#[laravel::query]
#[derive(Debug, Clone, Default)]
pub struct SyncHistoryQuery {
    #[serde(default)]
    pub integration: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
}

#[derive(Debug, Serialize)]
struct PortalSyncJobItem {
    id: Uuid,
    integration_id: Uuid,
    integration_code: String,
    integration_name: String,
    endpoint_code: String,
    direction: String,
    status: String,
    priority: i32,
    attempt: i32,
    counts: Value,
    error_code: Option<String>,
    error_message: Option<String>,
    started_at: Option<String>,
    finished_at: Option<String>,
    created_at: String,
}

/// `GET /portal/sinkronisasi` — Riwayat sinkronisasi dengan filter integrasi, status, rentang tanggal.
pub async fn sync_history(
    Query(query): Query<SyncHistoryQuery>,
    request: Request,
) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let page = query.page.unwrap_or(1).max(1);
    let per_page: u32 = 20;
    let limit = i64::from(per_page);
    let offset = i64::from(page - 1) * limit;

    let integ_filter = query
        .integration
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status_filter = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let from_str = parse_date_start(query.from.as_deref()).map(|t| t.to_string());
    let from_ref = from_str.as_deref();
    let to_str = parse_date_end(query.to.as_deref()).map(|t| t.to_string());
    let to_ref = to_str.as_deref();

    let total_row = db::query!(
        "SELECT COUNT(*)::bigint AS total
         FROM sync_jobs j
         INNER JOIN integrations i ON i.id = j.integration_id
         WHERE (CAST({integ_filter} AS text) IS NULL OR i.code = CAST({integ_filter} AS text))
           AND (CAST({status_filter} AS text) IS NULL OR j.status = CAST({status_filter} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR j.created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR j.created_at <= CAST({to_ref} AS timestamptz))"
    )
    .select_one()
    .await?
    .expect("COUNT sync_jobs harus mengembalikan satu baris");

    let total: i64 = total_row.try_get("total")?;
    let total_u64 = u64::try_from(total).unwrap_or(0);
    let pages = u32::try_from(total_u64.div_ceil(u64::from(per_page)).max(1)).unwrap_or(1);

    let rows = db::query!(
        "SELECT
            j.id, j.integration_id, i.code AS integration_code, i.name AS integration_name,
            j.endpoint_code, j.direction, j.status, j.priority, j.attempt, j.counts,
            j.error_code, j.error_message, j.started_at, j.finished_at, j.created_at
         FROM sync_jobs j
         INNER JOIN integrations i ON i.id = j.integration_id
         WHERE (CAST({integ_filter} AS text) IS NULL OR i.code = CAST({integ_filter} AS text))
           AND (CAST({status_filter} AS text) IS NULL OR j.status = CAST({status_filter} AS text))
           AND (CAST({from_ref} AS timestamptz) IS NULL OR j.created_at >= CAST({from_ref} AS timestamptz))
           AND (CAST({to_ref} AS timestamptz) IS NULL OR j.created_at <= CAST({to_ref} AS timestamptz))
         ORDER BY j.created_at DESC, j.id DESC
         LIMIT {limit} OFFSET {offset}"
    )
    .select()
    .await?;

    let mut jobs = Vec::with_capacity(rows.len());
    for row in rows {
        let started: Option<Timestamp> = row.try_get("started_at")?;
        let finished: Option<Timestamp> = row.try_get("finished_at")?;
        let created: Timestamp = row.try_get("created_at")?;
        jobs.push(PortalSyncJobItem {
            id: row.try_get("id")?,
            integration_id: row.try_get("integration_id")?,
            integration_code: row.try_get("integration_code")?,
            integration_name: row.try_get("integration_name")?,
            endpoint_code: row.try_get("endpoint_code")?,
            direction: row.try_get("direction")?,
            status: row.try_get("status")?,
            priority: row.try_get("priority")?,
            attempt: row.try_get("attempt")?,
            counts: row.try_get("counts")?,
            error_code: row.try_get("error_code")?,
            error_message: row.try_get("error_message")?,
            started_at: started.map(|t| t.to_string()),
            finished_at: finished.map(|t| t.to_string()),
            created_at: created.to_string(),
        });
    }

    let integrations = load_portal_integration_rows(None, None, None, 100).await?;
    let integ_choices: Vec<Value> = integrations
        .into_iter()
        .map(|i| json!({ "id": i.id, "code": i.code, "name": i.name }))
        .collect();

    Ok(Response::new(inertia::render(
        "Portal/SyncHistory",
        props! {
            jobs => jobs,
            pagination => json!({
                "page": page,
                "per_page": per_page,
                "total": total_u64,
                "pages": pages,
            }),
            integrations => integ_choices,
            filters => json!({
                "integration": query.integration.unwrap_or_default(),
                "status": query.status.unwrap_or_default(),
                "from": query.from.unwrap_or_default(),
                "to": query.to.unwrap_or_default(),
            }),
        },
    )))
}

#[derive(Debug, Deserialize)]
struct PortalTriggerSyncBody {
    integration_code: String,
    endpoint_code: String,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    params_json: Option<String>,
    #[serde(default)]
    params: Option<Value>,
}

/// `POST /portal/sinkronisasi/picu` — Picu sync manual (`hub_admin` / `hub_operator`).
pub async fn sync_trigger(inertia: Option<Inertia>, request: Request) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalTriggerSyncBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "integration_code",
            "Payload pemicu sinkronisasi tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let Ok(Some(integ)) = integration::find_by_code(payload.integration_code.trim()).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "integration_code",
            "Integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let params = match payload.params {
        Some(v) => v,
        None => payload
            .params_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or_else(|| json!({})),
    };

    let correlation_id = request.id().map(str::to_owned);
    match sync::enqueue_sync_job(TriggerSyncInput {
        integration_id: integ.id,
        endpoint_code: payload.endpoint_code.trim().to_owned(),
        requested_by: None,
        idempotency_key: payload.idempotency_key,
        params,
        priority: 0,
        correlation_id: correlation_id.clone(),
    })
    .await
    {
        Ok((job, created)) => {
            let _ = audit::record_audit_event(RecordAuditEventInput {
                actor_type: "hub_admin".to_owned(),
                actor_id: Some(admin.id.to_string()),
                action: "sync_job.triggered".to_owned(),
                target_type: "sync_job".to_owned(),
                target_id: job.id.to_string(),
                changes: Some(json!({
                    "integration_code": integ.code,
                    "endpoint_code": job.endpoint_code,
                    "created": created,
                })),
                ip: client_ip_addr(&request),
                correlation_id,
            })
            .await;

            portal_ok_redirect(
                &request,
                "/portal/sinkronisasi",
                "Pekerjaan sinkronisasi berhasil diantrekan.",
                json!(job),
            )
        }
        Err(SyncActionError::EndpointNotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "endpoint_code",
            "Endpoint integrasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "endpoint_code",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "sync-error",
        ),
    }
}

/// `POST /portal/sinkronisasi/{id}/ulang` — Jalankan ulang job gagal (`hub_admin` / `hub_operator`).
pub async fn sync_retry(
    Params(job_id): Params<Uuid>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let correlation_id = request.id().map(str::to_owned);
    match sync::resume_sync_job(job_id, correlation_id.clone()).await {
        Ok(job) => {
            let _ = audit::record_audit_event(RecordAuditEventInput {
                actor_type: "hub_admin".to_owned(),
                actor_id: Some(admin.id.to_string()),
                action: "sync_job.retried".to_owned(),
                target_type: "sync_job".to_owned(),
                target_id: job.id.to_string(),
                changes: Some(json!({
                    "endpoint_code": job.endpoint_code,
                    "status": job.status,
                })),
                ip: client_ip_addr(&request),
                correlation_id,
            })
            .await;

            portal_ok_redirect(
                &request,
                "/portal/sinkronisasi",
                "Job sinkronisasi dikirim ulang ke antrean.",
                json!(job),
            )
        }
        Err(SyncActionError::JobNotFound) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "job",
            "Job sinkronisasi tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/sinkronisasi",
            "job",
            &err.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "sync-error",
        ),
    }
}

// ============================================================================
// 5. Webhook (/portal/webhook)
// ============================================================================

#[derive(Debug, Serialize)]
struct PortalWebhookSubItem {
    id: Uuid,
    application_id: Uuid,
    application_code: String,
    application_name: String,
    event: String,
    target_url: String,
    active: bool,
    created_at: String,
}

#[derive(Debug, Serialize)]
struct PortalWebhookDelItem {
    id: Uuid,
    subscription_id: Uuid,
    event: String,
    status: String,
    attempts: i32,
    response_code: Option<i32>,
    next_attempt_at: Option<String>,
    delivered_at: Option<String>,
    created_at: String,
}

/// `GET /portal/webhook` — Langganan & riwayat pengiriman webhook.
pub async fn webhooks_index(request: Request) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let sub_rows = db::query!(
        "SELECT
            w.id, w.application_id, a.code AS application_code, a.name AS application_name,
            w.event, w.target_url, w.active, w.created_at
         FROM webhook_subscriptions w
         INNER JOIN applications a ON a.id = w.application_id
         ORDER BY w.created_at DESC"
    )
    .select()
    .await?;

    let mut subscriptions = Vec::with_capacity(sub_rows.len());
    for row in sub_rows {
        let created: Timestamp = row.try_get("created_at")?;
        subscriptions.push(PortalWebhookSubItem {
            id: row.try_get("id")?,
            application_id: row.try_get("application_id")?,
            application_code: row.try_get("application_code")?,
            application_name: row.try_get("application_name")?,
            event: row.try_get("event")?,
            target_url: row.try_get("target_url")?,
            active: row.try_get("active")?,
            created_at: created.to_string(),
        });
    }

    let del_rows = db::query!(
        "SELECT id, subscription_id, event, status, attempts, response_code, next_attempt_at, delivered_at, created_at
         FROM webhook_deliveries
         ORDER BY created_at DESC
         LIMIT 50"
    )
    .select()
    .await?;

    let mut deliveries = Vec::with_capacity(del_rows.len());
    for row in del_rows {
        let next: Option<Timestamp> = row.try_get("next_attempt_at")?;
        let delivered: Option<Timestamp> = row.try_get("delivered_at")?;
        let created: Timestamp = row.try_get("created_at")?;
        deliveries.push(PortalWebhookDelItem {
            id: row.try_get("id")?,
            subscription_id: row.try_get("subscription_id")?,
            event: row.try_get("event")?,
            status: row.try_get("status")?,
            attempts: row.try_get("attempts")?,
            response_code: row.try_get("response_code")?,
            next_attempt_at: next.map(|t| t.to_string()),
            delivered_at: delivered.map(|t| t.to_string()),
            created_at: created.to_string(),
        });
    }

    let apps = application::list_all().await?;
    let app_choices: Vec<Value> = apps
        .into_iter()
        .map(|a| json!({ "id": a.id, "code": a.code, "name": a.name }))
        .collect();

    Ok(Response::new(inertia::render(
        "Portal/Webhooks",
        props! {
            subscriptions => subscriptions,
            deliveries => deliveries,
            applications => app_choices,
        },
    )))
}

#[derive(Debug, Deserialize)]
struct PortalCreateWebhookBody {
    application_id: Uuid,
    event: String,
    target_url: String,
    secret: String,
}

/// `POST /portal/webhook` — Tambah langganan webhook.
pub async fn webhooks_store(inertia: Option<Inertia>, request: Request) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalCreateWebhookBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "target_url",
            "Payload langganan webhook tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "secret",
            "Konfigurasi enkripsi APP_KEY tidak valid.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "crypto-config-error",
        );
    };

    match webhooks::create_subscription(
        payload.application_id,
        &payload.event,
        &payload.target_url,
        &payload.secret,
        true,
        &crypto_box,
    )
    .await
    {
        Ok(sub) => {
            let _ = audit::record_audit_event(RecordAuditEventInput {
                actor_type: "hub_admin".to_owned(),
                actor_id: Some(admin.id.to_string()),
                action: "webhook_subscription.created".to_owned(),
                target_type: "webhook_subscription".to_owned(),
                target_id: sub.id.to_string(),
                changes: Some(json!({
                    "application_id": sub.application_id,
                    "event": sub.event,
                    "target_url": sub.target_url,
                })),
                ip: client_ip_addr(&request),
                correlation_id: request.id().map(str::to_owned),
            })
            .await;

            portal_ok_redirect(
                &request,
                "/portal/webhook",
                "Langganan webhook berhasil ditambahkan.",
                json!(sub),
            )
        }
        Err(WebhookError::Validation(msg)) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "target_url",
            &msg,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation-error",
        ),
        Err(WebhookError::Conflict(msg)) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "target_url",
            &msg,
            StatusCode::CONFLICT,
            "conflict",
        ),
        Err(err) => inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "target_url",
            &err.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalToggleWebhookBody {
    active: bool,
}

/// `POST /portal/webhook/{id}/toggle` — Aktifkan/nonaktifkan langganan webhook.
pub async fn webhooks_toggle(
    Params(id): Params<Uuid>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin", "hub_operator"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Some(payload) = parse_body::<PortalToggleWebhookBody>(&request) else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "active",
            "Payload toggle webhook tidak valid.",
            StatusCode::BAD_REQUEST,
            "invalid-request",
        );
    };

    let row = match db::query!(
        "SELECT application_id FROM webhook_subscriptions WHERE id = {id}"
    )
    .select_one()
    .await
    {
        Ok(Some(r)) => r,
        Ok(None) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/webhook",
                "webhook",
                "Langganan webhook tidak ditemukan.",
                StatusCode::NOT_FOUND,
                "not-found",
            );
        }
        Err(err) => {
            return inertia_error_redirect(
                inertia,
                &request,
                "/portal/webhook",
                "webhook",
                &err.to_string(),
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
            );
        }
    };

    let app_id: Uuid = row.try_get("application_id").unwrap_or_default();
    let Ok(crypto_box) = CredentialBox::from_config() else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "webhook",
            "Konfigurasi enkripsi tidak valid.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "crypto-config-error",
        );
    };

    match webhooks::update_subscription(
        app_id,
        id,
        None,
        None,
        None,
        Some(payload.active),
        &crypto_box,
    )
    .await
    {
        Ok(Some(updated)) => {
            let _ = audit::record_audit_event(RecordAuditEventInput {
                actor_type: "hub_admin".to_owned(),
                actor_id: Some(admin.id.to_string()),
                action: "webhook_subscription.toggled".to_owned(),
                target_type: "webhook_subscription".to_owned(),
                target_id: updated.id.to_string(),
                changes: Some(json!({ "active": updated.active })),
                ip: client_ip_addr(&request),
                correlation_id: request.id().map(str::to_owned),
            })
            .await;

            portal_ok_redirect(
                &request,
                "/portal/webhook",
                "Status langganan webhook diperbarui.",
                json!(updated),
            )
        }
        _ => inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "webhook",
            "Gagal memperbarui langganan webhook.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        ),
    }
}

/// `DELETE /portal/webhook/{id}` — Hapus langganan webhook (`hub_admin` only).
pub async fn webhooks_destroy(
    Params(id): Params<Uuid>,
    inertia: Option<Inertia>,
    request: Request,
) -> Response {
    let admin = match require_portal_role(&request, &["hub_admin"]) {
        Ok(admin) => admin,
        Err(resp) => return resp,
    };

    let Ok(Some(row)) = db::query!(
        "SELECT application_id, event, target_url FROM webhook_subscriptions WHERE id = {id}"
    )
    .select_one()
    .await
    else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "webhook",
            "Langganan webhook tidak ditemukan.",
            StatusCode::NOT_FOUND,
            "not-found",
        );
    };

    let app_id: Uuid = row.try_get("application_id").unwrap_or_default();
    let event: String = row.try_get("event").unwrap_or_default();

    let Ok(true) = webhooks::delete_subscription(app_id, id).await else {
        return inertia_error_redirect(
            inertia,
            &request,
            "/portal/webhook",
            "webhook",
            "Gagal menghapus langganan webhook.",
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
        );
    };

    let _ = audit::record_audit_event(RecordAuditEventInput {
        actor_type: "hub_admin".to_owned(),
        actor_id: Some(admin.id.to_string()),
        action: "webhook_subscription.deleted".to_owned(),
        target_type: "webhook_subscription".to_owned(),
        target_id: id.to_string(),
        changes: Some(json!({ "event": event })),
        ip: client_ip_addr(&request),
        correlation_id: request.id().map(str::to_owned),
    })
    .await;

    portal_ok_redirect(
        &request,
        "/portal/webhook",
        "Langganan webhook dihapus.",
        json!({ "deleted": true, "id": id }),
    )
}

// ============================================================================
// 6. Log Integrasi & Jejak Audit (/portal/log, /portal/audit)
// ============================================================================

#[laravel::query]
#[derive(Debug, Clone, Default)]
pub struct LogQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub integration: Option<String>,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
}

/// `GET /portal/log` — Log integrasi terpaginasi dengan metadata teredaksi.
pub async fn logs_index(Query(query): Query<LogQuery>, request: Request) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let integrations = load_portal_integration_rows(None, None, None, 100).await?;
    let mut code_by_id = HashMap::new();
    let mut id_by_code = HashMap::new();
    let mut integ_choices = Vec::with_capacity(integrations.len());
    for item in &integrations {
        code_by_id.insert(item.id, item.code.clone());
        id_by_code.insert(item.code.clone(), item.id);
        integ_choices.push(json!({ "id": item.id, "code": item.code, "name": item.name }));
    }

    let integration_id = query
        .integration
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|code| id_by_code.get(code).copied());

    let page_res = query_integration_logs(IntegrationLogFilter {
        integration_id,
        application_id: None,
        phase: query.phase.clone(),
        status: None,
        correlation_id: query.q.clone(),
        from: parse_date_start(query.from.as_deref()),
        to: parse_date_end(query.to.as_deref()),
        page: query.page.unwrap_or(1).max(1),
        per_page: 25,
    })
    .await?;

    let items: Vec<Value> = page_res
        .items
        .into_iter()
        .map(|row| {
            let integration_code = row
                .integration_id
                .and_then(|id| code_by_id.get(&id).cloned());
            json!({
                "id": row.id,
                "application_id": row.application_id,
                "integration_id": row.integration_id,
                "integration_code": integration_code,
                "correlation_id": row.correlation_id,
                "phase": row.phase,
                "status": row.status,
                "duration_ms": row.duration_ms,
                "request_meta": row.request_meta,
                "response_meta": row.response_meta,
                "created_at": row.created_at.to_string(),
            })
        })
        .collect();

    Ok(Response::new(inertia::render(
        "Portal/Logs",
        props! {
            logs => items,
            pagination => json!({
                "page": page_res.page,
                "per_page": page_res.per_page,
                "total": page_res.total,
                "pages": page_res.last_page,
            }),
            integrations => integ_choices,
            filters => json!({
                "q": query.q.unwrap_or_default(),
                "integration": query.integration.unwrap_or_default(),
                "phase": query.phase.unwrap_or_default(),
                "from": query.from.unwrap_or_default(),
                "to": query.to.unwrap_or_default(),
            }),
        },
    )))
}

#[laravel::query]
#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub actor_type: Option<String>,
    #[serde(default)]
    pub target_type: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
}

/// `GET /portal/audit` — Jejak `audit_events` terpaginasi dengan diff teredaksi.
pub async fn audit_index(
    Query(query): Query<AuditQuery>,
    request: Request,
) -> laravel::Result<Response> {
    if let Err(resp) = require_portal_role(&request, &["hub_admin", "hub_operator", "hub_auditor"])
    {
        return Ok(resp);
    }

    let q_clean = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let page_res = query_audit_events(AuditEventFilter {
        actor_type: query.actor_type.clone(),
        actor_id: None,
        action: q_clean,
        target_type: query.target_type.clone(),
        target_id: None,
        correlation_id: None,
        from: None,
        to: None,
        page: query.page.unwrap_or(1).max(1),
        per_page: 25,
    })
    .await?;

    let items: Vec<Value> = page_res
        .items
        .into_iter()
        .map(|ev| {
            json!({
                "id": ev.id,
                "actor_type": ev.actor_type,
                "actor_id": ev.actor_id,
                "action": ev.action,
                "target_type": ev.target_type,
                "target_id": ev.target_id,
                "changes": ev.changes,
                "ip": ev.ip,
                "correlation_id": ev.correlation_id,
                "created_at": ev.created_at.to_string(),
            })
        })
        .collect();

    Ok(Response::new(inertia::render(
        "Portal/Audit",
        props! {
            events => items,
            pagination => json!({
                "page": page_res.page,
                "per_page": page_res.per_page,
                "total": page_res.total,
                "pages": page_res.last_page,
            }),
            filters => json!({
                "q": query.q.unwrap_or_default(),
                "actor_type": query.actor_type.unwrap_or_default(),
                "target_type": query.target_type.unwrap_or_default(),
            }),
        },
    )))
}
