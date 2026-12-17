//! Handler API OAuth Broker pengguna aplikasi (ADR-014, T22).
//!
//! Endpoint:
//! - `GET /api/v1/oauth/authorize`
//! - `GET /api/v1/auth/callback`
//! - `POST /api/v1/oauth/token`
//! - `GET /api/v1/users/me` (dilindungi `AuthenticateIdentity`)

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::http::{Json, Query, Redirect, Request, Response, StatusCode};
use serde::Deserialize;
use serde_json::json;

use crate::actions::oauth_broker::{
    AuthenticatedIdentity, AuthorizeBrokerInput, OAuthBrokerError, build_redirect_error_url,
    complete_upstream_callback, exchange_authorization_code, exchange_refresh_token,
    start_authorize,
};
use crate::http::handlers::portal::auth::percent_decode;
use crate::http::problem::problem;

#[laravel::query]
#[derive(Debug, Default)]
pub struct AuthorizeQuery {
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub redirect_uri: String,
    #[serde(default)]
    pub response_type: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub code_challenge: Option<String>,
    #[serde(default)]
    pub code_challenge_method: Option<String>,
}

#[laravel::query]
#[derive(Debug, Default)]
pub struct AuthCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct OAuthTokenPayload {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
}

/// `GET /api/v1/oauth/authorize` — Validasi klien & `redirect_uri`, lalu delegasi ke SIM-ASN.
pub async fn authorize(Query(query): Query<AuthorizeQuery>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let Ok(session) = request.session() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "session-unavailable",
            "Internal Server Error",
            "Middleware sesi web belum aktif untuk endpoint authorize.",
            correlation_id.as_deref(),
        );
    };

    let callback_url = format!("{}/api/v1/auth/callback", request.origin());
    match start_authorize(
        session,
        AuthorizeBrokerInput {
            client_id: query.client_id,
            redirect_uri: query.redirect_uri,
            response_type: query.response_type,
            state: query.state,
            scope: query.scope,
            code_challenge: query.code_challenge,
            code_challenge_method: query.code_challenge_method,
            callback_url,
        },
    )
    .await
    {
        Ok(sim_asn_url) => Response::new(Redirect::to(sim_asn_url)),
        Err(OAuthBrokerError::InvalidClient) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-client",
            "Bad Request",
            "client_id tidak terdaftar atau aplikasi tidak aktif.",
            correlation_id.as_deref(),
        ),
        Err(OAuthBrokerError::InvalidRedirectUri) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-redirect-uri",
            "Bad Request",
            "redirect_uri tidak terdaftar pada aplikasi.",
            correlation_id.as_deref(),
        ),
        Err(OAuthBrokerError::AuthorizeRedirectError {
            redirect_uri,
            error,
            error_description,
            state,
        }) => {
            let target = build_redirect_error_url(
                &redirect_uri,
                error,
                &error_description,
                state.as_deref(),
            );
            Response::new(Redirect::to(target))
        }
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan saat memproses otorisasi OAuth.",
            correlation_id.as_deref(),
        ),
    }
}

/// `GET /api/v1/auth/callback` — Callback dari SIM-ASN, upsert `oauth_users`, terbitkan code HUB.
pub async fn callback(Query(query): Query<AuthCallbackQuery>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let Ok(session) = request.session() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "session-unavailable",
            "Internal Server Error",
            "Middleware sesi web belum aktif untuk endpoint callback.",
            correlation_id.as_deref(),
        );
    };

    match complete_upstream_callback(
        session,
        query.code.as_deref(),
        query.state.as_deref(),
        query.error.as_deref(),
    )
    .await
    {
        Ok(redirect_target) => Response::new(Redirect::to(redirect_target)),
        Err(OAuthBrokerError::InvalidCallbackState) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-state",
            "Bad Request",
            "State atau sesi callback OAuth tidak valid.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan saat menyelesaikan callback OAuth.",
            correlation_id.as_deref(),
        ),
    }
}

