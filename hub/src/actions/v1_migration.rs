//! Importer idempoten data HUB PHP v1 → HUB Rust v2 (T18, Bagian N.1–N.3).
//!
//! Aturan keamanan wajib:
//! - Tidak pernah mencetak atau menyimpan nilai rahasia plaintext ke stdout, log, maupun laporan.
//! - Data `storage_*` selalu dilewati (ADR-011) dan hanya dihitung pada `skipped_storage_records`.
//! - Password admin v1 (`users.password`) tidak pernah dimigrasi; admin dihubungkan via `sim_asn_user_id`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use laravel::db::{self, Json};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::crypto::{CredentialBox, CryptError};
use crate::models::{application, credential, integration};

#[derive(Debug)]
pub enum V1MigrationError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Crypto(CryptError),
    Validation(String),
    SecretCountMismatch {
        v1_count: usize,
        migrated_count: usize,
    },
    Database(laravel::Error),
}

impl fmt::Display for V1MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "Gagal membaca/menulis berkas migrasi v1: {err}"),
            Self::Json(err) => write!(f, "Format JSON ekspor v1 tidak valid: {err}"),
            Self::Crypto(err) => write!(f, "Gagal mengenkripsi kredensial v1: {err}"),
            Self::Validation(msg) => f.write_str(msg),
            Self::SecretCountMismatch {
                v1_count,
                migrated_count,
            } => write!(
                f,
                "Verifikasi jumlah rahasia gagal: v1_secret_count={v1_count}, migrated_secret_count={migrated_count}"
            ),
            Self::Database(err) => write!(f, "Kesalahan basis data saat migrasi v1: {err}"),
        }
    }
}

impl std::error::Error for V1MigrationError {}

impl From<std::io::Error> for V1MigrationError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for V1MigrationError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

impl From<CryptError> for V1MigrationError {
    fn from(err: CryptError) -> Self {
        Self::Crypto(err)
    }
}

impl From<laravel::Error> for V1MigrationError {
    fn from(err: laravel::Error) -> Self {
        Self::Database(err)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct V1Application {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub client_id: String,
    #[serde(alias = "secret_hash")]
    pub client_secret_hash: String,
    #[serde(default)]
    pub allowed_scopes: Vec<String>,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default = "default_token_version")]
    pub token_version: i32,
    #[serde(default)]
    pub owner_unit: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

const fn default_true() -> bool {
    true
}

const fn default_token_version() -> i32 {
    1
}

#[derive(Debug, Clone, Deserialize)]
pub struct V1Integration {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default)]
    pub adapter_key: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub auth_type: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<i32>,
}

#[derive(Clone, Deserialize)]
pub struct V1IntegrationCredential {
    #[serde(default)]
    pub id: Option<Value>,
    pub integration_id: Uuid,
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default = "default_true")]
    pub is_secret: bool,
}

