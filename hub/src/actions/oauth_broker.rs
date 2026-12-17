//! Use case OAuth broker pengguna aplikasi HUB (ADR-014, T22).
//!
//! Menangani `/api/v1/oauth/authorize`, `/api/v1/auth/callback`, `/api/v1/oauth/token`,
//! dan verifikasi token identitas (`typ = "identity"`, TTL 900s) untuk `/api/v1/users/me`.

use std::collections::HashSet;
use std::fmt;

use laravel::session::Session;
use laravel::time::{Timestamp, ToSpan as _};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::actions::portal_auth::{
    append_query_params, constant_time_eq, exchange_sim_asn_code_for_profile,
    load_sim_asn_oauth_config, pkce_s256_challenge, random_url_safe, sha256_hex,
};
use crate::models::application::{self, ApplicationRecord};
use crate::models::application_credential;
use crate::models::oauth_authorization_code::{self, NewAuthorizationCode};
use crate::models::oauth_refresh_token;
use crate::models::oauth_user::{self, OAuthUser, UpsertOAuthUser};
use crate::security::identity_jwt::{
    IDENTITY_TOKEN_TTL_SECS, IdentityTokenClaims, decode_identity_token, encode_identity_token,
};

/// Umur authorization code HUB (<= 5 menit, Bagian H.2b).
pub const AUTH_CODE_TTL_SECS: i64 = 300;

/// Masa berlaku refresh token OAuth broker (30 hari).
pub const REFRESH_TOKEN_TTL_DAYS: i64 = 30;

/// Kunci session sementara untuk state broker antara `/oauth/authorize` dan `/auth/callback`.
pub const OAUTH_BROKER_SESSION_KEY: &str = "oauth_broker_pending";

