//! Perintah console (sync, rotasi kredensial, rekonsiliasi).
//! Didaftarkan saat task terkait dikerjakan; lihat `docs/04` Bagian M.

use std::path::PathBuf;

use laravel::console::{Commands, Console, clap};
use laravel::container::Inject;
use laravel::http::client::Client;
use serde_json::json;
use uuid::Uuid;

use crate::actions::credentials::reencrypt_all;
use crate::actions::cutover::{CutoverVerifyOptions, compare_v1_v2_samples_from_path};
use crate::actions::portal_auth::{CreateBreakGlassAdminInput, create_break_glass_admin};
use crate::actions::sync::dispatch_due_scheduled_syncs;
use crate::actions::v1_migration::{
    V1MigrationOptions, load_sim_asn_directory, run_v1_migration_from_path,
};
use crate::crypto::CredentialBox;
use crate::integrations::registry::AdapterRegistry;
use crate::jobs::rotate_credential::check_expiring_and_retire_transitions;
use crate::models::{hub_admin, integration, sync_job::{self, NewSyncJob}};
use crate::sync::engine::{SyncEngine, SyncOptions};

/// Enkripsi ulang seluruh kredensial integrasi dengan `APP_KEY` aktif.
#[derive(clap::Parser)]
#[command(name = "credentials:reencrypt")]
pub struct ReencryptCredentials {
    /// Verifikasi dekripsi tanpa menulis perubahan ke database.
    #[arg(long)]
    pub dry_run: bool,
}

#[laravel::console::command]
impl ReencryptCredentials {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let crypto_box = CredentialBox::from_config()?;
        let report = reencrypt_all(&crypto_box, self.dry_run).await?;

        if self.dry_run {
            console.info(format!(
                "Dry-run selesai: {} kredensial siap dienkripsi ulang ke key_version {}.",
                report.total_checked, report.active_key_version
            ));
        } else {
            console.success(format!(
                "{} dari {} kredensial diperbarui ke key_version {}.",
                report.reencrypted, report.total_checked, report.active_key_version
            ));
        }

        Ok(0)
    }
}

/// Jalankan sinkronisasi inbound untuk integrasi dan endpoint tertentu.
#[derive(clap::Parser)]
#[command(name = "sync:run")]
pub struct SyncRun {
    /// Kode integrasi (mis. `sim-asn`).
    pub integration_code: String,
    /// Kode endpoint inbound (mis. `employees.list`).
    pub endpoint_code: String,
}

#[laravel::console::command]
impl SyncRun {
    async fn handle(
        self,
        console: &mut Console,
        registry: Inject<AdapterRegistry>,
    ) -> laravel::Result<u8> {
        let integration = integration::find_by_code(&self.integration_code)
            .await?
            .ok_or_else(|| {
                laravel::Error::msg(format!(
                    "Integrasi dengan kode `{}` tidak ditemukan.",
                    self.integration_code
                ))
            })?;

        let job = sync_job::insert(&NewSyncJob {
            id: Uuid::now_v7(),
            integration_id: integration.id,
            endpoint_code: self.endpoint_code.clone(),
            direction: "inbound".to_owned(),
            priority: 0,
            idempotency_key: None,
            requested_by: None,
            params: json!({}),
        })
        .await?;

        let crypto_box = CredentialBox::from_config()?;
        let finished = SyncEngine::run_job(
            job.id,
            &registry,
            &crypto_box,
            Client::new(),
            SyncOptions::default(),
        )
        .await
        .map_err(|err| laravel::Error::msg(err.to_string()))?;

        let counts = finished.parsed_counts();
        console.success(format!(
            "Sinkronisasi {} ({}) selesai dengan status `{}`: read={}, created={}, updated={}, skipped={}, failed={}.",
            integration.code,
            finished.endpoint_code,
            finished.status,
            counts.read,
            counts.created,
            counts.updated,
            counts.skipped,
            counts.failed,
        ));

        Ok(0)
    }
}

/// Migrasi data idempoten dari ekspor JSON HUB PHP v1 ke HUB v2.
#[derive(clap::Parser)]
#[command(name = "migrate:v1")]
pub struct MigrateV1 {
    /// Path berkas ekspor JSON HUB PHP v1.
    #[arg(long)]
    pub input: PathBuf,
    /// Simulasi migrasi tanpa menulis perubahan ke database.
    #[arg(long)]
    pub dry_run: bool,
    /// Path opsional untuk menulis laporan JSON selisih & ringkasan migrasi.
    #[arg(long)]
    pub report: Option<PathBuf>,
    /// Path opsional JSON direktori user SIM-ASN untuk pencocokan email admin.
    #[arg(long)]
    pub directory: Option<PathBuf>,
}

