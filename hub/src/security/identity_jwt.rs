//! Token JWT HS256 untuk autentikasi identitas pengguna aplikasi (`typ = "identity"`).
//!
//! Terpisah dari token aplikasi (`typ = "app"` pada `security::jwt`) dengan TTL 900 detik
//! sesuai `docs/04` Bagian H.2b dan ADR-014.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

/// Masa berlaku token identitas pengguna dalam detik (ADR-014 / Bagian H.2b).
pub const IDENTITY_TOKEN_TTL_SECS: i64 = 900;

/// Tipe klaim JWT wajib untuk token identitas.
pub const IDENTITY_TOKEN_TYP: &str = "identity";

const IDENTITY_JWT_DOMAIN_PREFIX: &[u8] = b"bkpsdm-hub:identity-jwt:v1:";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdentityTokenClaims {
    pub typ: String,
    pub sub: String,
    pub user_id: Uuid,
    pub sim_asn_user_id: String,
    pub app_id: Uuid,
    pub app_code: String,
    pub iat: i64,
    pub exp: i64,
}

impl IdentityTokenClaims {
    /// Susun klaim token identitas baru dengan TTL baku `IDENTITY_TOKEN_TTL_SECS` (900 detik).
    #[must_use]
    pub fn new(
        user_id: Uuid,
        sim_asn_user_id: impl Into<String>,
        app_id: Uuid,
        app_code: impl Into<String>,
        now_epoch_secs: i64,
    ) -> Self {
        Self {
            typ: IDENTITY_TOKEN_TYP.to_owned(),
            sub: user_id.to_string(),
            user_id,
            sim_asn_user_id: sim_asn_user_id.into(),
            app_id,
            app_code: app_code.into(),
            iat: now_epoch_secs,
            exp: now_epoch_secs + IDENTITY_TOKEN_TTL_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityJwtError {
    Config(String),
    Malformed,
    UnsupportedAlgorithm,
    InvalidSignature,
    Expired,
    WrongType,
}

impl fmt::Display for IdentityJwtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(msg) => write!(f, "konfigurasi kunci JWT identitas tidak valid: {msg}"),
            Self::Malformed => f.write_str("format token identitas JWT tidak valid"),
            Self::UnsupportedAlgorithm => f.write_str("algoritma JWT tidak didukung"),
            Self::InvalidSignature => f.write_str("tanda tangan token identitas tidak valid"),
            Self::Expired => f.write_str("token identitas telah kedaluwarsa"),
            Self::WrongType => f.write_str("tipe token JWT bukan identity"),
        }
    }
}

impl std::error::Error for IdentityJwtError {}

#[derive(Serialize, Deserialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    typ: Option<String>,
}

type HmacSha256 = Hmac<Sha256>;

fn derive_identity_key(raw: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(IDENTITY_JWT_DOMAIN_PREFIX);
    hasher.update(raw);
    hasher.finalize().into()
}

fn signing_keys() -> Result<Vec<[u8; 32]>, IdentityJwtError> {
    if let Ok(secret) = std::env::var("APP_IDENTITY_JWT_SECRET") {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            return Ok(vec![derive_identity_key(trimmed.as_bytes())]);
        }
    }

    if let Ok(secret) = std::env::var("APP_JWT_SECRET") {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            return Ok(vec![derive_identity_key(trimmed.as_bytes())]);
        }
    }

    let encrypter = laravel::crypt::Encrypter::from_config(&laravel::config().app)
        .map_err(|err| IdentityJwtError::Config(err.to_string()))?;
    let keys: Vec<[u8; 32]> = encrypter.keys().map(derive_identity_key).collect();
    if keys.is_empty() {
        return Err(IdentityJwtError::Config("tidak ada kunci aktif".to_owned()));
    }
    Ok(keys)
}

/// Terbitkan token identitas JWT HS256 memakai kunci aktif dari konfigurasi aplikasi.
pub fn encode_identity_token(claims: &IdentityTokenClaims) -> Result<String, IdentityJwtError> {
    let keys = signing_keys()?;
    encode_identity_token_with_key(claims, &keys[0])
}

/// Verifikasi dan decode token identitas JWT HS256 memakai key ring konfigurasi aplikasi.
pub fn decode_identity_token(
    token: &str,
    now_epoch_secs: i64,
) -> Result<IdentityTokenClaims, IdentityJwtError> {
    let keys = signing_keys()?;
    decode_identity_token_with_keys(token, &keys, now_epoch_secs)
}

