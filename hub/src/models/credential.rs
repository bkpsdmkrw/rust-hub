//! Model tabel `credentials` (rahasia integrasi terenkripsi AES-256-GCM).

use std::fmt;

use laravel::db::{self, Row};
use laravel::time::Timestamp;
use serde::Serialize;
use uuid::Uuid;

use crate::crypto::Sealed;

#[derive(Clone, Serialize)]
pub struct Credential {
    #[serde(skip_serializing)]
    pub id: Uuid,
    #[serde(skip_serializing)]
    pub integration_id: Uuid,
    pub slot: String,
    #[serde(skip_serializing)]
    pub ciphertext: Vec<u8>,
    pub key_version: String,
    pub status: String,
    #[serde(skip_serializing)]
    pub not_before: Option<Timestamp>,
    #[serde(skip_serializing)]
    pub expires_at: Option<Timestamp>,
    pub rotated_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    #[serde(skip_serializing)]
    pub created_at: Timestamp,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("id", &self.id)
            .field("integration_id", &self.integration_id)
            .field("slot", &self.slot)
            .field("ciphertext", &"[redacted]")
            .field("key_version", &self.key_version)
            .field("status", &self.status)
            .field("not_before", &self.not_before)
            .field("expires_at", &self.expires_at)
            .field("rotated_at", &self.rotated_at)
            .field("last_used_at", &self.last_used_at)
            .field("created_at", &self.created_at)
            .finish()
    }
}

impl Credential {
    #[must_use]
    pub fn as_sealed(&self) -> Sealed {
        Sealed {
            ciphertext: self.ciphertext.clone(),
            key_version: self.key_version.clone(),
        }
    }
}