#[laravel::console::command]
impl MigrateV1 {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let crypto_box = CredentialBox::from_config()?;
        let directory = match self.directory.as_deref() {
            Some(path) => load_sim_asn_directory(path)
                .map_err(|err| laravel::Error::msg(err.to_string()))?,
            None => Vec::new(),
        };

        let report = run_v1_migration_from_path(
            &self.input,
            &crypto_box,
            &V1MigrationOptions {
                dry_run: self.dry_run,
                report_path: self.report.clone(),
                directory,
            },
        )
        .await
        .map_err(|err| laravel::Error::msg(err.to_string()))?;

        let mode = if report.dry_run { "Dry-run" } else { "Migrasi v1" };
        console.info(format!(
            "{mode}: apps(+{}/~{}), integrations(+{}/~{}), secrets={}/{}, non_secret_cfg={}, audit(+{}/skip={}), admins={}, unmatched_admins={}, skipped_storage={}.",
            report.applications_created,
            report.applications_updated,
            report.integrations_created,
            report.integrations_updated,
            report.migrated_secret_count,
            report.v1_secret_count,
            report.non_secret_configs_merged,
            report.audit_logs_migrated,
            report.audit_logs_skipped_existing,
            report.admins_migrated,
            report.unmatched_admins.len(),
            report.skipped_storage_records,
        ));

        if !report.unmatched_admins.is_empty() {
            console.warn(format!(
                "{} admin v1 tidak cocok di direktori SIM-ASN (lihat laporan selisih).",
                report.unmatched_admins.len()
            ));
        }

        Ok(0)
    }
}

/// Verifikasi paritas kanonis minimal 10 record sampel gateway v1 vs v2.
#[derive(clap::Parser)]
#[command(name = "cutover:verify")]
pub struct CutoverVerify {
    /// Path berkas JSON sampel v1 vs v2.
    #[arg(long)]
    pub samples: PathBuf,
}

#[laravel::console::command]
impl CutoverVerify {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let report = compare_v1_v2_samples_from_path(&self.samples, CutoverVerifyOptions::default())
            .map_err(|err| laravel::Error::msg(err.to_string()))?;

        if report.passed {
            console.success(format!(
                "Verifikasi cutover LULUS: {}/{} sampel cocok secara kanonis (kunci UUID).",
                report.matched_count, report.total_samples
            ));
            Ok(0)
        } else {
            console.error(format!(
                "Verifikasi cutover GAGAL: cocok={}/{}, selisih={}, hilang_di_v2={}, hilang_di_v1={}.",
                report.matched_count,
                report.total_samples,
                report.mismatch_count,
                report.missing_in_v2.len(),
                report.missing_in_v1.len()
            ));
            Ok(1)
        }
    }
}

/// Periksa kredensial mendekati kedaluwarsa (H-30/H-7/H-1) & pensiunkan status `transition`.
#[derive(clap::Parser)]
#[command(name = "credentials:check-expiring")]
pub struct CheckExpiringCredentials;

#[laravel::console::command]
impl CheckExpiringCredentials {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let report = check_expiring_and_retire_transitions(laravel::now().into()).await?;
        console.success(format!(
            "Pemeliharaan kredensial selesai: expiring_notified={}, transitions_retired={}.",
            report.expiring_notified, report.transitions_retired
        ));
        Ok(0)
    }
}

/// Buat akun admin darurat break-glass (`hub_admins.is_break_glass = true`, ADR-012).
#[derive(clap::Parser)]
#[command(name = "admin:create-break-glass")]
pub struct CreateBreakGlassAdmin {
    /// Email resmi admin darurat.
    #[arg(long)]
    pub email: String,
    /// Nama tampilan admin.
    #[arg(long)]
    pub name: String,
    /// Role portal (`hub_admin`, `hub_operator`, `hub_auditor`).
    #[arg(long, default_value = "hub_admin")]
    pub role: String,
    /// Kata sandi (>= 12 karakter); jika kosong membaca env `HUB_BREAK_GLASS_PASSWORD`.
    #[arg(long)]
    pub password: Option<String>,
}