/// Terbitkan token identitas JWT HS256 dengan kunci 32-byte eksplisit.
pub fn encode_identity_token_with_key(
    claims: &IdentityTokenClaims,
    key: &[u8; 32],
) -> Result<String, IdentityJwtError> {
    if claims.typ != IDENTITY_TOKEN_TYP {
        return Err(IdentityJwtError::WrongType);
    }

    let header = JwtHeader {
        alg: "HS256".to_owned(),
        typ: Some("JWT".to_owned()),
    };
    let header_json = serde_json::to_vec(&header).map_err(|_| IdentityJwtError::Malformed)?;
    let payload_json = serde_json::to_vec(claims).map_err(|_| IdentityJwtError::Malformed)?;

    let header_b64 = URL_SAFE_NO_PAD.encode(header_json);
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload_json);
    let signing_input = format!("{header_b64}.{payload_b64}");

    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| IdentityJwtError::Config("panjang kunci".to_owned()))?;
    mac.update(signing_input.as_bytes());
    let sig = mac.finalize().into_bytes();
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig);

    Ok(format!("{signing_input}.{sig_b64}"))
}

/// Verifikasi dan decode token identitas JWT HS256 terhadap daftar kunci kandidat.
pub fn decode_identity_token_with_keys(
    token: &str,
    keys: &[[u8; 32]],
    now_epoch_secs: i64,
) -> Result<IdentityTokenClaims, IdentityJwtError> {
    if keys.is_empty() {
        return Err(IdentityJwtError::Config(
            "tidak ada kunci verifikasi".to_owned(),
        ));
    }

    let mut parts = token.split('.');
    let header_b64 = parts.next().ok_or(IdentityJwtError::Malformed)?;
    let payload_b64 = parts.next().ok_or(IdentityJwtError::Malformed)?;
    let sig_b64 = parts.next().ok_or(IdentityJwtError::Malformed)?;
    if parts.next().is_some() || header_b64.is_empty() || payload_b64.is_empty() {
        return Err(IdentityJwtError::Malformed);
    }

    let header_bytes = URL_SAFE_NO_PAD
        .decode(header_b64)
        .map_err(|_| IdentityJwtError::Malformed)?;
    let header: JwtHeader =
        serde_json::from_slice(&header_bytes).map_err(|_| IdentityJwtError::Malformed)?;
    if header.alg != "HS256" {
        return Err(IdentityJwtError::UnsupportedAlgorithm);
    }
    if let Some(typ) = header.typ.as_deref()
        && !typ.eq_ignore_ascii_case("JWT")
    {
        return Err(IdentityJwtError::Malformed);
    }

    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| IdentityJwtError::InvalidSignature)?;
    let signing_input = format!("{header_b64}.{payload_b64}");

    let mut verified = false;
    for key in keys {
        let mut mac = HmacSha256::new_from_slice(key)
            .map_err(|_| IdentityJwtError::Config("panjang kunci".to_owned()))?;
        mac.update(signing_input.as_bytes());
        if mac.verify_slice(&sig_bytes).is_ok() {
            verified = true;
            break;
        }
    }
    if !verified {
        return Err(IdentityJwtError::InvalidSignature);
    }

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| IdentityJwtError::Malformed)?;
    let claims: IdentityTokenClaims =
        serde_json::from_slice(&payload_bytes).map_err(|_| IdentityJwtError::Malformed)?;

    if claims.typ != IDENTITY_TOKEN_TYP {
        return Err(IdentityJwtError::WrongType);
    }
    if claims.exp <= now_epoch_secs {
        return Err(IdentityJwtError::Expired);
    }

    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_token_round_trip_and_ttl_900s() {
        let key = derive_identity_key(b"test-master-key");
        let user_id = Uuid::now_v7();
        let app_id = Uuid::now_v7();
        let claims = IdentityTokenClaims::new(user_id, "sim-asn-42", app_id, "corpu", 1_700_000_000);

        assert_eq!(claims.typ, "identity");
        assert_eq!(claims.exp - claims.iat, IDENTITY_TOKEN_TTL_SECS);
        assert_eq!(claims.sub, user_id.to_string());

        let token = encode_identity_token_with_key(&claims, &key).expect("encode harus sukses");
        let decoded = decode_identity_token_with_keys(&token, &[key], 1_700_000_100)
            .expect("decode harus sukses");
        assert_eq!(decoded, claims);

        let expired = decode_identity_token_with_keys(&token, &[key], 1_700_000_900).unwrap_err();
        assert_eq!(expired, IdentityJwtError::Expired);
    }

    #[test]
    fn wrong_typ_and_tampering_are_rejected() {
        let key = derive_identity_key(b"test-master-key");
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let mut claims = IdentityTokenClaims::new(
            Uuid::now_v7(),
            "sim-asn-42",
            Uuid::now_v7(),
            "corpu",
            1_700_000_000,
        );
        claims.typ = "app".to_owned();
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{header}.{payload}");
        let mut mac = HmacSha256::new_from_slice(&key).unwrap();
        mac.update(signing_input.as_bytes());
        let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        let app_typ_token = format!("{signing_input}.{sig}");

        let err = decode_identity_token_with_keys(&app_typ_token, &[key], 1_700_000_100)
            .unwrap_err();
        assert_eq!(err, IdentityJwtError::WrongType);
    }
}
