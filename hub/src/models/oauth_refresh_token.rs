//! Model tabel `oauth_refresh_tokens` (rotasi refresh token SHA-256, ADR-014).

use std::fmt;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthRefreshToken {
    pub id: i64,
    pub user_id: Uuid,
    pub token_hash: String,
    pub expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

impl fmt::Debug for OAuthRefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthRefreshToken")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("token_hash", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .field("revoked_at", &self.revoked_at)
            .field("created_at", &self.created_at)
            .finish()
    }
}

fn from_row(row: &Row) -> laravel::Result<OAuthRefreshToken> {
    Ok(OAuthRefreshToken {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        token_hash: row.try_get("token_hash")?,
        expires_at: row.try_get("expires_at")?,
        revoked_at: row.try_get("revoked_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(
    user_id: Uuid,
    token_hash: &str,
    expires_at: Timestamp,
) -> laravel::Result<OAuthRefreshToken> {
    let row = db::query!(
        "INSERT INTO oauth_refresh_tokens (user_id, token_hash, expires_at)
         VALUES ({user_id}, {token_hash}, {expires_at})
         RETURNING id, user_id, token_hash, expires_at, revoked_at, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING oauth_refresh_tokens harus mengembalikan satu baris");

    from_row(&row)
}

/// Cabut refresh token secara atomik saat rotasi token agar tidak dapat dipakai ulang.
pub async fn consume_valid_by_hash(token_hash: &str) -> laravel::Result<Option<OAuthRefreshToken>> {
    let row = db::query!(
        "UPDATE oauth_refresh_tokens
         SET revoked_at = now()
         WHERE token_hash = {token_hash}
           AND revoked_at IS NULL
           AND expires_at > now()
         RETURNING id, user_id, token_hash, expires_at, revoked_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_hash(token_hash: &str) -> laravel::Result<Option<OAuthRefreshToken>> {
    let row = db::query!(
        "SELECT id, user_id, token_hash, expires_at, revoked_at, created_at
         FROM oauth_refresh_tokens
         WHERE token_hash = {token_hash}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}
