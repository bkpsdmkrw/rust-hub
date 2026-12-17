//! Middleware proteksi route portal admin & pembantu RBAC (`hub_admin`, `hub_operator`, `hub_auditor`).

use laravel::http::{Middleware, Next, Redirect, Request, Response, StatusCode};

use crate::actions::portal_auth::{AuthenticatedPortalAdmin, resolve_session_admin};
use crate::http::problem::problem;

/// Wajibkan sesi admin portal HUB yang aktif (ADR-012).
#[derive(Debug, Clone, Copy, Default)]
pub struct AuthenticatePortalAdmin;

impl Middleware for AuthenticatePortalAdmin {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let correlation_id = request.id().map(str::to_owned);
        let session = request.session().ok();
        let admin = match session {
            Some(session) => resolve_session_admin(session).await,
            None => None,
        };

        let Some(admin) = admin else {
            if request.wants_json() && request.header("x-inertia").is_none() {
                return Ok(problem(
                    StatusCode::UNAUTHORIZED,
                    "unauthenticated",
                    "Unauthorized",
                    "Sesi admin portal HUB diperlukan.",
                    correlation_id.as_deref(),
                ));
            }
            return Ok(Response::new(
                Redirect::to("/masuk").with("error", "Silakan masuk ke portal HUB terlebih dahulu."),
            ));
        };

        request.extensions_mut().insert(admin);
        Ok(next.run(request).await)
    }
}

/// Middleware RBAC lokal portal HUB (`hub_admin`, `hub_operator`, `hub_auditor`).
#[derive(Debug, Clone)]
pub struct RequirePortalRole {
    allowed_roles: Vec<&'static str>,
}

impl RequirePortalRole {
    #[must_use]
    pub fn new(allowed_roles: &[&'static str]) -> Self {
        Self {
            allowed_roles: allowed_roles.to_vec(),
        }
    }

    #[must_use]
    pub fn admin_only() -> Self {
        Self::new(&["hub_admin"])
    }

    #[must_use]
    pub fn operator_or_admin() -> Self {
        Self::new(&["hub_admin", "hub_operator"])
    }

    #[must_use]
    pub fn any_portal_role() -> Self {
        Self::new(&["hub_admin", "hub_operator", "hub_auditor"])
    }
}

impl Middleware for RequirePortalRole {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let correlation_id = request.id().map(str::to_owned);
        let Some(admin) = request.extension::<AuthenticatedPortalAdmin>() else {
            if request.wants_json() && request.header("x-inertia").is_none() {
                return Ok(problem(
                    StatusCode::UNAUTHORIZED,
                    "unauthenticated",
                    "Unauthorized",
                    "Sesi admin portal HUB tidak ditemukan.",
                    correlation_id.as_deref(),
                ));
            }
            return Ok(Response::new(
                Redirect::to("/masuk").with("error", "Silakan masuk ke portal HUB terlebih dahulu."),
            ));
        };

        if !admin.has_any_role(&self.allowed_roles) {
            return Ok(problem(
                StatusCode::FORBIDDEN,
                "portal-role-denied",
                "Forbidden",
                format!(
                    "Peran {} tidak memiliki izin untuk mengakses tindakan ini.",
                    admin.role
                ),
                correlation_id.as_deref(),
            ));
        }

        Ok(next.run(request).await)
    }
}