#[derive(Clone, Serialize, Deserialize)]
pub struct PendingOAuthBroker {
    pub broker_state: String,
    pub upstream_code_verifier: String,
    pub upstream_redirect_uri: String,
    pub application_id: Uuid,
    pub client_id: String,
    pub client_redirect_uri: String,
    pub client_state: String,
    pub scopes: Vec<String>,
    pub client_code_challenge: Option<String>,
    pub client_code_challenge_method: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AuthorizeBrokerInput {
    pub client_id: String,
    pub redirect_uri: String,
    pub response_type: String,
    pub state: String,
    pub scope: Option<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub callback_url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IssuedIdentityToken {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub refresh_token: String,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedIdentity {
    pub user: OAuthUser,
    pub app_id: Uuid,
    pub app_code: String,
}

#[derive(Debug)]
pub enum OAuthBrokerError {
    /// `client_id` tidak ditemukan atau aplikasi tidak aktif (`400` JSON, tanpa redirect).
    InvalidClient,
    /// `redirect_uri` kosong atau tidak persis terdaftar di `applications.redirect_uris` (`400` JSON, tanpa redirect).
    InvalidRedirectUri,
    /// `redirect_uri` terdaftar tetapi parameter lain gagal -> redirect ke `redirect_uri?error=...&state=...`.
    AuthorizeRedirectError {
        redirect_uri: String,
        error: &'static str,
        error_description: String,
        state: Option<String>,
    },
    /// State callback SIM-ASN tidak cocok atau sesi hilang (`400` JSON).
    InvalidCallbackState,
    /// Kredensial klien saat `POST /oauth/token` tidak valid (`401` JSON).
    UnauthorizedClient,
    /// `grant_type` selain `authorization_code` / `refresh_token` (`400` JSON).
    UnsupportedGrantType,
    /// `code`, `redirect_uri`, PKCE, atau `refresh_token` tidak valid/kedaluwarsa/sudah terpakai (`400` JSON).
    InvalidGrant(String),
    /// Token Bearer pada `/users/me` tidak valid/kedaluwarsa/bukan `typ = "identity"` (`401` JSON).
    InvalidIdentityToken,
    /// Kesalahan permintaan umum (`400` JSON).
    BadRequest(String),
    Internal(laravel::Error),
}

impl fmt::Display for OAuthBrokerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidClient => f.write_str("client_id tidak ditemukan atau aplikasi tidak aktif."),
            Self::InvalidRedirectUri => {
                f.write_str("redirect_uri tidak terdaftar pada aplikasi pemanggil.")
            }
            Self::AuthorizeRedirectError {
                error,
                error_description,
                ..
            } => write!(f, "{error}: {error_description}"),
            Self::InvalidCallbackState => f.write_str("State callback OAuth tidak valid."),
            Self::UnauthorizedClient => {
                f.write_str("Kredensial klien OAuth tidak valid atau telah dicabut.")
            }
            Self::UnsupportedGrantType => {
                f.write_str("grant_type harus bernilai authorization_code atau refresh_token.")
            }
            Self::InvalidGrant(msg) => f.write_str(msg),
            Self::InvalidIdentityToken => {
                f.write_str("Token identitas tidak valid, bukan tipe identity, atau telah kedaluwarsa.")
            }
            Self::BadRequest(msg) => f.write_str(msg),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for OAuthBrokerError {}

impl From<laravel::Error> for OAuthBrokerError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

async fn resolve_active_application(client_id: &str) -> laravel::Result<Option<ApplicationRecord>> {
    let trimmed = client_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    if let Some(app) = application::find_by_code(trimmed).await? {
        return Ok((app.status == "active").then_some(app));
    }

    if let Some(cred) = application_credential::find_with_application_by_client_id(trimmed).await? {
        let now: Timestamp = laravel::now().into();
        let active_cred = cred.application_status == "active"
            && cred.credential.revoked_at.is_none()
            && cred
                .credential
                .expires_at
                .is_none_or(|exp| exp > now);
        if active_cred {
            return application::find_by_id(cred.credential.application_id).await;
        }
    }

    Ok(None)
}

fn validate_pkce_params(
    challenge: Option<&str>,
    method: Option<&str>,
) -> Result<(Option<String>, Option<String>), &'static str> {
    let raw_challenge = challenge.map(str::trim);
    let raw_method = method.map(str::trim).filter(|m| !m.is_empty());

    match (raw_challenge, raw_method) {
        (None, None) => Ok((None, None)),
        (None, Some(_)) => Err("code_challenge wajib diisi bila code_challenge_method disertakan."),
        (Some(""), _) => Err("code_challenge tidak boleh kosong."),
        (Some(ch), Some(m)) => {
            if m != "S256" && m != "plain" {
                return Err("code_challenge_method harus bernilai S256 atau plain.");
            }
            if !is_valid_pkce_token(ch) {
                return Err("Format code_challenge PKCE tidak valid.");
            }
            Ok((Some(ch.to_owned()), Some(m.to_owned())))
        }
        (Some(ch), None) => {
            if !is_valid_pkce_token(ch) {
                return Err("Format code_challenge PKCE tidak valid.");
            }
            Ok((Some(ch.to_owned()), Some("plain".to_owned())))
        }
    }
}

fn is_valid_pkce_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
}

fn parse_scopes(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut scopes = Vec::new();
    for item in raw.split_ascii_whitespace() {
        if seen.insert(item.to_owned()) {
            scopes.push(item.to_owned());
        }
    }
    scopes
}

pub(crate) fn build_redirect_error_url(
    redirect_uri: &str,
    error: &str,
    error_description: &str,
    state: Option<&str>,
) -> String {
    let mut params = vec![
        ("error", error),
        ("error_description", error_description),
    ];
    if let Some(state_val) = state.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(("state", state_val));
    }
    append_query_params(redirect_uri, &params)
}

