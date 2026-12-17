//! Use case autentikasi admin portal HUB: SSO SIM-ASN + Break-Glass (ADR-012, T21).

use std::fmt::{self, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db::{self, Json};
use laravel::http::client::Client;
use laravel::session::Session;
use laravel::time::ToSpan as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::actions::credentials::{CredentialActionError, open_active_credential};
use crate::crypto::CredentialBox;
use crate::models::hub_admin::{self, HubAdmin, VALID_ROLES};
use crate::models::integration::{self, Integration};

/// Kunci session untuk menyimpan ID admin portal yang sedang masuk.
pub const PORTAL_ADMIN_SESSION_KEY: &str = "portal_admin_id";

/// Kunci session sementara untuk state & PKCE alur SSO portal.
pub const PORTAL_SSO_SESSION_KEY: &str = "portal_sso_pending";

/// Pesan penolakan standar bagi pengguna SIM-ASN yang belum terdaftar di `hub_admins` (Bagian N.3).
pub const UNREGISTERED_ADMIN_MESSAGE: &str = "Akun belum terdaftar di HUB";

/// Identitas admin portal yang telah terautentikasi (dibagikan ke Inertia sebagai `portal_admin`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthenticatedPortalAdmin {
    pub id: Uuid,
    pub sim_asn_user_id: Option<String>,
    pub email: Option<String>,
    pub display_name: String,
    pub role: String,
    pub is_break_glass: bool,
}

impl From<&HubAdmin> for AuthenticatedPortalAdmin {
    fn from(admin: &HubAdmin) -> Self {
        Self {
            id: admin.id,
            sim_asn_user_id: admin.sim_asn_user_id.clone(),
            email: admin.email.clone(),
            display_name: admin.display_name.clone(),
            role: admin.role.clone(),
            is_break_glass: admin.is_break_glass,
        }
    }
}

impl AuthenticatedPortalAdmin {
    #[must_use]
    pub fn has_role(&self, role: &str) -> bool {
        self.role == role
    }

    #[must_use]
    pub fn has_any_role(&self, roles: &[&str]) -> bool {
        roles.iter().any(|r| self.role == *r)
    }

    #[must_use]
    pub fn can_manage_applications(&self) -> bool {
        self.role == "hub_admin"
    }

    #[must_use]
    pub fn can_operate_integrations(&self) -> bool {
        matches!(self.role.as_str(), "hub_admin" | "hub_operator")
    }

    #[must_use]
    pub fn can_view_audit(&self) -> bool {
        matches!(
            self.role.as_str(),
            "hub_admin" | "hub_operator" | "hub_auditor"
        )
    }
}

/// State sementara yang disimpan di session selama delegasi SSO SIM-ASN portal.
#[derive(Clone, Serialize, Deserialize)]
pub struct PendingPortalSso {
    pub state: String,
    pub code_verifier: String,
    pub redirect_uri: String,
}

/// Konfigurasi OAuth SIM-ASN yang dimuat dari tabel `integrations` + `credentials` terenkripsi.
#[derive(Clone)]
pub(crate) struct SimAsnOAuthConfig {
    pub integration: Integration,
    pub base_url: String,
    pub authorize_path: String,
    pub token_path: String,
    pub userinfo_path: String,
    /// URL callback tetap yang terdaftar di OAuth client SIM-ASN (bila diisi).
    pub callback_url: Option<String>,
    pub client_id: String,
    pub client_secret: String,
    pub scope: String,
    pub use_pkce: bool,
    pub timeout_ms: i64,
}

impl fmt::Debug for SimAsnOAuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SimAsnOAuthConfig")
            .field("integration_id", &self.integration.id)
            .field("base_url", &self.base_url)
            .field("authorize_path", &self.authorize_path)
            .field("token_path", &self.token_path)
            .field("userinfo_path", &self.userinfo_path)
            .field("callback_url", &self.callback_url)
            .field("client_id", &self.client_id)
            .field("client_secret", &"[redacted]")
            .field("scope", &self.scope)
            .field("use_pkce", &self.use_pkce)
            .finish()
    }
}