impl fmt::Debug for V1IntegrationCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("V1IntegrationCredential")
            .field("id", &self.id)
            .field("integration_id", &self.integration_id)
            .field("key", &self.key)
            .field(
                "value",
                if self.is_secret {
                    &"[redacted]"
                } else {
                    &self.value
                },
            )
            .field("is_secret", &self.is_secret)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct V1AuditLog {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub application_id: Option<Uuid>,
    pub service: String,
    pub operation: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub status_code: Option<i32>,
    #[serde(default)]
    pub latency_ms: Option<i32>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

impl V1AuditLog {
    fn id_string(&self) -> Option<String> {
        match &self.id {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        }
    }
}

#[derive(Clone, Deserialize)]
pub struct V1User {
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub uuid: Option<Uuid>,
    /// Field `password` v1 sengaja diabaikan saat migrasi (Bagian N.3).
    #[serde(default, rename = "password")]
    _ignored_password: Option<String>,
}

impl fmt::Debug for V1User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("V1User")
            .field("name", &self.name)
            .field("email", &self.email)
            .field("role", &self.role)
            .field("uuid", &self.uuid)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct SimAsnDirectoryUser {
    #[serde(alias = "id")]
    pub sim_asn_user_id: String,
    pub email: String,
    #[serde(default, alias = "name")]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct V1ExportBundle {
    #[serde(default)]
    pub applications: Vec<V1Application>,
    #[serde(default)]
    pub integrations: Vec<V1Integration>,
    #[serde(default)]
    pub integration_credentials: Vec<V1IntegrationCredential>,
    #[serde(default)]
    pub audit_logs: Vec<V1AuditLog>,
    #[serde(default)]
    pub users: Vec<V1User>,
    #[serde(default, alias = "sim_asn_directory")]
    pub sim_asn_users: Vec<SimAsnDirectoryUser>,
    /// Menangkap seluruh tabel `storage_*` dari ekspor v1 untuk dihitung lalu dilewati (ADR-011).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct V1MigrationOptions {
    pub dry_run: bool,
    pub report_path: Option<PathBuf>,
    pub directory: Vec<SimAsnDirectoryUser>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnmatchedAdmin {
    pub name: String,
    pub email: String,
    pub role: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct V1MigrationReport {
    pub dry_run: bool,
    pub active_key_version: String,
    pub applications_created: usize,
    pub applications_updated: usize,
    pub application_credentials_migrated: usize,
    pub integrations_created: usize,
    pub integrations_updated: usize,
    pub v1_secret_count: usize,
    pub migrated_secret_count: usize,
    pub secret_count_verified: bool,
    pub non_secret_configs_merged: usize,
    pub audit_logs_migrated: usize,
    pub audit_logs_skipped_existing: usize,
    pub admins_migrated: usize,
    pub unmatched_admins: Vec<UnmatchedAdmin>,
    pub skipped_storage_records: usize,
    pub errors: Vec<String>,
}

/// Muat berkas ekspor JSON HUB PHP v1 dari disk.
pub fn load_v1_export(path: &Path) -> Result<V1ExportBundle, V1MigrationError> {
    let raw = std::fs::read_to_string(path)?;
    let bundle: V1ExportBundle = serde_json::from_str(&raw)?;
    Ok(bundle)
}

/// Muat direktori user SIM-ASN opsional (array JSON atau `{ "data": [...] }`).
pub fn load_sim_asn_directory(path: &Path) -> Result<Vec<SimAsnDirectoryUser>, V1MigrationError> {
    let raw = std::fs::read_to_string(path)?;
    let parsed: Value = serde_json::from_str(&raw)?;
    if let Some(arr) = parsed.as_array() {
        return Ok(serde_json::from_value(Value::Array(arr.clone()))?);
    }
    if let Some(arr) = parsed.get("data").and_then(Value::as_array) {
        return Ok(serde_json::from_value(Value::Array(arr.clone()))?);
    }
    if let Some(arr) = parsed.get("users").and_then(Value::as_array) {
        return Ok(serde_json::from_value(Value::Array(arr.clone()))?);
    }
    Err(V1MigrationError::Validation(
        "Format direktori SIM-ASN harus berupa array JSON atau objek dengan field `data`/`users`."
            .to_owned(),
    ))
}

/// Jalankan migrasi v1 dari file ekspor JSON, opsional menulis laporan ke `--report`.
pub async fn run_v1_migration_from_path(
    input_path: &Path,
    crypto_box: &CredentialBox,
    options: &V1MigrationOptions,
) -> Result<V1MigrationReport, V1MigrationError> {
    let bundle = load_v1_export(input_path)?;
    run_v1_migration(&bundle, crypto_box, options).await
}

fn count_storage_records(extra: &BTreeMap<String, Value>) -> usize {
    extra
        .iter()
        .filter(|(k, _)| k.starts_with("storage_"))
        .map(|(_, v)| match v {
            Value::Array(items) => items.len(),
            Value::Object(map) => usize::from(!map.is_empty()),
            Value::Null => 0,
            _ => 1,
        })
        .sum()
}

fn infer_adapter_key(slug: &str, explicit: Option<&str>) -> String {
    if let Some(key) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return key.to_owned();
    }
    match slug.trim().to_ascii_lowercase().as_str() {
        "sim-asn" | "sim_asn" => "sim_asn".to_owned(),
        "si-asn" | "si_asn" => "si_asn".to_owned(),
        "tte" => "tte".to_owned(),
        _ => "generic_rest".to_owned(),
    }
}

fn infer_category(adapter_key: &str, explicit: Option<&str>) -> String {
    if let Some(cat) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return cat.to_owned();
    }
    match adapter_key {
        "sim_asn" | "si_asn" => "directory".to_owned(),
        "tte" => "signature".to_owned(),
        _ => "integration".to_owned(),
    }
}

fn infer_auth_type(adapter_key: &str, explicit: Option<&str>) -> String {
    if let Some(auth) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return auth.to_owned();
    }
    match adapter_key {
        "sim_asn" | "si_asn" => "oauth2_cc".to_owned(),
        "tte" => "bearer".to_owned(),
        _ => "none".to_owned(),
    }
}