fn parse_token_payload(request: &Request) -> Option<OAuthTokenPayload> {
    let bytes = request.content()?;
    let content_type = request
        .header("content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();

    if content_type.contains("application/x-www-form-urlencoded") {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut payload = OAuthTokenPayload::default();
        for pair in text.split('&') {
            let Some((raw_k, raw_v)) = pair.split_once('=') else {
                continue;
            };
            let k = percent_decode(raw_k);
            let v = percent_decode(raw_v);
            match k.as_str() {
                "grant_type" => payload.grant_type = v,
                "client_id" => payload.client_id = Some(v),
                "client_secret" => payload.client_secret = Some(v),
                "code" => payload.code = Some(v),
                "redirect_uri" => payload.redirect_uri = Some(v),
                "code_verifier" => payload.code_verifier = Some(v),
                "refresh_token" => payload.refresh_token = Some(v),
                _ => {}
            }
        }
        Some(payload)
    } else {
        serde_json::from_slice::<OAuthTokenPayload>(bytes).ok()
    }
}

fn extract_basic_client_credentials(request: &Request) -> Option<(String, String)> {
    let auth = request.header("authorization")?;
    let (scheme, encoded) = auth.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded_bytes = STANDARD.decode(encoded.trim()).ok()?;
    let decoded = String::from_utf8(decoded_bytes).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    Some((percent_decode(id), percent_decode(secret)))
}

/// `POST /api/v1/oauth/token` — Tukar `authorization_code` atau `refresh_token` -> JWT identitas 900s.
pub async fn token(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let Some(mut payload) = parse_token_payload(&request) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload permintaan token OAuth tidak valid.",
            correlation_id.as_deref(),
        );
    };

    if payload.client_id.is_none() && payload.client_secret.is_none()
        && let Some((id, secret)) = extract_basic_client_credentials(&request)
    {
        payload.client_id = Some(id);
        payload.client_secret = Some(secret);
    }

    let client_id = payload.client_id.as_deref().unwrap_or_default();
    let client_secret = payload.client_secret.as_deref().unwrap_or_default();

    let result = match payload.grant_type.trim() {
        "authorization_code" => {
            exchange_authorization_code(
                client_id,
                client_secret,
                payload.code.as_deref().unwrap_or_default(),
                payload.redirect_uri.as_deref().unwrap_or_default(),
                payload.code_verifier.as_deref(),
            )
            .await
        }
        "refresh_token" => {
            exchange_refresh_token(
                client_id,
                client_secret,
                payload.refresh_token.as_deref().unwrap_or_default(),
            )
            .await
        }
        _ => Err(OAuthBrokerError::UnsupportedGrantType),
    };

    match result {
        Ok(issued) => Response::new((StatusCode::OK, Json(json!({ "data": issued })))),
        Err(OAuthBrokerError::UnauthorizedClient) => problem(
            StatusCode::UNAUTHORIZED,
            "invalid-client",
            "Unauthorized",
            "Kredensial klien OAuth tidak valid atau telah dicabut.",
            correlation_id.as_deref(),
        ),
        Err(OAuthBrokerError::UnsupportedGrantType) => problem(
            StatusCode::BAD_REQUEST,
            "unsupported-grant-type",
            "Bad Request",
            "grant_type harus bernilai authorization_code atau refresh_token.",
            correlation_id.as_deref(),
        ),
        Err(OAuthBrokerError::InvalidGrant(msg)) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-grant",
            "Bad Request",
            msg,
            correlation_id.as_deref(),
        ),
        Err(OAuthBrokerError::BadRequest(msg)) => problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            msg,
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Terjadi kesalahan saat menerbitkan token identitas.",
            correlation_id.as_deref(),
        ),
    }
}

/// `GET /api/v1/users/me` — Profil identitas pemegang token (tanpa role/scope aplikasi).
pub async fn users_me(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let Some(identity) = request.extension::<AuthenticatedIdentity>() else {
        return problem(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Unauthorized",
            "Identitas pengguna tidak tersedia.",
            correlation_id.as_deref(),
        );
    };

    Response::new((
        StatusCode::OK,
        Json(json!({
            "data": {
                "id": identity.user.id,
                "sim_asn_user_id": identity.user.sim_asn_user_id,
                "email": identity.user.email,
                "given_name": identity.user.given_name,
                "family_name": identity.user.family_name,
                "full_name": identity.user.display_name,
                "employee_external_id": identity.user.employee_external_id,
            }
        })),
    ))
}