impl SimAsnOAuthConfig {
    pub(crate) fn join_url(&self, path: &str) -> String {
        if path.starts_with("https://") || path.starts_with("http://") {
            path.to_owned()
        } else if path.starts_with('/') {
            format!("{}{}", self.base_url, path)
        } else {
            format!("{}/{}", self.base_url, path)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimAsnUserProfile {
    pub sim_asn_user_id: String,
    pub email: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub display_name: String,
    pub employee_external_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateBreakGlassAdminInput {
    pub email: String,
    pub display_name: String,
    pub role: String,
    pub password: String,
}

#[derive(Debug)]
pub enum PortalAuthError {
    NotConfigured(String),
    InvalidState,
    UpstreamError(String),
    UnregisteredOrSuspended,
    InvalidBreakGlassCredentials,
    Validation(String),
    Internal(laravel::Error),
}

impl fmt::Display for PortalAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(msg) => write!(f, "Integrasi SSO SIM-ASN belum siap: {msg}"),
            Self::InvalidState => f.write_str("Sesi atau parameter state SSO tidak valid."),
            Self::UpstreamError(msg) => write!(f, "Gagal berkomunikasi dengan SIM-ASN: {msg}"),
            Self::UnregisteredOrSuspended => f.write_str(UNREGISTERED_ADMIN_MESSAGE),
            Self::InvalidBreakGlassCredentials => {
                f.write_str("Email atau kata sandi break-glass tidak valid.")
            }
            Self::Validation(msg) => f.write_str(msg),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for PortalAuthError {}

impl From<laravel::Error> for PortalAuthError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

pub(crate) fn random_url_safe(byte_len: usize) -> String {
    let mut bytes = vec![0_u8; byte_len];
    rand::fill(&mut bytes[..]);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn percent_encode(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

pub(crate) fn append_query_params(base: &str, params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return base.to_owned();
    }
    let (without_fragment, fragment) = match base.split_once('#') {
        Some((head, frag)) => (head, Some(frag)),
        None => (base, None),
    };
    let mut out = String::from(without_fragment);
    let mut has_query = without_fragment.contains('?');
    for (k, v) in params {
        if has_query {
            out.push('&');
        } else {
            out.push('?');
            has_query = true;
        }
        out.push_str(&percent_encode(k));
        out.push('=');
        out.push_str(&percent_encode(v));
    }
    if let Some(frag) = fragment {
        out.push('#');
        out.push_str(frag);
    }
    out
}

fn config_str<'a>(config: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        config
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    })
}

/// Muat konfigurasi integrasi `sim-asn` dan dekripsi `client_secret` dari database (ADR-005).
///
/// Tidak pernah membaca kredensial SIM-ASN dari `.env`.
pub(crate) async fn load_sim_asn_oauth_config() -> Result<SimAsnOAuthConfig, PortalAuthError> {
    let integration = match integration::find_by_code("sim-asn").await? {
        Some(row) if row.application_id.is_none() => row,
        _ => {
            let row = db::query!(
                "SELECT id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config, created_at, updated_at
                 FROM integrations
                 WHERE adapter_key = 'sim_asn'
                   AND application_id IS NULL
                 ORDER BY created_at ASC
                 LIMIT 1"
            )
            .select_one()
            .await?;

            let Some(row) = row else {
                return Err(PortalAuthError::NotConfigured(
                    "entri integrasi sim-asn belum dibuat".to_owned(),
                ));
            };
            Integration {
                id: row.try_get("id")?,
                application_id: row.try_get("application_id")?,
                adapter_key: row.try_get("adapter_key")?,
                code: row.try_get("code")?,
                name: row.try_get("name")?,
                category: row.try_get("category")?,
                base_url: row.try_get("base_url")?,
                auth_type: row.try_get("auth_type")?,
                status: row.try_get("status")?,
                timeout_ms: row.try_get("timeout_ms")?,
                retry_policy: row.try_get("retry_policy")?,
                config: row.try_get("config")?,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
            }
        }
    };

    if integration.status != "active" {
        return Err(PortalAuthError::NotConfigured(format!(
            "integrasi sim-asn berstatus {}",
            integration.status
        )));
    }

    let base_url = integration
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| config_str(&integration.config, &["base_url"]))
        .ok_or_else(|| {
            PortalAuthError::NotConfigured("base_url SIM-ASN belum dikonfigurasi".to_owned())
        })?
        .trim_end_matches('/')
        .to_owned();

    if !base_url.starts_with("https://") && !base_url.starts_with("http://") {
        return Err(PortalAuthError::NotConfigured(
            "base_url SIM-ASN tidak valid".to_owned(),
        ));
    }

    let crypto_box = CredentialBox::from_config()
        .map_err(|err| PortalAuthError::NotConfigured(format!("kunci enkripsi: {err}")))?;

    // `client_id` boleh berada di config JSON atau tersimpan sebagai kredensial slot `client_id`
    // (form kredensial portal menyimpan client_id & client_secret sebagai slot).
    let client_id = match config_str(&integration.config, &["oauth_client_id", "client_id"]) {
        Some(v) => v.to_owned(),
        None => open_active_credential(&crypto_box, integration.id, "client_id")
            .await
            .map_err(|_| {
                PortalAuthError::NotConfigured(
                    "client_id SIM-ASN belum dikonfigurasi (isi config `client_id` atau kredensial slot `client_id`)"
                        .to_owned(),
                )
            })?,
    };

    let client_secret = match open_active_credential(
        &crypto_box,
        integration.id,
        "oauth_client_secret",
    )
    .await
    {
        Ok(secret) => secret,
        Err(CredentialActionError::NotFound) => {
            open_active_credential(&crypto_box, integration.id, "client_secret")
                .await
                .map_err(|_| {
                    PortalAuthError::NotConfigured(
                        "client_secret SIM-ASN belum tersimpan di credentials".to_owned(),
                    )
                })?
        }
        Err(err) => {
            return Err(PortalAuthError::NotConfigured(format!(
                "gagal membuka kredensial SIM-ASN: {err}"
            )));
        }
    };

    let authorize_path =
        config_str(&integration.config, &["oauth_authorize_path", "authorize_path"])
            .unwrap_or("/oauth/authorize")
            .to_owned();
    let token_path = config_str(&integration.config, &["oauth_token_path", "token_path"])
        .unwrap_or("/oauth/token")
        .to_owned();
    let userinfo_path =
        config_str(&integration.config, &["oauth_userinfo_path", "userinfo_path"])
            .unwrap_or("/api/me")
            .to_owned();
    let scope = config_str(
        &integration.config,
        &["oauth_scope", "sso_scope", "scope"],
    )
    .unwrap_or("openid profile email")
    .to_owned();

    let callback_url = config_str(
        &integration.config,
        &["oauth_callback_url", "callback_url", "redirect_uri"],
    )
    .map(str::to_owned);

    // PKCE hanya dikirim bila server OAuth benar-benar menyimpan `code_challenge`.
    // Frontend SIM-ASN tidak meneruskan `code_challenge` ke `/oauth/authorize`, sehingga
    // mengirim `code_verifier` saat token exchange ditolak (`invalid_request`).
    let use_pkce = integration
        .config
        .get("oauth_use_pkce")
        .or_else(|| integration.config.get("use_pkce"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let timeout_ms = i64::from(integration.timeout_ms.max(1000));

    Ok(SimAsnOAuthConfig {
        integration,
        base_url,
        authorize_path,
        token_path,
        userinfo_path,
        callback_url,
        client_id,
        client_secret,
        scope,
        use_pkce,
        timeout_ms,
    })
}

/// Periksa apakah SSO SIM-ASN sudah terkonfigurasi aktif di DB (untuk `sso_ready` di `/masuk`).
pub async fn is_sso_ready() -> bool {
    load_sim_asn_oauth_config().await.is_ok()
}

fn value_as_non_empty_string(val: Option<&Value>) -> Option<String> {
    let val = val?;
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn parse_sim_asn_profile(payload: &Value) -> Result<SimAsnUserProfile, PortalAuthError> {
    let root = payload
        .get("data")
        .filter(|v| v.is_object())
        .unwrap_or(payload);

    let sim_asn_user_id = value_as_non_empty_string(root.get("id"))
        .or_else(|| value_as_non_empty_string(root.get("sub")))
        .or_else(|| value_as_non_empty_string(root.get("user_id")))
        .ok_or_else(|| {
            PortalAuthError::UpstreamError("profil SIM-ASN tidak memuat id pengguna".to_owned())
        })?;

    let email = value_as_non_empty_string(root.get("email"));
    let given_name = value_as_non_empty_string(root.get("given_name"));
    let family_name = value_as_non_empty_string(root.get("family_name"));

    let display_name = value_as_non_empty_string(root.get("full_name"))
        .or_else(|| value_as_non_empty_string(root.get("nama_lengkap")))
        .or_else(|| value_as_non_empty_string(root.get("name")))
        .or_else(|| value_as_non_empty_string(root.get("nama")))
        .or_else(|| value_as_non_empty_string(root.get("display_name")))
        .or_else(|| match (given_name.as_deref(), family_name.as_deref()) {
            (Some(g), Some(f)) => Some(format!("{g} {f}")),
            (Some(g), None) => Some(g.to_owned()),
            (None, Some(f)) => Some(f.to_owned()),
            (None, None) => None,
        })
        .or_else(|| email.clone())
        .unwrap_or_else(|| sim_asn_user_id.clone());

    let employee_external_id = value_as_non_empty_string(root.get("employee_external_id"))
        .or_else(|| value_as_non_empty_string(root.get("pegawai_id")))
        .or_else(|| {
            root.get("pegawai")
                .and_then(|peg| value_as_non_empty_string(peg.get("id")))
        });

    Ok(SimAsnUserProfile {
        sim_asn_user_id,
        email,
        given_name,
        family_name,
        display_name,
        employee_external_id,
    })
}

/// Potong body respons upstream agar pesan galat tetap ringkas.
///
/// Respons galat OAuth hanya memuat kode/deskripsi galat sehingga aman dicatat di audit.
fn redacted_response_snippet(body: &str) -> String {
    const MAX: usize = 300;
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "(body kosong)".to_owned();
    }
    let snippet: String = trimmed.chars().take(MAX).collect();
    if trimmed.chars().count() > MAX {
        format!("{snippet}…")
    } else {
        snippet
    }
}

/// Body token exchange SIM-ASN; `code_verifier` hanya dikirim saat alur memakai PKCE.
fn token_body<'a>(
    cfg: &'a SimAsnOAuthConfig,
    code: &'a str,
    redirect_uri: &'a str,
    code_verifier: &'a str,
) -> Value {
    let mut body = json!({
        "grant_type": "authorization_code",
        "client_id": cfg.client_id,
        "client_secret": cfg.client_secret,
        "code": code,
        "redirect_uri": redirect_uri,
        "scope": cfg.scope,
    });
    if !code_verifier.trim().is_empty() {
        body["code_verifier"] = Value::String(code_verifier.to_owned());
    }
    body
}

/// Tukar authorization code di SIM-ASN `/oauth/token` dan ambil profil pengguna SIM-ASN.
pub(crate) async fn exchange_sim_asn_code_for_profile(
    cfg: &SimAsnOAuthConfig,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> Result<SimAsnUserProfile, PortalAuthError> {
    let http = Client::new();
    let token_url = cfg.join_url(&cfg.token_path);
    let resp = http
        .post(&token_url)
        .accept_json()
        .timeout(cfg.timeout_ms.milliseconds())
        // Samakan dengan `sim-asn-php-client`: body JSON + `scope`, tanpa PKCE.
        .json(token_body(cfg, code, redirect_uri, code_verifier))
        .await
        .map_err(|err| PortalAuthError::UpstreamError(err.to_string()))?;

    if !resp.successful() {
        return Err(PortalAuthError::UpstreamError(format!(
            "token endpoint mengembalikan status {}: {}",
            resp.status().as_u16(),
            redacted_response_snippet(&resp.text())
        )));
    }

    let token_json: Value = resp.json().map_err(|err| {
        PortalAuthError::UpstreamError(format!("respons token bukan JSON valid: {err}"))
    })?;
    let access_token = token_json
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            PortalAuthError::UpstreamError("respons token tidak memuat access_token".to_owned())
        })?;

    let userinfo_url = cfg.join_url(&cfg.userinfo_path);
    let user_resp = http
        .get(&userinfo_url)
        .token(access_token)
        .accept_json()
        .timeout(cfg.timeout_ms.milliseconds())
        .await
        .map_err(|err| PortalAuthError::UpstreamError(err.to_string()))?;

    if !user_resp.successful() {
        return Err(PortalAuthError::UpstreamError(format!(
            "endpoint profil SIM-ASN mengembalikan status {}: {}",
            user_resp.status().as_u16(),
            redacted_response_snippet(&user_resp.text())
        )));
    }

    let profile_json: Value = user_resp.json().map_err(|err| {
        PortalAuthError::UpstreamError(format!("profil SIM-ASN bukan JSON valid: {err}"))
    })?;
    parse_sim_asn_profile(&profile_json)
}

#[allow(clippy::too_many_arguments)]
pub async fn record_portal_audit(
    actor_type: &str,
    actor_id: Option<&str>,
    action: &str,
    target_type: &str,
    target_id: &str,
    changes: Option<Value>,
    ip: Option<&str>,
    correlation_id: Option<&str>,
) -> laravel::Result<()> {
    let changes_json = changes.map(Json);
    let ip_clean = ip.map(str::trim).filter(|s| !s.is_empty());
    db::query!(
        "INSERT INTO audit_events
         (actor_type, actor_id, action, target_type, target_id, changes, ip, correlation_id)
         VALUES ({actor_type}, {actor_id}, {action}, {target_type}, {target_id}, {changes_json}, CAST({ip_clean} AS inet), {correlation_id})"
    )
    .insert()
    .await?;

    Ok(())
}

/// Mulai alur SSO SIM-ASN untuk admin portal (buat `state` + PKCE `S256` di session, kembalikan URL redirect).
pub async fn begin_portal_sso(
    session: &Session,
    fallback_callback_url: &str,
) -> Result<String, PortalAuthError> {
    let cfg = load_sim_asn_oauth_config().await?;
    let callback_url = cfg
        .callback_url
        .as_deref()
        .unwrap_or(fallback_callback_url)
        .to_owned();
    let state = random_url_safe(32);
    let (code_verifier, code_challenge) = if cfg.use_pkce {
        let verifier = random_url_safe(32);
        let challenge = pkce_s256_challenge(&verifier);
        (verifier, Some(challenge))
    } else {
        (String::new(), None)
    };

    session.put(
        PORTAL_SSO_SESSION_KEY,
        PendingPortalSso {
            state: state.clone(),
            code_verifier,
            redirect_uri: callback_url.clone(),
        },
    );

    let authorize_base = cfg.join_url(&cfg.authorize_path);
    let mut params: Vec<(&str, &str)> = vec![
        ("client_id", &cfg.client_id),
        ("redirect_uri", &callback_url),
        ("response_type", "code"),
        ("scope", &cfg.scope),
        ("state", &state),
    ];
    if let Some(challenge) = code_challenge.as_deref() {
        params.push(("code_challenge", challenge));
        params.push(("code_challenge_method", "S256"));
    }
    Ok(append_query_params(&authorize_base, &params))
}

/// Selesaikan callback SSO SIM-ASN: validasi state, tukar code, cek `hub_admins`, buat sesi, catat audit.
pub async fn complete_portal_sso(
    session: &Session,
    code: Option<&str>,
    state: Option<&str>,
    error: Option<&str>,
    ip: Option<&str>,
    correlation_id: Option<&str>,
) -> Result<AuthenticatedPortalAdmin, PortalAuthError> {
    let pending: Option<PendingPortalSso> = session.pull(PORTAL_SSO_SESSION_KEY);
    let Some(pending) = pending else {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.sso_login_failed",
            "hub_admin",
            "unknown",
            Some(json!({ "auth_method": "sim_asn_sso", "reason": "missing_session_state" })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidState);
    };

    if error.is_some_and(|e| !e.trim().is_empty()) {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.sso_login_failed",
            "hub_admin",
            "unknown",
            Some(json!({ "auth_method": "sim_asn_sso", "reason": "upstream_error" })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidState);
    }

    let Some(incoming_state) = state.map(str::trim).filter(|s| !s.is_empty()) else {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.sso_login_failed",
            "hub_admin",
            "unknown",
            Some(json!({ "auth_method": "sim_asn_sso", "reason": "missing_state" })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidState);
    };

    if !constant_time_eq(&pending.state, incoming_state) {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.sso_login_failed",
            "hub_admin",
            "unknown",
            Some(json!({ "auth_method": "sim_asn_sso", "reason": "state_mismatch" })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidState);
    }

    let Some(code) = code.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(PortalAuthError::InvalidState);
    };

