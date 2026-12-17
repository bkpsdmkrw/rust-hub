//! Model tabel `hub_admins` untuk admin portal HUB (ADR-012).
//!
//! Menegakkan aturan SSO SIM-ASN vs akun break-glass (`is_break_glass XOR sim_asn_user_id`),
//! role lokal (`hub_admin | hub_operator | hub_auditor`), dan status (`active | suspended`).

use std::fmt;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const VALID_ROLES: &[&str] = &["hub_admin", "hub_operator", "hub_auditor"];
pub const VALID_STATUSES: &[&str] = &["active", "suspended"];

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HubAdmin {
    pub id: Uuid,
    pub sim_asn_user_id: Option<String>,
    pub email: Option<String>,
    pub display_name: String,
    pub role: String,
    pub status: String,
    #[serde(skip_serializing)]
    pub password_hash: Option<String>,
    pub is_break_glass: bool,
    pub last_login_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl fmt::Debug for HubAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubAdmin")
            .field("id", &self.id)
            .field("sim_asn_user_id", &self.sim_asn_user_id)
            .field("email", &self.email)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("status", &self.status)
            .field(
                "password_hash",
                &self.password_hash.as_ref().map(|_| "[redacted]"),
            )
            .field("is_break_glass", &self.is_break_glass)
            .field("last_login_at", &self.last_login_at)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl HubAdmin {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
}

fn from_row(row: &Row) -> laravel::Result<HubAdmin> {
    Ok(HubAdmin {
        id: row.try_get("id")?,
        sim_asn_user_id: row.try_get("sim_asn_user_id")?,
        email: row.try_get("email")?,
        display_name: row.try_get("display_name")?,
        role: row.try_get("role")?,
        status: row.try_get("status")?,
        password_hash: row.try_get("password_hash")?,
        is_break_glass: row.try_get("is_break_glass")?,
        last_login_at: row.try_get("last_login_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn insert_sso_admin(
    id: Uuid,
    sim_asn_user_id: &str,
    email: Option<&str>,
    display_name: &str,
    role: &str,
) -> laravel::Result<HubAdmin> {
    let row = db::query!(
        "INSERT INTO hub_admins (id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass)
         VALUES ({id}, {sim_asn_user_id}, {email}, {display_name}, {role}, 'active', NULL, false)
         RETURNING id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING hub_admins harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn insert_break_glass_admin(
    id: Uuid,
    email: Option<&str>,
    display_name: &str,
    role: &str,
    password_hash: &str,
) -> laravel::Result<HubAdmin> {
    let row = db::query!(
        "INSERT INTO hub_admins (id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass)
         VALUES ({id}, NULL, {email}, {display_name}, {role}, 'active', {password_hash}, true)
         RETURNING id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING hub_admins harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "SELECT id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at
         FROM hub_admins
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_sim_asn_user_id(sim_asn_user_id: &str) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "SELECT id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at
         FROM hub_admins
         WHERE sim_asn_user_id = {sim_asn_user_id}
           AND is_break_glass = false"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_break_glass_by_email(email: &str) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "SELECT id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at
         FROM hub_admins
         WHERE is_break_glass = true
           AND LOWER(email) = LOWER({email})"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn touch_last_login(id: Uuid) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "UPDATE hub_admins
         SET last_login_at = now(), updated_at = now()
         WHERE id = {id}
         RETURNING id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn update_status(id: Uuid, status: &str) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "UPDATE hub_admins
         SET status = {status}, updated_at = now()
         WHERE id = {id}
         RETURNING id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn update_role(id: Uuid, role: &str) -> laravel::Result<Option<HubAdmin>> {
    let row = db::query!(
        "UPDATE hub_admins
         SET role = {role}, updated_at = now()
         WHERE id = {id}
         RETURNING id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_all() -> laravel::Result<Vec<HubAdmin>> {
    let rows = db::query!(
        "SELECT id, sim_asn_user_id, email, display_name, role, status, password_hash, is_break_glass, last_login_at, created_at, updated_at
         FROM hub_admins
         ORDER BY created_at ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}
