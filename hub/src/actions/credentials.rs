//! Use case pengelolaan kredensial integrasi terenkripsi dan rotasi kunci.

use std::fmt;

use laravel::db;
use laravel::time::Timestamp;
use uuid::Uuid;

use crate::crypto::{CredentialBox, CryptError};
use crate::integrations::adapter::SecretBag;
use crate::models::credential::{self, Credential};

#[derive(Debug)]
pub enum CredentialActionError {
    Validation(String),
    NotFound,
    Crypto(CryptError),
    Internal(laravel::Error),
}

impl fmt::Display for CredentialActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("Kredensial tidak ditemukan."),
            Self::Crypto(err) => write!(f, "{err}"),
            Self::Internal(err) => write!(f, "kesalahan internal: {err}"),
        }
    }
}

impl std::error::Error for CredentialActionError {}

impl From<CryptError> for CredentialActionError {
    fn from(err: CryptError) -> Self {
        Self::Crypto(err)
    }
}

impl From<laravel::Error> for CredentialActionError {
    fn from(err: laravel::Error) -> Self {
        Self::Internal(err)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReencryptReport {
    pub total_checked: usize,
    pub reencrypted: usize,
    pub active_key_version: String,
}

fn validate_slot(slot: &str) -> Result<&str, CredentialActionError> {
    let trimmed = slot.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.'));
    if !valid {
        return Err(CredentialActionError::Validation(
            "Nama slot kredensial tidak valid.".to_owned(),
        ));
    }
    Ok(trimmed)
}

/// Enkripsi dan simpan kredensial baru berstatus `active`.
pub async fn store_credential(
    crypto_box: &CredentialBox,
    integration_id: Uuid,
    slot: &str,
    plaintext: &str,
    expires_at: Option<Timestamp>,
) -> Result<Credential, CredentialActionError> {
    let slot = validate_slot(slot)?;
    if plaintext.is_empty() {
        return Err(CredentialActionError::Validation(
            "Nilai kredensial wajib diisi.".to_owned(),
        ));
    }

    let sealed = crypto_box.seal(plaintext)?;
    let record = credential::insert(
        Uuid::now_v7(),
        integration_id,
        slot,
        &sealed,
        "active",
        None,
        expires_at,
    )
    .await?;

    Ok(record)
}

/// Rotasi kredensial slot: memindahkan nilai `active` lama ke `transition` dan mengaktifkan yang baru.
pub async fn rotate_credential(
    crypto_box: &CredentialBox,
    integration_id: Uuid,
    slot: &str,
    new_plaintext: &str,
    expires_at: Option<Timestamp>,
) -> Result<Credential, CredentialActionError> {
    let slot = validate_slot(slot)?;
    if new_plaintext.is_empty() {
        return Err(CredentialActionError::Validation(
            "Nilai kredensial baru wajib diisi.".to_owned(),
        ));
    }

    let sealed = crypto_box.seal(new_plaintext)?;
    let record = credential::transition_and_activate(
        integration_id,
        slot,
        Uuid::now_v7(),
        &sealed,
        expires_at,
    )
    .await?;

    Ok(record)
}

/// Pensiunkan kredensial berstatus `transition` untuk `(integration_id, slot)`.
pub async fn retire_transition_credential(
    integration_id: Uuid,
    slot: &str,
) -> Result<u64, CredentialActionError> {
    let slot = validate_slot(slot)?;
    Ok(credential::retire_transition(integration_id, slot).await?)
}

/// Dekripsi kredensial aktif di memori.
///
/// Hanya untuk pemanggilan internal adapter; dilarang keras dipanggil dari handler HTTP.
pub async fn open_active_credential(
    crypto_box: &CredentialBox,
    integration_id: Uuid,
    slot: &str,
) -> Result<String, CredentialActionError> {
    let slot = validate_slot(slot)?;
    let record = credential::find_active(integration_id, slot)
        .await?
        .ok_or(CredentialActionError::NotFound)?;

    let plaintext = crypto_box.open(&record.as_sealed())?;
    credential::touch_last_used(record.id).await?;
    Ok(plaintext)
}

/// Dekripsi seluruh kredensial aktif dan transisi integrasi ke dalam `SecretBag` di memori.
///
/// Hanya untuk pemanggilan internal mesin sinkronisasi dan pengujian adapter;
/// dilarang keras dipanggil dari handler HTTP atau dicatat ke log.
pub async fn load_secret_bag(
    crypto_box: &CredentialBox,
    integration_id: Uuid,
) -> Result<SecretBag, CredentialActionError> {
    let records = credential::list_active_by_integration(integration_id).await?;
    let transition_records = credential::list_transition_by_integration(integration_id).await?;
    let mut bag = SecretBag::new();

    for record in records {
        let plaintext = crypto_box.open(&record.as_sealed())?;
        bag.insert(record.slot, plaintext);
        credential::touch_last_used(record.id).await?;
    }

    for record in transition_records {
        let plaintext = crypto_box.open(&record.as_sealed())?;
        bag.insert_fallback(record.slot, plaintext);
    }

    Ok(bag)
}

/// Rollback kredensial rotasi yang gagal autentikasi (`active` -> `failed`, `transition` -> `active`).
pub async fn rollback_failed_rotations(
    integration_id: Uuid,
) -> Result<u64, CredentialActionError> {
    Ok(credential::rollback_transition_for_integration(integration_id).await?)
}

/// Enkripsi ulang seluruh baris kredensial yang belum memakai `key_version` aktif.
pub async fn reencrypt_all(
    crypto_box: &CredentialBox,
    dry_run: bool,
) -> Result<ReencryptReport, CredentialActionError> {
    let active_key_version = crypto_box.active_key_version().to_owned();
    let candidates = credential::list_needing_reencrypt(&active_key_version).await?;

    let mut resealed = Vec::with_capacity(candidates.len());
    for row in &candidates {
        let plaintext = crypto_box.open(&row.as_sealed())?;
        if !dry_run {
            resealed.push((row.id, crypto_box.seal(&plaintext)?));
        }
    }

    if dry_run {
        return Ok(ReencryptReport {
            total_checked: candidates.len(),
            reencrypted: 0,
            active_key_version,
        });
    }

    let reencrypted = db::transaction(async |_| -> laravel::Result<usize> {
        let mut count = 0_usize;
        for (id, sealed) in &resealed {
            credential::update_ciphertext(*id, sealed).await?;
            count += 1;
        }
        Ok(count)
    })
    .await?;

    Ok(ReencryptReport {
        total_checked: candidates.len(),
        reencrypted,
        active_key_version,
    })
}