    let cfg = load_sim_asn_oauth_config().await?;
    let profile = match exchange_sim_asn_code_for_profile(
        &cfg,
        code,
        &pending.redirect_uri,
        &pending.code_verifier,
    )
    .await
    {
        Ok(profile) => profile,
        Err(PortalAuthError::UpstreamError(detail)) => {
            let _ = record_portal_audit(
                "hub_admin",
                None,
                "portal_admin.sso_login_failed",
                "hub_admin",
                "unknown",
                Some(json!({
                    "auth_method": "sim_asn_sso",
                    "reason": "upstream_error",
                    "detail": detail,
                    "token_path": cfg.token_path,
                    "userinfo_path": cfg.userinfo_path,
                })),
                ip,
                correlation_id,
            )
            .await;
            return Err(PortalAuthError::UpstreamError(detail));
        }
        Err(err) => return Err(err),
    };

    let Some(admin) = hub_admin::find_by_sim_asn_user_id(&profile.sim_asn_user_id).await? else {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.sso_login_failed",
            "hub_admin",
            "unregistered",
            Some(json!({
                "auth_method": "sim_asn_sso",
                "reason": "not_registered",
                "sim_asn_user_id": profile.sim_asn_user_id,
                "email": profile.email,
                "display_name": profile.display_name,
            })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::UnregisteredOrSuspended);
    };

