//! Middleware autentikasi pengguna identitas via Bearer JWT (`typ = "identity"`).

use laravel::http::{Middleware, Next, Request, Response, StatusCode};

use crate::actions::oauth_broker::{OAuthBrokerError, authenticate_identity_token};
use crate::http::problem::problem;

#[derive(Debug, Clone, Copy, Default)]
pub struct AuthenticateIdentity;

impl Middleware for AuthenticateIdentity {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        let correlation_id = request.id().map(str::to_owned);
        let Some(token) = request.bearer_token() else {
            return Ok(problem(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Unauthorized",
                "Bearer token identitas wajib disertakan.",
                correlation_id.as_deref(),
            ));
        };

        match authenticate_identity_token(token).await {
            Ok(identity) => {
                request.extensions_mut().insert(identity);
                Ok(next.run(request).await)
            }
            Err(OAuthBrokerError::InvalidIdentityToken) => Ok(problem(
                StatusCode::UNAUTHORIZED,
                "invalid-token",
                "Unauthorized",
                "Token identitas tidak valid, bukan tipe identity, atau telah kedaluwarsa.",
                correlation_id.as_deref(),
            )),
            Err(_) => Ok(problem(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal-error",
                "Internal Server Error",
                "Terjadi kesalahan saat memverifikasi token identitas.",
                correlation_id.as_deref(),
            )),
        }
    }
}