fn from_row(row: &Row) -> laravel::Result<Credential> {
    Ok(Credential {
        id: row.try_get("id")?,
        integration_id: row.try_get("integration_id")?,
        slot: row.try_get("slot")?,
        ciphertext: row.try_get("ciphertext")?,
        key_version: row.try_get("key_version")?,
        status: row.try_get("status")?,
        not_before: row.try_get("not_before")?,
        expires_at: row.try_get("expires_at")?,
        rotated_at: row.try_get("rotated_at")?,
        last_used_at: row.try_get("last_used_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn insert(
    id: Uuid,
    integration_id: Uuid,
    slot: &str,
    sealed: &Sealed,
    status: &str,
    not_before: Option<Timestamp>,
    expires_at: Option<Timestamp>,
) -> laravel::Result<Credential> {
    let ciphertext = &sealed.ciphertext;
    let key_version = &sealed.key_version;
    let row = db::query!(
        "INSERT INTO credentials
         (id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at)
         VALUES ({id}, {integration_id}, {slot}, {ciphertext}, {key_version}, {status}, {not_before}, {expires_at})
         RETURNING id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING credentials harus mengembalikan satu baris");

    from_row(&row)
}

pub async fn find_active(
    integration_id: Uuid,
    slot: &str,
) -> laravel::Result<Option<Credential>> {
    let row = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE integration_id = {integration_id}
           AND slot = {slot}
           AND status = 'active'"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_active_by_integration(integration_id: Uuid) -> laravel::Result<Vec<Credential>> {
    let rows = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE integration_id = {integration_id}
           AND status = 'active'
         ORDER BY slot ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn list_transition_by_integration(
    integration_id: Uuid,
) -> laravel::Result<Vec<Credential>> {
    let rows = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE integration_id = {integration_id}
           AND status = 'transition'
         ORDER BY slot ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn find_by_id(id: Uuid) -> laravel::Result<Option<Credential>> {
    let row = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE id = {id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn list_by_integration(integration_id: Uuid) -> laravel::Result<Vec<Credential>> {
    let rows = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE integration_id = {integration_id}
         ORDER BY slot ASC, created_at DESC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn list_needing_reencrypt(active_key_version: &str) -> laravel::Result<Vec<Credential>> {
    let rows = db::query!(
        "SELECT id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at
         FROM credentials
         WHERE key_version <> {active_key_version}
           AND status IN ('active', 'transition')
         ORDER BY created_at ASC"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}

pub async fn update_ciphertext(id: Uuid, sealed: &Sealed) -> laravel::Result<Option<Credential>> {
    let ciphertext = &sealed.ciphertext;
    let key_version = &sealed.key_version;
    let row = db::query!(
        "UPDATE credentials
         SET ciphertext = {ciphertext},
             key_version = {key_version},
             rotated_at = now()
         WHERE id = {id}
         RETURNING id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at"
    )
    .update_returning()
    .await?;

    row.as_ref().map(from_row).transpose()
}

pub async fn transition_and_activate(
    integration_id: Uuid,
    slot: &str,
    new_id: Uuid,
    sealed: &Sealed,
    expires_at: Option<Timestamp>,
) -> laravel::Result<Credential> {
    let ciphertext = sealed.ciphertext.clone();
    let key_version = sealed.key_version.clone();
    let slot_owned = slot.to_owned();

    db::transaction(async |tx| {
        db::query!(
            tx,
            "DELETE FROM credentials
             WHERE integration_id = {integration_id}
               AND slot = {slot_owned}
               AND status = 'retired'"
        )
        .delete()
        .await?;

        db::query!(
            tx,
            "UPDATE credentials
             SET status = 'retired', rotated_at = now()
             WHERE integration_id = {integration_id}
               AND slot = {slot_owned}
               AND status = 'transition'"
        )
        .update()
        .await?;

        db::query!(
            tx,
            "UPDATE credentials
             SET status = 'transition', rotated_at = now()
             WHERE integration_id = {integration_id}
               AND slot = {slot_owned}
               AND status = 'active'"
        )
        .update()
        .await?;

        let row = db::query!(
            tx,
            "INSERT INTO credentials
             (id, integration_id, slot, ciphertext, key_version, status, expires_at, rotated_at)
             VALUES ({new_id}, {integration_id}, {slot_owned}, {ciphertext}, {key_version}, 'active', {expires_at}, now())
             RETURNING id, integration_id, slot, ciphertext, key_version, status, not_before, expires_at, rotated_at, last_used_at, created_at"
        )
        .insert_returning()
        .await?
        .expect("INSERT ... RETURNING credentials harus mengembalikan satu baris");

        from_row(&row)
    })
    .await
}

pub async fn retire_transition(integration_id: Uuid, slot: &str) -> laravel::Result<u64> {
    let slot_owned = slot.to_owned();
    db::transaction(async |tx| {
        db::query!(
            tx,
            "DELETE FROM credentials
             WHERE integration_id = {integration_id}
               AND slot = {slot_owned}
               AND status = 'retired'"
        )
        .delete()
        .await?;

        db::query!(
            tx,
            "UPDATE credentials
             SET status = 'retired', rotated_at = now()
             WHERE integration_id = {integration_id}
               AND slot = {slot_owned}
               AND status = 'transition'"
        )
        .update()
        .await
    })
    .await
}

/// Kembalikan kredensial `transition` (versi N) menjadi `active` dan tandai `active` baru (versi N+1) sebagai `failed`
/// apabila uji koneksi setelah rotasi gagal pada tahap autentikasi (`PRD §6.4`).
pub async fn rollback_transition_for_integration(integration_id: Uuid) -> laravel::Result<u64> {
    db::transaction(async |tx| {
        let rows = db::query!(
            tx,
            "SELECT t.slot
             FROM credentials t
             INNER JOIN credentials a
               ON a.integration_id = t.integration_id
              AND a.slot = t.slot
              AND a.status = 'active'
             WHERE t.integration_id = {integration_id}
               AND t.status = 'transition'"
        )
        .select()
        .await?;

        let mut rolled_back = 0_u64;
        for row in rows {
            let slot: String = row.try_get("slot")?;

            db::query!(
                tx,
                "DELETE FROM credentials
                 WHERE integration_id = {integration_id}
                   AND slot = {slot}
                   AND status = 'failed'"
            )
            .delete()
            .await?;

            db::query!(
                tx,
                "UPDATE credentials
                 SET status = 'failed', rotated_at = now()
                 WHERE integration_id = {integration_id}
                   AND slot = {slot}
                   AND status = 'active'"
            )
            .update()
            .await?;

            let restored = db::query!(
                tx,
                "UPDATE credentials
                 SET status = 'active', rotated_at = now()
                 WHERE integration_id = {integration_id}
                   AND slot = {slot}
                   AND status = 'transition'"
            )
            .update()
            .await?;

            rolled_back += restored;
        }

        Ok(rolled_back)
    })
    .await
}

pub async fn touch_last_used(id: Uuid) -> laravel::Result<()> {
    db::query!(
        "UPDATE credentials
         SET last_used_at = now()
         WHERE id = {id}"
    )
    .update()
    .await?;

    Ok(())
}