    if !admin.is_active() {
        let admin_id_str = admin.id.to_string();
        let _ = record_portal_audit(
            "hub_admin",
            Some(&admin_id_str),
            "portal_admin.sso_login_failed",
            "hub_admin",
            &admin_id_str,
            Some(json!({ "auth_method": "sim_asn_sso", "reason": "suspended" })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::UnregisteredOrSuspended);
    }

    let updated = hub_admin::touch_last_login(admin.id)
        .await?
        .unwrap_or(admin);
    let _ = session.regenerate();
    session.put(PORTAL_ADMIN_SESSION_KEY, updated.id.to_string());

    let admin_id_str = updated.id.to_string();
    record_portal_audit(
        "hub_admin",
        Some(&admin_id_str),
        "portal_admin.sso_login",
        "hub_admin",
        &admin_id_str,
        Some(json!({
            "auth_method": "sim_asn_sso",
            "outcome": "success",
            "role": updated.role,
        })),
        ip,
        correlation_id,
    )
    .await?;

    Ok(AuthenticatedPortalAdmin::from(&updated))
}

/// Autentikasi darurat `break-glass` (hanya `is_break_glass = true` dan `status = 'active'`).
///
/// Wajib mencatat `audit_events` baik untuk login berhasil maupun gagal.
pub async fn login_break_glass(
    session: &Session,
    email: &str,
    password: &str,
    ip: Option<&str>,
    correlation_id: Option<&str>,
) -> Result<AuthenticatedPortalAdmin, PortalAuthError> {
    let email_trimmed = email.trim();
    if email_trimmed.is_empty() || password.is_empty() {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.break_glass_login_failed",
            "hub_admin",
            "unknown",
            Some(json!({
                "auth_method": "break_glass",
                "outcome": "failed",
                "reason": "missing_credentials",
            })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidBreakGlassCredentials);
    }

    let admin_opt = hub_admin::find_break_glass_by_email(email_trimmed).await?;
    let Some(admin) = admin_opt else {
        let _ = record_portal_audit(
            "hub_admin",
            None,
            "portal_admin.break_glass_login_failed",
            "hub_admin",
            email_trimmed,
            Some(json!({
                "auth_method": "break_glass",
                "outcome": "failed",
                "reason": "account_not_found",
            })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidBreakGlassCredentials);
    };

    let admin_id_str = admin.id.to_string();
    if !admin.is_break_glass || !admin.is_active() {
        let _ = record_portal_audit(
            "hub_admin",
            Some(&admin_id_str),
            "portal_admin.break_glass_login_failed",
            "hub_admin",
            &admin_id_str,
            Some(json!({
                "auth_method": "break_glass",
                "outcome": "failed",
                "reason": "inactive_or_non_break_glass",
            })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidBreakGlassCredentials);
    }

    let Some(password_hash) = admin.password_hash.as_deref() else {
        return Err(PortalAuthError::InvalidBreakGlassCredentials);
    };

    if !laravel::hash::check(password, password_hash).await {
        let _ = record_portal_audit(
            "hub_admin",
            Some(&admin_id_str),
            "portal_admin.break_glass_login_failed",
            "hub_admin",
            &admin_id_str,
            Some(json!({
                "auth_method": "break_glass",
                "outcome": "failed",
                "reason": "invalid_password",
            })),
            ip,
            correlation_id,
        )
        .await;
        return Err(PortalAuthError::InvalidBreakGlassCredentials);
    }

    let updated = hub_admin::touch_last_login(admin.id)
        .await?
        .unwrap_or(admin);
    let _ = session.regenerate();
    session.put(PORTAL_ADMIN_SESSION_KEY, updated.id.to_string());

    record_portal_audit(
        "hub_admin",
        Some(&admin_id_str),
        "portal_admin.break_glass_login",
        "hub_admin",
        &admin_id_str,
        Some(json!({
            "auth_method": "break_glass",
            "outcome": "success",
            "is_break_glass": true,
            "role": updated.role,
        })),
        ip,
        correlation_id,
    )
    .await?;

    Ok(AuthenticatedPortalAdmin::from(&updated))
}

/// Keluar dari sesi admin portal dan catat `audit_events`.
pub async fn logout_portal_admin(
    session: &Session,
    ip: Option<&str>,
    correlation_id: Option<&str>,
) -> laravel::Result<()> {
    if let Some(admin) = resolve_session_admin(session).await {
        let admin_id_str = admin.id.to_string();
        record_portal_audit(
            "hub_admin",
            Some(&admin_id_str),
            "portal_admin.logout",
            "hub_admin",
            &admin_id_str,
            Some(json!({ "outcome": "success" })),
            ip,
            correlation_id,
        )
        .await?;
    }
    session.forget(PORTAL_ADMIN_SESSION_KEY);
    let _ = session.invalidate();
    Ok(())
}

/// Selesaikan admin aktif dari session saat ini (dipakai middleware & Inertia shared props).
pub async fn resolve_session_admin(session: &Session) -> Option<AuthenticatedPortalAdmin> {
    let raw_id = session.get::<String>(PORTAL_ADMIN_SESSION_KEY)?;
    let admin_id = Uuid::parse_str(raw_id.trim()).ok()?;
    let admin = hub_admin::find_by_id(admin_id).await.ok().flatten()?;
    if !admin.is_active() {
        return None;
    }
    Some(AuthenticatedPortalAdmin::from(&admin))
}

/// Buat akun admin darurat `break-glass` (untuk CLI `admin:create-break-glass`, ADR-012).
pub async fn create_break_glass_admin(
    input: CreateBreakGlassAdminInput,
) -> Result<HubAdmin, PortalAuthError> {
    let email = input.email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return Err(PortalAuthError::Validation(
            "Email akun break-glass wajib valid.".to_owned(),
        ));
    }

    let display_name = input.display_name.trim();
    if display_name.is_empty() {
        return Err(PortalAuthError::Validation(
            "Nama tampilan akun break-glass wajib diisi.".to_owned(),
        ));
    }

    let role = input.role.trim();
    if !VALID_ROLES.contains(&role) {
        return Err(PortalAuthError::Validation(
            "Role harus salah satu dari hub_admin, hub_operator, atau hub_auditor.".to_owned(),
        ));
    }

    let is_local_dev = matches!(
        std::env::var("APP_ENV")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "local" | "development" | "testing"
    );
    let min_len = if is_local_dev { 8 } else { 12 };
    if input.password.len() < min_len {
        return Err(PortalAuthError::Validation(format!(
            "Kata sandi break-glass minimal {min_len} karakter."
        )));
    }
    if input.password.len() > laravel::hash::MAX_PASSWORD_BYTES {
        return Err(PortalAuthError::Validation(format!(
            "Kata sandi break-glass maksimal {} byte.",
            laravel::hash::MAX_PASSWORD_BYTES
        )));
    }

    if hub_admin::find_break_glass_by_email(&email).await?.is_some() {
        return Err(PortalAuthError::Validation(format!(
            "Akun break-glass dengan email {email} sudah terdaftar."
        )));
    }

    let password_hash = laravel::hash::make(&input.password).await?;
    let admin = hub_admin::insert_break_glass_admin(
        Uuid::now_v7(),
        Some(&email),
        display_name,
        role,
        password_hash.as_str(),
    )
    .await?;

    let admin_id_str = admin.id.to_string();
    record_portal_audit(
        "system",
        None,
        "hub_admin.break_glass_created",
        "hub_admin",
        &admin_id_str,
        Some(json!({
            "role": admin.role,
            "is_break_glass": true,
        })),
        None,
        None,
    )
    .await?;

    Ok(admin)
}
