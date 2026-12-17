//! Model tabel `oauth_authorization_codes` (kode otorisasi sekali pakai dengan PKCE, ADR-014).

use std::fmt;

use laravel::db::{self, Json, Row};
use laravel::time::Timestamp;
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthAuthorizationCode {
    pub id: Uuid,
    pub application_id: Uuid,
    pub user_id: Uuid,
    pub code_hash: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub expires_at: Timestamp,
    pub used_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

impl fmt::Debug for OAuthAuthorizationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthAuthorizationCode")
            .field("id", &self.id)
            .field("application_id", &self.application_id)
            .field("user_id", &self.user_id)
            .field("code_hash", &"[redacted]")
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .field("code_challenge_method", &self.code_challenge_method)
            .field("expires_at", &self.expires_at)
            .field("used_at", &self.used_at)
            .field("created_at", &self.created_at)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct NewAuthorizationCode {
    pub id: Uuid,
    pub application_id: Uuid,
    pub user_id: Uuid,
    pub code_hash: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub expires_at: Timestamp,
}

fn from_row(row: &Row) -> laravel::Result<OAuthAuthorizationCode> {
    let scopes_json: Value = row.try_get("scopes")?;
    let scopes: Vec<String> = serde_json::from_value(scopes_json)?;

    Ok(OAuthAuthorizationCode {
        id: row.try_get("id")?,
        application_id: row.try_get("application_id")?,
        user_id: row.try_get("user_id")?,
        code_hash: row.try_get("code_hash")?,
        redirect_uri: row.try_get("redirect_uri")?,
        scopes,
        code_challenge: row.try_get("code_challenge")?,
        code_challenge_method: row.try_get("code_challenge_method")?,
        expires_at: row.try_get("expires_at")?,
        used_at: row.try_get("used_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(input: &NewAuthorizationCode) -> laravel::Result<OAuthAuthorizationCode> {
    let id = input.id;
    let application_id = input.application_id;
    let user_id = input.user_id;
    let code_hash = &input.code_hash;
    let redirect_uri = &input.redirect_uri;
    let scopes_json = Json(&input.scopes);
    let code_challenge = input.code_challenge.as_deref();
    let code_challenge_method = input.code_challenge_method.as_deref();
    let expires_at = input.expires_at;

    let row = db::query!(
        "INSERT INTO oauth_authorization_codes
         (id, application_id, user_id, code_hash, redirect_uri, scopes, code_challenge, code_challenge_method, expires_at)
         VALUES (
             {id},
             {application_id},
             {user_id},
             {code_hash},
             {redirect_uri},
             ARRAY(SELECT jsonb_array_elements_text(CAST({scopes_json} AS jsonb))),
             {code_challenge},
             {code_challenge_method},
             {expires_at}
         )
         RETURNING id, application_id, user_id, code_hash, redirect_uri, to_jsonb(scopes) AS scopes, code_challenge, code_challenge_method, expires_at, used_at, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING oauth_authorization_codes harus mengembalikan satu baris");

    from_row(&row)
}

/// Tandai authorization code terpakai secara atomik (sekali pakai, milik `application_id`, belum kedaluwarsa).
pub async fn consume_valid_by_hash(
    code_hash: &str,
    application_id: Uuid,
) -> laravel::Result<Option<OAuthAuthorizationCode>> {
    let row = db::query!(
        "UPDATE oauth_authorization_codes
         SET used_at = now()
         WHERE code_hash = {code_hash}
           AND application_id = {application_id}
           AND used_at IS NULL
           AND expires_at > now()
         RETURNING id, application_id, user_id, code_hash, redirect_uri, to_jsonb(scopes) AS scopes, code_challenge, code_challenge_method, expires_at, used_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn find_by_hash(code_hash: &str) -> laravel::Result<Option<OAuthAuthorizationCode>> {
    let row = db::query!(
        "SELECT id, application_id, user_id, code_hash, redirect_uri, to_jsonb(scopes) AS scopes, code_challenge, code_challenge_method, expires_at, used_at, created_at
         FROM oauth_authorization_codes
         WHERE code_hash = {code_hash}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}