/// Langkah 1 OAuth broker (`GET /api/v1/oauth/authorize`):
/// validasi `client_id`, `redirect_uri` terdaftar persis, `response_type`, `state`, & PKCE,
/// lalu delegasikan ke SIM-ASN `/oauth/authorize`.
pub async fn start_authorize(
    session: &Session,
    input: AuthorizeBrokerInput,
) -> Result<String, OAuthBrokerError> {
    let Some(app) = resolve_active_application(&input.client_id).await? else {
        return Err(OAuthBrokerError::InvalidClient);
    };

    let redirect_uri = input.redirect_uri.trim();
    if redirect_uri.is_empty() || !app.has_redirect_uri(redirect_uri) {
        return Err(OAuthBrokerError::InvalidRedirectUri);
    }

    let state_trimmed = input.state.trim();
    let state_opt = (!state_trimmed.is_empty()).then(|| state_trimmed.to_owned());

    if input.response_type.trim() != "code" {
        return Err(OAuthBrokerError::AuthorizeRedirectError {
            redirect_uri: redirect_uri.to_owned(),
            error: "unsupported_response_type",
            error_description: "response_type harus bernilai code.".to_owned(),
            state: state_opt,
        });
    }

    if state_trimmed.is_empty() {
        return Err(OAuthBrokerError::AuthorizeRedirectError {
            redirect_uri: redirect_uri.to_owned(),
            error: "invalid_request",
            error_description: "Parameter state wajib diisi.".to_owned(),
            state: None,
        });
    }

    let (code_challenge, code_challenge_method) = match validate_pkce_params(
        input.code_challenge.as_deref(),
        input.code_challenge_method.as_deref(),
    ) {
        Ok(pair) => pair,
        Err(msg) => {
            return Err(OAuthBrokerError::AuthorizeRedirectError {
                redirect_uri: redirect_uri.to_owned(),
                error: "invalid_request",
                error_description: msg.to_owned(),
                state: state_opt,
            });
        }
    };

    let cfg = match load_sim_asn_oauth_config().await {
        Ok(cfg) => cfg,
        Err(_) => {
            return Err(OAuthBrokerError::AuthorizeRedirectError {
                redirect_uri: redirect_uri.to_owned(),
                error: "temporarily_unavailable",
                error_description: "Integrasi SSO SIM-ASN belum aktif.".to_owned(),
                state: state_opt,
            });
        }
    };

    let broker_state = random_url_safe(32);
    let upstream_code_verifier = random_url_safe(32);
    let upstream_code_challenge = pkce_s256_challenge(&upstream_code_verifier);
    let scopes = parse_scopes(input.scope.as_deref());

    session.put(
        OAUTH_BROKER_SESSION_KEY,
        PendingOAuthBroker {
            broker_state: broker_state.clone(),
            upstream_code_verifier,
            upstream_redirect_uri: input.callback_url.clone(),
            application_id: app.id,
            client_id: input.client_id.trim().to_owned(),
            client_redirect_uri: redirect_uri.to_owned(),
            client_state: state_trimmed.to_owned(),
            scopes,
            client_code_challenge: code_challenge,
            client_code_challenge_method: code_challenge_method,
        },
    );

    let authorize_base = cfg.join_url(&cfg.authorize_path);
    Ok(append_query_params(
        &authorize_base,
        &[
            ("response_type", "code"),
            ("client_id", &cfg.client_id),
            ("redirect_uri", &input.callback_url),
            ("scope", &cfg.scope),
            ("state", &broker_state),
            ("code_challenge", &upstream_code_challenge),
            ("code_challenge_method", "S256"),
        ],
    ))
}

/// Langkah 2 OAuth broker (`GET /api/v1/auth/callback`):
/// verifikasi broker state, tukar code ke SIM-ASN, upsert `oauth_users`, terbitkan code HUB <= 5 menit.
pub async fn complete_upstream_callback(
    session: &Session,
    code: Option<&str>,
    state: Option<&str>,
    upstream_error: Option<&str>,
) -> Result<String, OAuthBrokerError> {
    let pending: Option<PendingOAuthBroker> = session.pull(OAUTH_BROKER_SESSION_KEY);
    let Some(pending) = pending else {
        return Err(OAuthBrokerError::InvalidCallbackState);
    };

    let Some(incoming_state) = state.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(OAuthBrokerError::InvalidCallbackState);
    };

    if !constant_time_eq(&pending.broker_state, incoming_state) {
        return Err(OAuthBrokerError::InvalidCallbackState);
    }

    if let Some(err_code) = upstream_error.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(build_redirect_error_url(
            &pending.client_redirect_uri,
            err_code,
            "Autentikasi SIM-ASN dibatalkan atau gagal.",
            Some(&pending.client_state),
        ));
    }

    let Some(code) = code.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(build_redirect_error_url(
            &pending.client_redirect_uri,
            "access_denied",
            "Kode otorisasi dari SIM-ASN tidak tersedia.",
            Some(&pending.client_state),
        ));
    };

    let cfg = match load_sim_asn_oauth_config().await {
        Ok(cfg) => cfg,
        Err(_) => {
            return Ok(build_redirect_error_url(
                &pending.client_redirect_uri,
                "temporarily_unavailable",
                "Konfigurasi SIM-ASN tidak tersedia.",
                Some(&pending.client_state),
            ));
        }
    };

    let profile = match exchange_sim_asn_code_for_profile(
        &cfg,
        code,
        &pending.upstream_redirect_uri,
        &pending.upstream_code_verifier,
    )
    .await
    {
        Ok(profile) => profile,
        Err(_) => {
            return Ok(build_redirect_error_url(
                &pending.client_redirect_uri,
                "server_error",
                "Gagal menukar kode otorisasi dengan SIM-ASN.",
                Some(&pending.client_state),
            ));
        }
    };

    let user = oauth_user::upsert_from_sim_asn(&UpsertOAuthUser {
        sim_asn_user_id: profile.sim_asn_user_id,
        email: profile.email,
        given_name: profile.given_name,
        family_name: profile.family_name,
        display_name: profile.display_name,
        employee_external_id: profile.employee_external_id,
    })
    .await?;

    if user.status != "active" {
        return Ok(build_redirect_error_url(
            &pending.client_redirect_uri,
            "access_denied",
            "Akun pengguna berstatus nonaktif di HUB.",
            Some(&pending.client_state),
        ));
    }

    let raw_code = format!("hub_code_{}", random_url_safe(32));
    let code_hash = sha256_hex(&raw_code);
    let expires_at: Timestamp = (laravel::now() + AUTH_CODE_TTL_SECS.seconds()).into();

    oauth_authorization_code::insert(&NewAuthorizationCode {
        id: Uuid::now_v7(),
        application_id: pending.application_id,
        user_id: user.id,
        code_hash,
        redirect_uri: pending.client_redirect_uri.clone(),
        scopes: pending.scopes,
        code_challenge: pending.client_code_challenge,
        code_challenge_method: pending.client_code_challenge_method,
        expires_at,
    })
    .await?;

    Ok(append_query_params(
        &pending.client_redirect_uri,
        &[("code", &raw_code), ("state", &pending.client_state)],
    ))
}

