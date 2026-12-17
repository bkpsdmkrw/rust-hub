//! Model tabel `applications` (registri aplikasi konsumen HUB).

use laravel::db::{self, Json, Row};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApplicationRecord {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub owner_unit: String,
    pub description: Option<String>,
    pub status: String,
    pub redirect_uris: Vec<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl ApplicationRecord {
    /// Periksa apakah `redirect_uri` terdaftar persis (exact string match, ADR-014).
    #[must_use]
    pub fn has_redirect_uri(&self, redirect_uri: &str) -> bool {
        self.redirect_uris.iter().any(|u| u == redirect_uri)
    }
}

fn from_row(row: &Row) -> laravel::Result<ApplicationRecord> {
    let redirect_uris_val: Value = row.try_get("redirect_uris")?;
    let redirect_uris: Vec<String> = serde_json::from_value(redirect_uris_val)?;

    Ok(ApplicationRecord {
        id: row.try_get("id")?,
        code: row.try_get("code")?,
        name: row.try_get("name")?,
        owner_unit: row.try_get("owner_unit")?,
        description: row.try_get("description")?,
        status: row.try_get("status")?,
        redirect_uris,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn insert(
    id: Uuid,
    code: &str,
    name: &str,
    owner_unit: &str,
    description: Option<&str>,
) -> laravel::Result<ApplicationRecord> {
    insert_with_redirect_uris(id, code, name, owner_unit, description, &[]).await
}

pub async fn insert_with_redirect_uris(
    id: Uuid,
    code: &str,
    name: &str,
    owner_unit: &str,
    description: Option<&str>,
    redirect_uris: &[String],
) -> laravel::Result<ApplicationRecord> {
    let redirect_uris_json = Json(redirect_uris);
    let row = db::query!(
        "INSERT INTO applications (id, code, name, owner_unit, description, redirect_uris)
         VALUES ({id}, {code}, {name}, {owner_unit}, {description}, {redirect_uris_json})
         RETURNING id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING applications harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<ApplicationRecord>> {
    let row = db::query!(
        "SELECT id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at
         FROM applications
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_code(code: &str) -> laravel::Result<Option<ApplicationRecord>> {
    let row = db::query!(
        "SELECT id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at
         FROM applications
         WHERE code = {code}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_all() -> laravel::Result<Vec<ApplicationRecord>> {
    let rows = db::query!(
        "SELECT id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at
         FROM applications
         ORDER BY created_at ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn update_status(id: Uuid, status: &str) -> laravel::Result<Option<ApplicationRecord>> {
    let row = db::query!(
        "UPDATE applications
         SET status = {status}, updated_at = now()
         WHERE id = {id}
         RETURNING id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn update_redirect_uris(
    id: Uuid,
    redirect_uris: &[String],
) -> laravel::Result<Option<ApplicationRecord>> {
    let redirect_uris_json = Json(redirect_uris);
    let row = db::query!(
        "UPDATE applications
         SET redirect_uris = {redirect_uris_json}, updated_at = now()
         WHERE id = {id}
         RETURNING id, code, name, owner_unit, description, status, redirect_uris, created_at, updated_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}
