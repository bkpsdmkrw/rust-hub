//! Use case registri aplikasi, penerbitan/pencabutan kredensial, dan token JWT aplikasi.

use std::collections::HashSet;
use std::fmt::{self, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::time::Timestamp;
use serde::Serialize;
use uuid::Uuid;

use crate::models::application::{self, ApplicationRecord};
use crate::models::application_credential::{self, ApplicationCredentialRecord};
use crate::security::jwt::{
    APP_TOKEN_TTL_SECS, AppTokenClaims, decode_app_token, encode_app_token,
};

#[derive(Debug, Clone)]
pub struct RegisterApplicationInput {
    pub code: String,
    pub name: String,
    pub owner_unit: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct IssueCredentialInput {
    pub application_id: Uuid,
    pub name: String,
    pub scopes: Vec<String>,
    pub expires_at: Option<Timestamp>,
}

#[derive(Clone, Serialize)]
pub struct IssuedCredential {
    pub credential: ApplicationCredentialRecord,
    pub client_secret: String,
}

impl fmt::Debug for IssuedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedCredential")
            .field("credential", &self.credential)
            .field("client_secret", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IssuedAppToken {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AuthenticatedApplication {
    pub application_id: Uuid,
    pub application_code: String,
    pub application_name: String,
    pub credential_id: Uuid,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub token_version: i32,
}

impl AuthenticatedApplication {
    /// Periksa apakah aplikasi pemanggil memiliki scope `required` (atau wildcard `*`).
    #[must_use]
    pub fn has_scope(&self, required: &str) -> bool {
        self.scopes.iter().any(|s| s == required || s == "*")
    }
}

#[derive(Debug)]
pub enum AppAuthError {
    UnsupportedGrantType,
    InvalidClient,
    ScopeDenied(String),
    InvalidToken,
    TokenRevoked,
    Validation(String),
    NotFound,
    Internal(laravel::Error),
}

impl fmt::Display for AppAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedGrantType => f.write_str("grant_type harus bernilai client_credentials."),
            Self::InvalidClient => f.write_str("Kredensial aplikasi tidak valid atau telah dicabut."),
            Self::ScopeDenied(scope) => write!(f, "Token tidak memiliki scope {scope}."),
            Self::InvalidToken => f.write_str("Token autentikasi tidak valid atau telah kedaluwarsa."),
            Self::TokenRevoked => f.write_str("Token autentikasi telah dicabut atau tidak lagi berlaku."),
            Self::Validation(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("Aplikasi atau kredensial tidak ditemukan."),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for AppAuthError {}

impl From<laravel::Error> for AppAuthError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

fn validate_app_code(code: &str) -> Result<String, AppAuthError> {
    let trimmed = code.trim();
    if !(2..=64).contains(&trimmed.len()) {
        return Err(AppAuthError::Validation(
            "Kode aplikasi harus 2 hingga 64 karakter.".to_owned(),
        ));
    }
    let bytes = trimmed.as_bytes();
    let valid_chars = bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    let valid_ends = bytes[0].is_ascii_alphanumeric() && bytes[bytes.len() - 1].is_ascii_alphanumeric();
    if !valid_chars || !valid_ends {
        return Err(AppAuthError::Validation(
            "Kode aplikasi hanya boleh berisi huruf kecil, angka, dan tanda hubung.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn normalize_scopes(scopes: Vec<String>) -> Result<Vec<String>, AppAuthError> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::with_capacity(scopes.len());
    for scope in scopes {
        let trimmed = scope.trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
            return Err(AppAuthError::Validation(
                "Nama scope tidak boleh kosong atau mengandung spasi.".to_owned(),
            ));
        }
        if seen.insert(trimmed.to_owned()) {
            normalized.push(trimmed.to_owned());
        }
    }
    Ok(normalized)
}

fn random_hex_suffix(byte_len: usize) -> String {
    let mut bytes = vec![0_u8; byte_len];
    rand::fill(&mut bytes[..]);
    let mut hex = String::with_capacity(byte_len * 2);
    for b in bytes {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn generate_client_secret() -> String {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes);
    format!("hub_sec_{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// Daftarkan aplikasi baru ke registri HUB.
pub async fn register_application(
    input: RegisterApplicationInput,
) -> Result<ApplicationRecord, AppAuthError> {
    let code = validate_app_code(&input.code)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppAuthError::Validation("Nama aplikasi wajib diisi.".to_owned()));
    }
    let owner_unit = input.owner_unit.trim();
    if owner_unit.is_empty() {
        return Err(AppAuthError::Validation("Unit pemilik wajib diisi.".to_owned()));
    }
    let description = input
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());

    let record = application::insert(Uuid::now_v7(), &code, name, owner_unit, description).await?;
    Ok(record)
}

/// Ubah status aplikasi (`active`, `suspended`, `archived`).
pub async fn update_application_status(
    application_id: Uuid,
    status: &str,
) -> Result<ApplicationRecord, AppAuthError> {
    if !matches!(status, "active" | "suspended" | "archived") {
        return Err(AppAuthError::Validation(
            "Status aplikasi tidak valid.".to_owned(),
        ));
    }
    application::update_status(application_id, status)
        .await?
        .ok_or(AppAuthError::NotFound)
}

/// Perbarui daftar `redirect_uris` aplikasi (validasi `https://` atau `http://localhost` / `127.0.0.1`, tanpa wildcard, ADR-014).
pub async fn update_application_redirect_uris(
    application_id: Uuid,
    redirect_uris: Vec<String>,
) -> Result<ApplicationRecord, AppAuthError> {
    let mut cleaned = Vec::with_capacity(redirect_uris.len());
    let mut seen = HashSet::with_capacity(redirect_uris.len());

    for raw in redirect_uris {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains('*') {
            return Err(AppAuthError::Validation(
                "redirect_uri tidak boleh mengandung wildcard (*).".to_owned(),
            ));
        }
        let allowed_scheme = trimmed.starts_with("https://")
            || trimmed.starts_with("http://localhost")
            || trimmed.starts_with("http://127.0.0.1");
        if !allowed_scheme {
            return Err(AppAuthError::Validation(format!(
                "redirect_uri `{trimmed}` wajib memakai skema https:// (kecuali localhost/127.0.0.1)."
            )));
        }
        if seen.insert(trimmed.to_owned()) {
            cleaned.push(trimmed.to_owned());
        }
    }

    application::update_redirect_uris(application_id, &cleaned)
        .await?
        .ok_or(AppAuthError::NotFound)
}

/// Terbitkan kredensial mesin (`client_id` + `client_secret` sekali tampil) untuk aplikasi.
pub async fn issue_credential(
    input: IssueCredentialInput,
) -> Result<IssuedCredential, AppAuthError> {
    let app = application::find_by_id(input.application_id)
        .await?
        .ok_or(AppAuthError::NotFound)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppAuthError::Validation(
            "Nama kredensial wajib diisi.".to_owned(),
        ));
    }
    let scopes = normalize_scopes(input.scopes)?;

    let client_id = format!("hub_{}_{}", app.code, random_hex_suffix(8));
    let client_secret = generate_client_secret();
    let secret_hash = laravel::hash::make(&client_secret).await?;

    let credential = application_credential::insert(
        Uuid::now_v7(),
        app.id,
        name,
        &client_id,
        secret_hash.as_str(),
        &scopes,
        input.expires_at,
    )
    .await?;

    Ok(IssuedCredential {
        credential,
        client_secret,
    })
}

/// Cabut kredensial dan naikkan `token_version` agar seluruh token aktif langsung gugur.
pub async fn revoke_credential(
    credential_id: Uuid,
) -> Result<ApplicationCredentialRecord, AppAuthError> {
    application_credential::revoke(credential_id)
        .await?
        .ok_or(AppAuthError::NotFound)
}

/// Perbarui daftar scope kredensial dan naikkan `token_version`.
pub async fn update_credential_scopes(
    credential_id: Uuid,
    scopes: Vec<String>,
) -> Result<ApplicationCredentialRecord, AppAuthError> {
    let normalized = normalize_scopes(scopes)?;
    application_credential::update_scopes(credential_id, &normalized)
        .await?
        .ok_or(AppAuthError::NotFound)
}

/// Tukar `client_id` + `client_secret` menjadi JWT `access_token` (`client_credentials`).
pub async fn exchange_client_credentials(
    grant_type: &str,
    client_id: &str,
    client_secret: &str,
    requested_scope: Option<&str>,
) -> Result<IssuedAppToken, AppAuthError> {
    if grant_type != "client_credentials" {
        return Err(AppAuthError::UnsupportedGrantType);
    }

    let Some(record) = application_credential::find_with_application_by_client_id(client_id).await?
    else {
        return Err(AppAuthError::InvalidClient);
    };

    let now: Timestamp = laravel::now().into();
    if record.application_status != "active"
        || record.credential.revoked_at.is_some()
        || record
            .credential
            .expires_at
            .is_some_and(|exp| exp <= now)
    {
        return Err(AppAuthError::InvalidClient);
    }

    if !laravel::hash::check(client_secret, &record.credential.secret_hash).await {
        return Err(AppAuthError::InvalidClient);
    }

    let granted_scopes = resolve_granted_scopes(&record.credential.scopes, requested_scope)?;
    application_credential::touch_last_used(record.credential.id).await?;

    let scope_str = granted_scopes.join(" ");
    let iat = now.as_second();
    let claims = AppTokenClaims {
        typ: "app".to_owned(),
        sub: record.credential.client_id.clone(),
        app_id: record.credential.application_id,
        app_code: record.application_code,
        cred_id: record.credential.id,
        scope: scope_str.clone(),
        token_version: record.credential.token_version,
        iat,
        exp: iat + APP_TOKEN_TTL_SECS,
    };

    let access_token = encode_app_token(&claims)
        .map_err(|err| AppAuthError::Internal(laravel::Error::msg(err.to_string())))?;

    Ok(IssuedAppToken {
        access_token,
        token_type: "Bearer",
        expires_in: APP_TOKEN_TTL_SECS,
        scope: scope_str,
    })
}

fn resolve_granted_scopes(
    allowed_scopes: &[String],
    requested_scope: Option<&str>,
) -> Result<Vec<String>, AppAuthError> {
    let Some(raw) = requested_scope.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(allowed_scopes.to_vec());
    };

    let has_wildcard = allowed_scopes.iter().any(|s| s == "*");
    let mut seen = HashSet::new();
    let mut granted = Vec::new();

    for req in raw.split_ascii_whitespace() {
        if !has_wildcard && !allowed_scopes.iter().any(|s| s == req) {
            return Err(AppAuthError::ScopeDenied(req.to_owned()));
        }
        if seen.insert(req.to_owned()) {
            granted.push(req.to_owned());
        }
    }

    Ok(granted)
}

/// Validasi bearer JWT secara kriptografis sekaligus verifikasi status pencabutan di DB.
pub async fn authenticate_bearer_token(
    token: &str,
) -> Result<AuthenticatedApplication, AppAuthError> {
    let now: Timestamp = laravel::now().into();
    let claims = decode_app_token(token, now.as_second()).map_err(|_| AppAuthError::InvalidToken)?;

    let Some(record) = application_credential::find_with_application_by_id(claims.cred_id).await?
    else {
        return Err(AppAuthError::TokenRevoked);
    };

    if record.credential.client_id != claims.sub
        || record.credential.application_id != claims.app_id
        || record.application_status != "active"
        || record.credential.revoked_at.is_some()
        || record
            .credential
            .expires_at
            .is_some_and(|exp| exp <= now)
        || record.credential.token_version != claims.token_version
    {
        return Err(AppAuthError::TokenRevoked);
    }

    application_credential::touch_last_used_if_stale(record.credential.id).await?;

    Ok(AuthenticatedApplication {
        application_id: record.credential.application_id,
        application_code: record.application_code,
        application_name: record.application_name,
        credential_id: record.credential.id,
        client_id: record.credential.client_id,
        scopes: claims.scopes(),
        token_version: claims.token_version,
    })
}