struct AuthenticatedOAuthClient {
    application_id: Uuid,
    application_code: String,
    credential_id: Uuid,
}

async fn authenticate_client_secret(
    client_id: &str,
    client_secret: &str,
) -> Result<AuthenticatedOAuthClient, OAuthBrokerError> {
    let client_id = client_id.trim();
    if client_id.is_empty() || client_secret.is_empty() {
        return Err(OAuthBrokerError::UnauthorizedClient);
    }

    let Some(record) = application_credential::find_with_application_by_client_id(client_id).await?
    else {
        return Err(OAuthBrokerError::UnauthorizedClient);
    };

    let now: Timestamp = laravel::now().into();
    if record.application_status != "active"
        || record.credential.revoked_at.is_some()
        || record
            .credential
            .expires_at
            .is_some_and(|exp| exp <= now)
    {
        return Err(OAuthBrokerError::UnauthorizedClient);
    }

    if !laravel::hash::check(client_secret, &record.credential.secret_hash).await {
        return Err(OAuthBrokerError::UnauthorizedClient);
    }

    Ok(AuthenticatedOAuthClient {
        application_id: record.credential.application_id,
        application_code: record.application_code,
        credential_id: record.credential.id,
    })
}

async fn issue_identity_token_pair(
    user: &OAuthUser,
    app_id: Uuid,
    app_code: &str,
    scope: String,
) -> Result<IssuedIdentityToken, OAuthBrokerError> {
    let now: Timestamp = laravel::now().into();
    let claims = IdentityTokenClaims::new(
        user.id,
        user.sim_asn_user_id.clone(),
        app_id,
        app_code.to_owned(),
        now.as_second(),
    );
    let access_token = encode_identity_token(&claims)
        .map_err(|err| OAuthBrokerError::Internal(laravel::Error::msg(err.to_string())))?;

    let raw_refresh = format!("hub_rt_{}", random_url_safe(32));
    let refresh_hash = sha256_hex(&raw_refresh);
    let refresh_exp: Timestamp = (laravel::now() + REFRESH_TOKEN_TTL_DAYS.days()).into();
    oauth_refresh_token::insert(user.id, &refresh_hash, refresh_exp).await?;

    Ok(IssuedIdentityToken {
        access_token,
        token_type: "Bearer",
        expires_in: IDENTITY_TOKEN_TTL_SECS,
        refresh_token: raw_refresh,
        scope,
    })
}