#[laravel::console::command]
impl CreateBreakGlassAdmin {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let password = match self.password {
            Some(p) => p,
            None => std::env::var("HUB_BREAK_GLASS_PASSWORD").map_err(|_| {
                laravel::Error::msg(
                    "Sediakan `--password` atau variabel env `HUB_BREAK_GLASS_PASSWORD` (minimal 12 karakter).",
                )
            })?,
        };

        let admin = create_break_glass_admin(CreateBreakGlassAdminInput {
            email: self.email,
            display_name: self.name,
            role: self.role,
            password,
        })
        .await
        .map_err(|err| laravel::Error::msg(err.to_string()))?;

        console.success(format!(
            "Akun break-glass {} ({}) berhasil dibuat dengan role `{}`.",
            admin.email.as_deref().unwrap_or("-"),
            admin.id,
            admin.role
        ));
        Ok(0)
    }
}

/// Daftarkan admin SSO SIM-ASN (`hub_admins.sim_asn_user_id`, tanpa password lokal).
#[derive(clap::Parser)]
#[command(name = "admin:create-sso")]
pub struct CreateSsoAdmin {
    /// ID pengguna SIM-ASN (`sub`/`id` pada profil userinfo).
    #[arg(long)]
    pub sim_asn_user_id: String,
    /// Email admin (opsional, untuk tampilan/audit).
    #[arg(long)]
    pub email: Option<String>,
    /// Nama tampilan admin.
    #[arg(long)]
    pub name: String,
    /// Role portal (`hub_admin`, `hub_operator`, `hub_auditor`).
    #[arg(long, default_value = "hub_admin")]
    pub role: String,
}

#[laravel::console::command]
impl CreateSsoAdmin {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let sim_asn_user_id = self.sim_asn_user_id.trim();
        if sim_asn_user_id.is_empty() {
            return Err(laravel::Error::msg("`--sim-asn-user-id` wajib diisi."));
        }

        let role = self.role.trim();
        if !hub_admin::VALID_ROLES.contains(&role) {
            return Err(laravel::Error::msg(
                "Role harus salah satu dari hub_admin, hub_operator, atau hub_auditor.",
            ));
        }

        let display_name = self.name.trim();
        if display_name.is_empty() {
            return Err(laravel::Error::msg("`--name` wajib diisi."));
        }

        let email = self
            .email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(existing) = hub_admin::find_by_sim_asn_user_id(sim_asn_user_id).await? {
            let updated = hub_admin::update_role(existing.id, role).await?;
            let updated = match updated {
                Some(row) => row,
                None => existing,
            };
            let updated = hub_admin::update_status(updated.id, "active")
                .await?
                .unwrap_or(updated);
            console.success(format!(
                "Admin SSO {} ({}) diperbarui: role `{}`, status `{}`.",
                updated.email.as_deref().unwrap_or("-"),
                updated.id,
                updated.role,
                updated.status
            ));
            return Ok(0);
        }

        let admin = hub_admin::insert_sso_admin(
            Uuid::now_v7(),
            sim_asn_user_id,
            email,
            display_name,
            role,
        )
        .await?;

        console.success(format!(
            "Admin SSO {} ({}) berhasil didaftarkan dengan role `{}`.",
            admin.email.as_deref().unwrap_or("-"),
            admin.id,
            admin.role
        ));
        Ok(0)
    }
}

/// Jadwalkan job sinkronisasi berkala bagi integrasi aktif yang mengaktifkan `schedule_enabled` (`HUB-FR-31`).
#[derive(clap::Parser)]
#[command(name = "sync:schedule-dispatch")]
pub struct SyncScheduleDispatch;

#[laravel::console::command]
impl SyncScheduleDispatch {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let count = dispatch_due_scheduled_syncs(laravel::now().into())
            .await
            .map_err(|err| laravel::Error::msg(err.to_string()))?;
        console.info(format!(
            "Penjadwalan sinkronisasi selesai: {count} job baru dikirim ke antrean."
        ));
        Ok(0)
    }
}

pub fn register(commands: &mut Commands) {
    commands.add::<ReencryptCredentials>();
    commands.add::<CheckExpiringCredentials>();
    commands.add::<SyncRun>();
    commands.add::<SyncScheduleDispatch>();
    commands.add::<MigrateV1>();
    commands.add::<CutoverVerify>();
    commands.add::<CreateBreakGlassAdmin>();
    commands.add::<CreateSsoAdmin>();
}