fn normalize_admin_role(role: Option<&str>) -> &'static str {
    match role.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("hub_operator" | "operator") => "hub_operator",
        Some("hub_auditor" | "auditor") => "hub_auditor",
        _ => "hub_admin",
    }
}

fn sanitize_ip(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<IpAddr>().ok())
        .map(|ip| ip.to_string())
}

/// Jalankan importer idempoten HUB PHP v1 ke database HUB v2.
pub async fn run_v1_migration(
    bundle: &V1ExportBundle,
    crypto_box: &CredentialBox,
    options: &V1MigrationOptions,
) -> Result<V1MigrationReport, V1MigrationError> {
    let mut report = V1MigrationReport {
        dry_run: options.dry_run,
        active_key_version: crypto_box.active_key_version().to_owned(),
        applications_created: 0,
        applications_updated: 0,
        application_credentials_migrated: 0,
        integrations_created: 0,
        integrations_updated: 0,
        v1_secret_count: 0,
        migrated_secret_count: 0,
        secret_count_verified: false,
        non_secret_configs_merged: 0,
        audit_logs_migrated: 0,
        audit_logs_skipped_existing: 0,
        admins_migrated: 0,
        unmatched_admins: Vec::new(),
        skipped_storage_records: count_storage_records(&bundle.extra),
        errors: Vec::new(),
    };

    if !options.dry_run {
        // Pastikan tabel `adapters` terisi sebelum insert ke `integrations` (FK adapter_key).
        crate::seeders::adapters().await?;
    }

    // 1. Applications -> applications + application_credentials
    for app_v1 in &bundle.applications {
        let code = app_v1.slug.trim();
        let name = app_v1.name.trim();
        let owner_unit = app_v1
            .owner_unit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("BKPSDM");
        let description = app_v1.description.as_deref();
        let status = if app_v1.is_active {
            "active"
        } else {
            "suspended"
        };

        let redirect_uris_json = Json(&app_v1.redirect_uris);
        let existing_app = application::find_by_id(app_v1.id).await?;
        let app_id = if let Some(existing) = existing_app {
            let existing_id = existing.id;
            if !options.dry_run {
                db::query!(
                    "UPDATE applications
                     SET code = {code}, name = {name}, owner_unit = {owner_unit},
                         description = {description}, status = {status},
                         redirect_uris = {redirect_uris_json}, updated_at = now()
                     WHERE id = {existing_id}"
                )
                .update()
                .await?;
            }
            report.applications_updated += 1;
            existing_id
        } else if let Some(by_code) = application::find_by_code(code).await? {
            let by_code_id = by_code.id;
            if !options.dry_run {
                db::query!(
                    "UPDATE applications
                     SET name = {name}, owner_unit = {owner_unit},
                         description = {description}, status = {status},
                         redirect_uris = {redirect_uris_json}, updated_at = now()
                     WHERE id = {by_code_id}"
                )
                .update()
                .await?;
            }
            report.applications_updated += 1;
            by_code_id
        } else {
            if !options.dry_run {
                let id = app_v1.id;
                db::query!(
                    "INSERT INTO applications (id, code, name, owner_unit, description, status, redirect_uris)
                     VALUES ({id}, {code}, {name}, {owner_unit}, {description}, {status}, {redirect_uris_json})"
                )
                .insert()
                .await?;
            }
            report.applications_created += 1;
            app_v1.id
        };

        // Migrasi kredensial aplikasi (secret_hash & token_version) secara idempoten berdasar client_id.
        let cred_name = format!("{name} (v1)");
        let client_id = app_v1.client_id.trim();
        let secret_hash = app_v1.client_secret_hash.trim();
        let scopes_json = Json(&app_v1.allowed_scopes);
        let token_version = app_v1.token_version.max(1);

        if !options.dry_run {
            let new_cred_id = Uuid::now_v7();
            db::query!(
                "INSERT INTO application_credentials
                 (id, application_id, name, client_id, secret_hash, scopes, token_version)
                 VALUES ({new_cred_id}, {app_id}, {cred_name}, {client_id}, {secret_hash}, {scopes_json}, {token_version})
                 ON CONFLICT (client_id) DO UPDATE SET
                     application_id = EXCLUDED.application_id,
                     name = EXCLUDED.name,
                     secret_hash = EXCLUDED.secret_hash,
                     scopes = EXCLUDED.scopes,
                     token_version = EXCLUDED.token_version"
            )
            .insert()
            .await?;
        }
        report.application_credentials_migrated += 1;
    }

    // 2. Integrations (slug -> code, base_url, status awal `draft`)
    let mut integration_configs: HashMap<Uuid, Map<String, Value>> = HashMap::new();
    let mut migrated_integration_ids: HashMap<Uuid, Uuid> = HashMap::new();

    for int_v1 in &bundle.integrations {
        let code = int_v1.slug.trim();
        let name = int_v1.name.trim();
        let adapter_key = infer_adapter_key(code, int_v1.adapter_key.as_deref());
        let category = infer_category(&adapter_key, int_v1.category.as_deref());
        let auth_type = infer_auth_type(&adapter_key, int_v1.auth_type.as_deref());
        let base_url = int_v1.base_url.as_deref();
        let timeout_ms = int_v1.timeout_ms.unwrap_or(15_000).max(1_000);

        let existing = integration::find_by_id(int_v1.id).await?;
        let target_id = if let Some(existing_int) = existing {
            let existing_id = existing_int.id;
            if let Some(obj) = existing_int.config.as_object() {
                integration_configs.insert(existing_id, obj.clone());
            }
            if !options.dry_run {
                db::query!(
                    "UPDATE integrations
                     SET adapter_key = {adapter_key}, code = {code}, name = {name},
                         category = {category}, base_url = {base_url}, auth_type = {auth_type},
                         timeout_ms = {timeout_ms}, updated_at = now()
                     WHERE id = {existing_id}"
                )
                .update()
                .await?;
            }
            report.integrations_updated += 1;
            existing_id
        } else if let Some(by_code) = integration::find_by_code(code).await? {
            let by_code_id = by_code.id;
            if let Some(obj) = by_code.config.as_object() {
                integration_configs.insert(by_code_id, obj.clone());
            }
            if !options.dry_run {
                db::query!(
                    "UPDATE integrations
                     SET adapter_key = {adapter_key}, name = {name},
                         category = {category}, base_url = {base_url}, auth_type = {auth_type},
                         timeout_ms = {timeout_ms}, updated_at = now()
                     WHERE id = {by_code_id}"
                )
                .update()
                .await?;
            }
            report.integrations_updated += 1;
            by_code_id
        } else {
            if !options.dry_run {
                let id = int_v1.id;
                let retry_policy = serde_json::json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] });
                let empty_cfg = serde_json::json!({});
                db::query!(
                    "INSERT INTO integrations
                     (id, application_id, adapter_key, code, name, category, base_url, auth_type, status, timeout_ms, retry_policy, config)
                     VALUES ({id}, NULL, {adapter_key}, {code}, {name}, {category}, {base_url}, {auth_type}, 'draft', {timeout_ms}, {retry_policy}, {empty_cfg})"
                )
                .insert()
                .await?;
            }
            report.integrations_created += 1;
            int_v1.id
        };

        migrated_integration_ids.insert(int_v1.id, target_id);
        integration_configs.entry(target_id).or_default();
    }

    // 3. Integration credentials:
    //    - is_secret = true  -> CredentialBox::seal ke `credentials` (`slot = key`, `key_version` aktif)
    //    - is_secret = false -> gabung ke `integrations.config`
    let mut secret_slots_migrated: BTreeSet<(Uuid, String)> = BTreeSet::new();
    let mut dirty_config_integrations: BTreeSet<Uuid> = BTreeSet::new();
    let mut dry_run_sealed_ok = 0_usize;

    for cred_v1 in &bundle.integration_credentials {
        let target_integration_id = migrated_integration_ids
            .get(&cred_v1.integration_id)
            .copied()
            .unwrap_or(cred_v1.integration_id);
        let slot = cred_v1.key.trim();

        if slot.is_empty() {
            report
                .errors
                .push("Menemukan integration_credential dengan `key` kosong.".to_owned());
            continue;
        }

        if cred_v1.is_secret {
            report.v1_secret_count += 1;
            let Some(plaintext) = cred_v1.value.as_deref() else {
                report.errors.push(format!(
                    "Kredensial rahasia slot `{slot}` pada integrasi {target_integration_id} bernilai null."
                ));
                continue;
            };

            let sealed = crypto_box.seal(plaintext)?;
            if options.dry_run {
                if secret_slots_migrated.insert((target_integration_id, slot.to_owned())) {
                    dry_run_sealed_ok += 1;
                }
            } else {
                if let Some(existing) = credential::find_active(target_integration_id, slot).await?
                {
                    credential::update_ciphertext(existing.id, &sealed).await?;
                } else {
                    credential::insert(
                        Uuid::now_v7(),
                        target_integration_id,
                        slot,
                        &sealed,
                        "active",
                        None,
                        None,
                    )
                    .await?;
                }
                secret_slots_migrated.insert((target_integration_id, slot.to_owned()));
            }
        } else {
            let cfg_map = integration_configs.entry(target_integration_id).or_default();
            let val = match &cred_v1.value {
                Some(s) => Value::String(s.clone()),
                None => Value::Null,
            };
            cfg_map.insert(slot.to_owned(), val);
            dirty_config_integrations.insert(target_integration_id);
            report.non_secret_configs_merged += 1;
        }
    }

    if !options.dry_run {
        for integration_id in dirty_config_integrations {
            if let Some(cfg_map) = integration_configs.get(&integration_id) {
                let cfg_value = Value::Object(cfg_map.clone());
                db::query!(
                    "UPDATE integrations
                     SET config = {cfg_value}, updated_at = now()
                     WHERE id = {integration_id}"
                )
                .update()
                .await?;
            }
        }

        let mut verified_db_secrets = 0_usize;
        for (integration_id, slot) in &secret_slots_migrated {
            if credential::find_active(*integration_id, slot).await?.is_some() {
                verified_db_secrets += 1;
            }
        }
        report.migrated_secret_count = verified_db_secrets;
    } else {
        report.migrated_secret_count = dry_run_sealed_ok;
    }

    report.secret_count_verified = report.v1_secret_count == report.migrated_secret_count;
    if !report.secret_count_verified {
        write_report_if_requested(options.report_path.as_deref(), &report)?;
        return Err(V1MigrationError::SecretCountMismatch {
            v1_count: report.v1_secret_count,
            migrated_count: report.migrated_secret_count,
        });
    }

    // 4. Audit logs -> audit_events (service + operation -> action, changes = null)
    for log_v1 in &bundle.audit_logs {
        let actor_type = if log_v1.application_id.is_some() {
            "application"
        } else {
            "system"
        };
        let actor_id = log_v1.application_id.map(|id| id.to_string());
        let service = log_v1.service.trim();
        let operation = log_v1.operation.trim();
        let action = format!("{service}.{operation}");
        let target_type = service.to_owned();
        let v1_id_str = log_v1.id_string();
        let target_id = v1_id_str
            .clone()
            .or_else(|| log_v1.request_id.clone())
            .unwrap_or_else(|| service.to_owned());
        let correlation_id = log_v1
            .request_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| v1_id_str.as_ref().map(|id| format!("v1-audit:{id}")));

        let actor_id_ref = actor_id.as_deref();
        let corr_ref = correlation_id.as_deref();
        let already_exists = db::query!(
            "SELECT 1
             FROM audit_events
             WHERE actor_type = {actor_type}
               AND actor_id IS NOT DISTINCT FROM {actor_id_ref}
               AND action = {action}
               AND target_type = {target_type}
               AND target_id = {target_id}
               AND correlation_id IS NOT DISTINCT FROM {corr_ref}
               AND changes IS NULL
             LIMIT 1"
        )
        .select_one()
        .await?
        .is_some();

        if already_exists {
            report.audit_logs_skipped_existing += 1;
            continue;
        }

        if !options.dry_run {
            let ip_str = sanitize_ip(log_v1.ip.as_deref());
            let ip_ref = ip_str.as_deref();
            let created_at = log_v1
                .created_at
                .as_deref()
                .and_then(|s| s.trim().parse::<Timestamp>().ok());

            if let Some(ts) = created_at {
                db::query!(
                    "INSERT INTO audit_events
                     (actor_type, actor_id, action, target_type, target_id, changes, ip, correlation_id, created_at)
                     VALUES ({actor_type}, {actor_id_ref}, {action}, {target_type}, {target_id}, NULL, NULLIF({ip_ref}, '')::inet, {corr_ref}, {ts})"
                )
                .insert()
                .await?;
            } else {
                db::query!(
                    "INSERT INTO audit_events
                     (actor_type, actor_id, action, target_type, target_id, changes, ip, correlation_id)
                     VALUES ({actor_type}, {actor_id_ref}, {action}, {target_type}, {target_id}, NULL, NULLIF({ip_ref}, '')::inet, {corr_ref})"
                )
                .insert()
                .await?;
            }
        }

        report.audit_logs_migrated += 1;
    }

    // 5. Users -> cocokkan email ke direktori SIM-ASN untuk isi `hub_admins` (tanpa password v1)
    let mut email_to_sim_asn: HashMap<String, SimAsnDirectoryUser> = HashMap::new();
    for entry in bundle.sim_asn_users.iter().chain(options.directory.iter()) {
        let key = entry.email.trim().to_ascii_lowercase();
        if !key.is_empty() && !entry.sim_asn_user_id.trim().is_empty() {
            email_to_sim_asn.insert(key, entry.clone());
        }
    }

    for user_v1 in &bundle.users {
        let email_trimmed = user_v1.email.trim();
        let email_key = email_trimmed.to_ascii_lowercase();
        let role = normalize_admin_role(user_v1.role.as_deref());

        let matched_id = if let Some(found) = email_to_sim_asn.get(&email_key) {
            Some(found.sim_asn_user_id.trim().to_owned())
        } else {
            // Fallback: cek apakah user sudah pernah login lewat OAuth broker (`oauth_users`).
            let row = db::query!(
                "SELECT sim_asn_user_id
                 FROM oauth_users
                 WHERE lower(email) = {email_key}
                 LIMIT 1"
            )
            .select_one()
            .await?;
            row.map(|r| r.try_get::<String>("sim_asn_user_id"))
                .transpose()?
        };

        let Some(sim_asn_user_id) = matched_id else {
            report.unmatched_admins.push(UnmatchedAdmin {
                name: user_v1.name.trim().to_owned(),
                email: email_trimmed.to_owned(),
                role: role.to_owned(),
                reason: "Email tidak ditemukan di direktori SIM-ASN; akun tidak dibuat sampai terdaftar di SIM-ASN."
                    .to_owned(),
            });
            continue;
        };

        if !options.dry_run {
            let admin_id = user_v1.uuid.unwrap_or_else(Uuid::now_v7);
            let display_name = user_v1.name.trim();
            db::query!(
                "INSERT INTO hub_admins
                 (id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass)
                 VALUES ({admin_id}, {sim_asn_user_id}, {email_trimmed}, {display_name}, {role}, 'active', NULL, false)
                 ON CONFLICT (sim_asn_user_id) DO UPDATE SET
                     email = EXCLUDED.email,
                     display_name = EXCLUDED.display_name,
                     role = EXCLUDED.role,
                     updated_at = now()"
            )
            .insert()
            .await?;
        }

        report.admins_migrated += 1;
    }

    write_report_if_requested(options.report_path.as_deref(), &report)?;
    Ok(report)
}

fn write_report_if_requested(
    report_path: Option<&Path>,
    report: &V1MigrationReport,
) -> Result<(), V1MigrationError> {
    if let Some(path) = report_path {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(report)?;
        std::fs::write(path, body)?;
    }
    Ok(())
}
