//! Model tabel `oauth_users` (identitas pengguna aplikasi broker OAuth HUB, ADR-014).

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OAuthUser {
    pub id: Uuid,
    pub sim_asn_user_id: String,
    pub email: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub display_name: String,
    pub employee_external_id: Option<String>,
    pub status: String,
    pub last_login_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone)]
pub struct UpsertOAuthUser {
    pub sim_asn_user_id: String,
    pub email: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub display_name: String,
    pub employee_external_id: Option<String>,
}

fn from_row(row: &Row) -> laravel::Result<OAuthUser> {
    Ok(OAuthUser {
        id: row.try_get("id")?,
        sim_asn_user_id: row.try_get("sim_asn_user_id")?,
        email: row.try_get("email")?,
        given_name: row.try_get("given_name")?,
        family_name: row.try_get("family_name")?,
        display_name: row.try_get("display_name")?,
        employee_external_id: row.try_get("employee_external_id")?,
        status: row.try_get("status")?,
        last_login_at: row.try_get("last_login_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Buat atau perbarui profil `oauth_users` berdasarkan `sim_asn_user_id`.
pub async fn upsert_from_sim_asn(input: &UpsertOAuthUser) -> laravel::Result<OAuthUser> {
    let id = Uuid::now_v7();
    let sim_asn_user_id = &input.sim_asn_user_id;
    let email = input.email.as_deref();
    let given_name = input.given_name.as_deref();
    let family_name = input.family_name.as_deref();
    let display_name = &input.display_name;
    let employee_external_id = input.employee_external_id.as_deref();

    let row = db::query!(
        "INSERT INTO oauth_users
         (id, sim_asn_user_id, email, given_name, family_name, display_name, employee_external_id, last_login_at)
         VALUES ({id}, {sim_asn_user_id}, {email}, {given_name}, {family_name}, {display_name}, {employee_external_id}, now())
         ON CONFLICT (sim_asn_user_id) DO UPDATE SET
             email = EXCLUDED.email,
             given_name = EXCLUDED.given_name,
             family_name = EXCLUDED.family_name,
             display_name = EXCLUDED.display_name,
             employee_external_id = COALESCE(EXCLUDED.employee_external_id, oauth_users.employee_external_id),
             last_login_at = now(),
             updated_at = now()
         RETURNING id, sim_asn_user_id, email, given_name, family_name, display_name, employee_external_id, status, last_login_at, created_at, updated_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... ON CONFLICT RETURNING oauth_users harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<OAuthUser>> {
    let row = db::query!(
        "SELECT id, sim_asn_user_id, email, given_name, family_name, display_name, employee_external_id, status, last_login_at, created_at, updated_at
         FROM oauth_users
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_sim_asn_user_id(sim_asn_user_id: &str) -> laravel::Result<Option<OAuthUser>> {
    let row = db::query!(
        "SELECT id, sim_asn_user_id, email, given_name, family_name, display_name, employee_external_id, status, last_login_at, created_at, updated_at
         FROM oauth_users
         WHERE sim_asn_user_id = {sim_asn_user_id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn update_status(id: Uuid, status: &str) -> laravel::Result<Option<OAuthUser>> {
    let row = db::query!(
        "UPDATE oauth_users
         SET status = {status}, updated_at = now()
         WHERE id = {id}
         RETURNING id, sim_asn_user_id, email, given_name, family_name, display_name, employee_external_id, status, last_login_at, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}
