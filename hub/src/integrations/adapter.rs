//! Kontrak SPI adapter integrasi (`IntegrationAdapter`) dan tipe pendukung (Bagian F.1).

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use laravel::http::client::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::integration::Integration;
use crate::models::integration_endpoint::IntegrationEndpoint;

/// Wadah rahasia hasil dekripsi di memori untuk satu pemanggilan adapter.
///
/// Tidak mengimplementasikan `Serialize`; `Debug` hanya mencetak nama slot.
#[derive(Clone, Default)]
pub struct SecretBag {
    slots: HashMap<String, String>,
    fallbacks: HashMap<String, String>,
}

impl fmt::Debug for SecretBag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut keys: Vec<&str> = self.slots.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut fallback_keys: Vec<&str> = self.fallbacks.keys().map(String::as_str).collect();
        fallback_keys.sort_unstable();
        f.debug_struct("SecretBag")
            .field("slots", &keys)
            .field("fallbacks", &fallback_keys)
            .finish()
    }
}

impl SecretBag {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, slot: impl Into<String>, value: impl Into<String>) {
        self.slots.insert(slot.into(), value.into());
    }

    pub fn insert_fallback(&mut self, slot: impl Into<String>, value: impl Into<String>) {
        self.fallbacks.insert(slot.into(), value.into());
    }

    #[must_use]
    pub fn get(&self, slot: &str) -> Option<&str> {
        self.slots.get(slot).map(String::as_str)
    }

    #[must_use]
    pub fn get_fallback(&self, slot: &str) -> Option<&str> {
        self.fallbacks.get(slot).map(String::as_str)
    }

    #[must_use]
    pub fn has_fallbacks(&self) -> bool {
        !self.fallbacks.is_empty()
    }

    /// Promosikan seluruh kredensial masa `transition` menjadi slot aktif untuk satu kali retry zero-downtime.
    #[must_use]
    pub fn with_fallbacks_promoted(&self) -> Option<Self> {
        if self.fallbacks.is_empty() {
            return None;
        }
        let mut slots = self.slots.clone();
        for (k, v) in &self.fallbacks {
            slots.insert(k.clone(), v.clone());
        }
        Some(Self {
            slots,
            fallbacks: HashMap::new(),
        })
    }

    pub fn require(&self, slot: &str) -> Result<&str, AdapterError> {
        self.get(slot)
            .ok_or_else(|| AdapterError::MissingSecret(slot.to_owned()))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum Cursor {
    Page { page: u32, per_page: u32 },
    Offset { offset: u64, limit: u32 },
    Token { cursor: String, limit: Option<u32> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RawRecord {
    pub external_id: Option<String>,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CanonicalRecord {
    pub resource: String,
    pub external_id: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStage {
    Dns,
    Tls,
    Auth,
    Sample,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StageResult {
    pub stage: ConnectionStage,
    pub ok: bool,
    pub duration_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectionTest {
    pub ok: bool,
    pub stages: Vec<StageResult>,
}

impl ConnectionTest {
    #[must_use]
    pub fn from_stages(stages: Vec<StageResult>) -> Self {
        let ok = !stages.is_empty() && stages.iter().all(|s| s.ok);
        Self { ok, stages }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdapterOutput {
    pub records: Vec<RawRecord>,
    pub next_cursor: Option<Cursor>,
    pub exhausted: bool,
    pub total_reported: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushResult {
    pub accepted: usize,
    pub failed: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    MissingSecret(String),
    InvalidConfig(String),
    UnsupportedOperation(String),
    AuthFailed(String),
    Http {
        status: Option<u16>,
        message: String,
        retryable: bool,
    },
    Decode(String),
}

impl AdapterError {
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Http { retryable, .. } => *retryable,
            Self::MissingSecret(_)
            | Self::InvalidConfig(_)
            | Self::UnsupportedOperation(_)
            | Self::AuthFailed(_)
            | Self::Decode(_) => false,
        }
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSecret(slot) => write!(f, "rahasia slot `{slot}` tidak tersedia"),
            Self::InvalidConfig(msg) => write!(f, "konfigurasi adapter tidak valid: {msg}"),
            Self::UnsupportedOperation(op) => write!(f, "operasi tidak didukung adapter: {op}"),
            Self::AuthFailed(msg) => write!(f, "autentikasi ke sistem eksternal gagal: {msg}"),
            Self::Http {
                status: Some(status),
                message,
                ..
            } => write!(f, "permintaan HTTP gagal ({status}): {message}"),
            Self::Http {
                status: None,
                message,
                ..
            } => write!(f, "koneksi HTTP gagal: {message}"),
            Self::Decode(msg) => write!(f, "gagal mem-parse respons sistem eksternal: {msg}"),
        }
    }
}

impl std::error::Error for AdapterError {}

#[derive(Clone)]
pub struct AdapterContext {
    pub integration: Integration,
    pub secrets: SecretBag,
    pub endpoint: IntegrationEndpoint,
    pub params: Value,
    pub pagination: Option<Cursor>,
    pub http: Client,
}

impl fmt::Debug for AdapterContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdapterContext")
            .field("integration", &self.integration)
            .field("secrets", &self.secrets)
            .field("endpoint", &self.endpoint)
            .field("params", &self.params)
            .field("pagination", &self.pagination)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub trait IntegrationAdapter: Send + Sync {
    fn key(&self) -> &'static str;
    async fn test(&self, ctx: &AdapterContext) -> ConnectionTest;
    async fn fetch(&self, ctx: AdapterContext) -> Result<AdapterOutput, AdapterError>;
    async fn push(
        &self,
        ctx: AdapterContext,
        records: Vec<CanonicalRecord>,
    ) -> Result<PushResult, AdapterError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_bag_debug_redacts_values_and_require_validates() {
        let mut bag = SecretBag::new();
        assert!(bag.is_empty());

        bag.insert("client_secret", "super-rahasia-123");
        bag.insert("api_key", "kunci-rahasia-456");

        assert_eq!(bag.len(), 2);
        assert_eq!(bag.require("client_secret").unwrap(), "super-rahasia-123");
        assert_eq!(
            bag.require("missing").unwrap_err(),
            AdapterError::MissingSecret("missing".to_owned())
        );

        let dbg = format!("{bag:?}");
        assert!(!dbg.contains("super-rahasia-123"));
        assert!(!dbg.contains("kunci-rahasia-456"));
        assert!(dbg.contains("api_key"));
        assert!(dbg.contains("client_secret"));
    }

    #[test]
    fn cursor_serializes_and_deserializes_all_three_styles() {
        let cases = [
            Cursor::Page {
                page: 2,
                per_page: 100,
            },
            Cursor::Offset {
                offset: 500,
                limit: 50,
            },
            Cursor::Token {
                cursor: "next-abc".to_owned(),
                limit: Some(25),
            },
        ];

        for case in cases {
            let json = serde_json::to_string(&case).unwrap();
            let decoded: Cursor = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, case);
        }
    }

    #[test]
    fn connection_test_ok_only_when_all_stages_pass() {
        let empty = ConnectionTest::from_stages(vec![]);
        assert!(!empty.ok);

        let partial_fail = ConnectionTest::from_stages(vec![
            StageResult {
                stage: ConnectionStage::Dns,
                ok: true,
                duration_ms: 5,
                detail: "resolved".to_owned(),
            },
            StageResult {
                stage: ConnectionStage::Tls,
                ok: false,
                duration_ms: 10,
                detail: "cert expired".to_owned(),
            },
        ]);
        assert!(!partial_fail.ok);

        let all_pass = ConnectionTest::from_stages(vec![
            StageResult {
                stage: ConnectionStage::Dns,
                ok: true,
                duration_ms: 5,
                detail: "ok".to_owned(),
            },
            StageResult {
                stage: ConnectionStage::Tls,
                ok: true,
                duration_ms: 10,
                detail: "ok".to_owned(),
            },
            StageResult {
                stage: ConnectionStage::Auth,
                ok: true,
                duration_ms: 15,
                detail: "ok".to_owned(),
            },
            StageResult {
                stage: ConnectionStage::Sample,
                ok: true,
                duration_ms: 20,
                detail: "ok".to_owned(),
            },
        ]);
        assert!(all_pass.ok);
    }
}
