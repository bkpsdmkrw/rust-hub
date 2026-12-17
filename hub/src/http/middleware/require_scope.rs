//! Middleware otorisasi scope token aplikasi.

use laravel::http::{Middleware, Next, Request, Response, StatusCode};

use crate::actions::applications::AuthenticatedApplication;
use crate::http::problem::problem;

#[derive(Debug, Clone)]
pub struct RequireScope {
    scopes: Vec<String>,
}

impl RequireScope {
    #[must_use]
    pub fn new(scope: impl Into<String>) -> Self {
        Self {
            scopes: vec![scope.into()],
        }
    }

    #[must_use]
    pub fn any(scopes: &[&str]) -> Self {
        Self {
            scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

impl Middleware for RequireScope {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let correlation_id = request.id().map(str::to_owned);
        let Some(auth) = request.extension::<AuthenticatedApplication>() else {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Unauthorized",
                "Identitas aplikasi tidak tersedia.",
                correlation_id.as_deref(),
            ));
        };

        if !self.scopes.iter().any(|scope| auth.has_scope(scope)) {
            return Ok(problem(
                StatusCode::FORBIDDEN,
                "scope-denied",
                "Forbidden",
                format!("Token tidak memiliki scope {}.", self.scopes.join(" / ")),
                correlation_id.as_deref(),
            ));
        }

        Ok(next.run(request).await)
    }
}