/// Tukar `authorization_code` (sekali pakai + PKCE + `redirect_uri`) menjadi token identitas 900s + refresh token.
pub async fn exchange_authorization_code(
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
    code_verifier: Option<&str>,
) -> Result<IssuedIdentityToken, OAuthBrokerError> {
    let client = authenticate_client_secret(client_id, client_secret).await?;

    let code_trimmed = code.trim();
    let redirect_trimmed = redirect_uri.trim();
    if code_trimmed.is_empty() || redirect_trimmed.is_empty() {
        return Err(OAuthBrokerError::BadRequest(
            "Parameter code dan redirect_uri wajib diisi.".to_owned(),
        ));
    }

    let code_hash = sha256_hex(code_trimmed);
    let Some(auth_code) =
        oauth_authorization_code::consume_valid_by_hash(&code_hash, client.application_id).await?
    else {
        return Err(OAuthBrokerError::InvalidGrant(
            "Authorization code tidak valid, sudah digunakan, atau telah kedaluwarsa.".to_owned(),
        ));
    };

    if auth_code.redirect_uri != redirect_trimmed {
        return Err(OAuthBrokerError::InvalidGrant(
            "redirect_uri tidak cocok dengan permintaan authorize.".to_owned(),
        ));
    }

    if let Some(expected_challenge) = auth_code.code_challenge.as_deref() {
        let Some(verifier) = code_verifier.map(str::trim).filter(|v| !v.is_empty()) else {
            return Err(OAuthBrokerError::InvalidGrant(
                "code_verifier PKCE wajib disertakan.".to_owned(),
            ));
        };
        let method = auth_code
            .code_challenge_method
            .as_deref()
            .unwrap_or("plain");
        let matches = match method {
            "S256" => constant_time_eq(&pkce_s256_challenge(verifier), expected_challenge),
            "plain" => constant_time_eq(verifier, expected_challenge),
            _ => false,
        };
        if !matches {
            return Err(OAuthBrokerError::InvalidGrant(
                "Verifikasi code_verifier PKCE gagal.".to_owned(),
            ));
        }
    }

    let Some(user) = oauth_user::find_by_id(auth_code.user_id).await? else {
        return Err(OAuthBrokerError::InvalidGrant(
            "Pengguna identitas tidak ditemukan.".to_owned(),
        ));
    };
    if user.status != "active" {
        return Err(OAuthBrokerError::InvalidGrant(
            "Akun pengguna berstatus nonaktif.".to_owned(),
        ));
    }

    let _ = application_credential::touch_last_used_if_stale(client.credential_id).await;

    let scope = if auth_code.scopes.is_empty() {
        "openid profile".to_owned()
    } else {
        auth_code.scopes.join(" ")
    };

    issue_identity_token_pair(&user, client.application_id, &client.application_code, scope).await
}

/// Tukar `refresh_token` dengan rotasi atomik (refresh token lama langsung dicabut).
pub async fn exchange_refresh_token(
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
) -> Result<IssuedIdentityToken, OAuthBrokerError> {
    let client = authenticate_client_secret(client_id, client_secret).await?;

    let token_trimmed = refresh_token.trim();
    if token_trimmed.is_empty() {
        return Err(OAuthBrokerError::BadRequest(
            "Parameter refresh_token wajib diisi.".to_owned(),
        ));
    }

    let token_hash = sha256_hex(token_trimmed);
    let Some(consumed) = oauth_refresh_token::consume_valid_by_hash(&token_hash).await? else {
        return Err(OAuthBrokerError::InvalidGrant(
            "Refresh token tidak valid, telah dicabut, atau kedaluwarsa.".to_owned(),
        ));
    };

    let Some(user) = oauth_user::find_by_id(consumed.user_id).await? else {
        return Err(OAuthBrokerError::InvalidGrant(
            "Pengguna identitas tidak ditemukan.".to_owned(),
        ));
    };
    if user.status != "active" {
        return Err(OAuthBrokerError::InvalidGrant(
            "Akun pengguna berstatus nonaktif.".to_owned(),
        ));
    }

    let _ = application_credential::touch_last_used_if_stale(client.credential_id).await;

    issue_identity_token_pair(
        &user,
        client.application_id,
        &client.application_code,
        "openid profile".to_owned(),
    )
    .await
}

/// Verifikasi Bearer JWT identitas (`typ = "identity"`) untuk endpoint `/api/v1/users/me`.
pub async fn authenticate_identity_token(
    token: &str,
) -> Result<AuthenticatedIdentity, OAuthBrokerError> {
    let now: Timestamp = laravel::now().into();
    let claims = decode_identity_token(token, now.as_second())
        .map_err(|_| OAuthBrokerError::InvalidIdentityToken)?;

    let Some(user) = oauth_user::find_by_id(claims.user_id).await? else {
        return Err(OAuthBrokerError::InvalidIdentityToken);
    };
    if user.status != "active" || user.sim_asn_user_id != claims.sim_asn_user_id {
        return Err(OAuthBrokerError::InvalidIdentityToken);
    }

    Ok(AuthenticatedIdentity {
        user,
        app_id: claims.app_id,
        app_code: claims.app_code,
    })
}
