//! Redaksi terpusat untuk payload JSON, header HTTP, URL, dan diff audit (Bagian E.4 & J.2).
//!
//! Semua logger, middleware audit, dan serializer wajib memanggil modul ini
//! daripada melakukan redaksi ad-hoc di masing-masing handler.

use std::collections::BTreeSet;

use laravel::http::HeaderMap;
use serde_json::{Map, Value, json};

/// Nilai pengganti standar untuk setiap field atau header sensitif yang disamarkan.
pub const REDACTED_VALUE: &str = "[REDACTED]";

/// Daftar nama field/header sensitif kanonis yang wajib disamarkan di log, audit, dan respons.
pub const SENSITIVE_FIELDS: &[&str] = &[
    "client_secret",
    "password",
    "passphrase",
    "aes_key",
    "token",
    "access_token",
    "refresh_token",
    "authorization",
    "api_key",
    "secret",
    "cookie",
    "set-cookie",
    "secret_ciphertext",
    "secret_hash",
];

const EXTRA_SENSITIVE_FIELDS: &[&str] = &[
    "proxy-authorization",
    "x-api-key",
    "x-auth-token",
    "password_confirmation",
    "current_password",
    "new_password",
    "private_key",
    "secret_key",
    "ciphertext",
    "id_token",
    "code_verifier",
];

const SENSITIVE_SUFFIXES: &[&str] = &[
    "_secret",
    "_password",
    "_passphrase",
    "_token",
    "_api_key",
    "_aes_key",
    "_ciphertext",
];

/// Periksa apakah nama field atau header termasuk dalam daftar merah sensitif.
///
/// Pencocokan bersifat *case-insensitive* dan berhati-hati agar field metadata
/// non-rahasia seperti `token_version`, `token_path`, `token_url`, `token_type`,
/// `client_id`, dan `key_version` tidak ikut tersamarkan.
#[must_use]
pub fn is_sensitive_field(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }

    let normalized_underscore = lower.replace('-', "_");
    let normalized_hyphen = lower.replace('_', "-");

    if SENSITIVE_FIELDS.iter().any(|field| {
        *field == lower || *field == normalized_underscore || *field == normalized_hyphen
    }) {
        return true;
    }

    if EXTRA_SENSITIVE_FIELDS.iter().any(|field| {
        *field == lower || *field == normalized_underscore || *field == normalized_hyphen
    }) {
        return true;
    }

    SENSITIVE_SUFFIXES
        .iter()
        .any(|suffix| normalized_underscore.ends_with(suffix))
}

/// Samarkan nilai sensitif di dalam `serde_json::Value` secara rekursif (salinan baru).
#[must_use]
pub fn redact_json(value: &Value) -> Value {
    let mut cloned = value.clone();
    redact_json_in_place(&mut cloned);
    cloned
}

fn is_diff_shape(map: &Map<String, Value>) -> bool {
    map.len() == 2 && map.contains_key("from") && map.contains_key("to")
}

/// Samarkan nilai sensitif di dalam `serde_json::Value` secara rekursif di tempat.
pub fn redact_json_in_place(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                if is_sensitive_field(key) {
                    if let Value::Object(diff_map) = val
                        && is_diff_shape(diff_map)
                    {
                        for side in ["from", "to"] {
                            if let Some(entry) = diff_map.get_mut(side)
                                && !entry.is_null()
                            {
                                *entry = Value::String(REDACTED_VALUE.to_owned());
                            }
                        }
                    } else if !val.is_null() {
                        *val = Value::String(REDACTED_VALUE.to_owned());
                    }
                } else {
                    redact_json_in_place(val);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                redact_json_in_place(item);
            }
        }
        Value::String(text) => {
            if text.contains("://") && (text.contains('@') || text.contains('?')) {
                *text = redact_url(text);
            } else if looks_like_auth_header_value(text) {
                *text = redact_auth_scheme(text);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn looks_like_auth_header_value(text: &str) -> bool {
    let trimmed = text.trim_start();
    let Some((scheme, rest)) = trimmed.split_once(' ') else {
        return false;
    };
    !rest.trim().is_empty()
        && (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic"))
}

fn redact_auth_scheme(text: &str) -> String {
    let trimmed = text.trim_start();
    if let Some((scheme, _)) = trimmed.split_once(' ') {
        format!("{scheme} {REDACTED_VALUE}")
    } else {
        REDACTED_VALUE.to_owned()
    }
}

/// Samarkan header HTTP menjadi objek JSON dengan seluruh header sensitif disamarkan.
#[must_use]
pub fn redact_headers(headers: &HeaderMap) -> Map<String, Value> {
    let pairs = headers.iter().map(|(name, value)| {
        let val = value.to_str().unwrap_or("<non-ascii>");
        (name.as_str(), val)
    });
    redact_header_pairs(pairs)
}

/// Samarkan koleksi pasangan `(nama, nilai)` header HTTP menjadi objek JSON.
pub fn redact_header_pairs<I, K, V>(headers: I) -> Map<String, Value>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut out = Map::new();
    for (name, value) in headers {
        let key = name.as_ref().to_ascii_lowercase();
        let val_str = value.as_ref();
        let safe_val = if is_sensitive_field(&key) || looks_like_auth_header_value(val_str) {
            REDACTED_VALUE.to_owned()
        } else {
            val_str.to_owned()
        };
        out.insert(key, Value::String(safe_val));
    }
    out
}

/// Samarkan kredensial userinfo dan parameter query sensitif pada URL.
#[must_use]
pub fn redact_url(raw_url: &str) -> String {
    let Ok(mut parsed) = laravel::http::client::reqwest::Url::parse(raw_url) else {
        return redact_query_string_only(raw_url);
    };

    if !parsed.username().is_empty() {
        let _ = parsed.set_username(REDACTED_VALUE);
    }
    if parsed.password().is_some() {
        let _ = parsed.set_password(Some(REDACTED_VALUE));
    }

    if let Some(query) = parsed.query().map(str::to_owned) {
        let redacted_query = redact_query_pairs(&query);
        parsed.set_query(Some(&redacted_query));
    }

    parsed.into()
}

fn redact_query_string_only(raw: &str) -> String {
    let Some((base, query)) = raw.split_once('?') else {
        return raw.to_owned();
    };
    format!("{base}?{}", redact_query_pairs(query))
}

fn redact_query_pairs(query: &str) -> String {
    query
        .split('&')
        .map(|pair| {
            if let Some((k, v)) = pair.split_once('=') {
                if is_sensitive_field(k) || k.eq_ignore_ascii_case("code") {
                    format!("{k}={REDACTED_VALUE}")
                } else {
                    format!("{k}={v}")
                }
            } else {
                pair.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Bangun diff JSON teredaksi dengan format `{"field": {"from": ..., "to": ...}}`.
///
/// Mengembalikan `None` apabila tidak ada perubahan setelah normalisasi.
/// Untuk field sensitif yang berubah, nilai `from` dan `to` tetap tercatat sebagai
/// `"[REDACTED]"` tanpa membocorkan nilai lama maupun nilai baru.
#[must_use]
pub fn compute_redacted_diff(before: &Value, after: &Value) -> Option<Value> {
    match (before, after) {
        (Value::Object(before_map), Value::Object(after_map)) => {
            let mut keys = BTreeSet::new();
            keys.extend(before_map.keys().map(String::as_str));
            keys.extend(after_map.keys().map(String::as_str));

            let mut diff = Map::new();
            for key in keys {
                let raw_from = before_map.get(key).unwrap_or(&Value::Null);
                let raw_to = after_map.get(key).unwrap_or(&Value::Null);
                if raw_from == raw_to {
                    continue;
                }

                if is_sensitive_field(key) {
                    let from_val = if raw_from.is_null() {
                        Value::Null
                    } else {
                        Value::String(REDACTED_VALUE.to_owned())
                    };
                    let to_val = if raw_to.is_null() {
                        Value::Null
                    } else {
                        Value::String(REDACTED_VALUE.to_owned())
                    };
                    diff.insert(
                        key.to_owned(),
                        json!({ "from": from_val, "to": to_val }),
                    );
                } else {
                    let from_redacted = redact_json(raw_from);
                    let to_redacted = redact_json(raw_to);
                    if from_redacted != to_redacted {
                        diff.insert(
                            key.to_owned(),
                            json!({ "from": from_redacted, "to": to_redacted }),
                        );
                    }
                }
            }

            if diff.is_empty() {
                None
            } else {
                Some(Value::Object(diff))
            }
        }
        _ => {
            if before == after {
                None
            } else {
                Some(json!({
                    "value": {
                        "from": redact_json(before),
                        "to": redact_json(after),
                    }
                }))
            }
        }
    }
}

/// Pindai teks untuk mendeteksi kebocoran rahasia yang diketahui (untuk audit keamanan & uji otomatis).
#[must_use]
pub fn find_secret_leaks(haystack: &str, known_secrets: &[&str]) -> Vec<String> {
    known_secrets
        .iter()
        .filter(|secret| !secret.is_empty() && haystack.contains(*secret))
        .map(|secret| (*secret).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use laravel::http::HeaderValue;
    use serde_json::json;

    use super::*;

    #[test]
    fn sensitive_fields_constant_covers_all_required_keys() {
        for required in [
            "client_secret",
            "password",
            "passphrase",
            "aes_key",
            "token",
            "access_token",
            "refresh_token",
            "authorization",
            "api_key",
            "secret",
            "cookie",
            "set-cookie",
            "secret_ciphertext",
            "secret_hash",
        ] {
            assert!(
                SENSITIVE_FIELDS.contains(&required),
                "SENSITIVE_FIELDS wajib memuat {required}"
            );
            assert!(is_sensitive_field(required));
            assert!(is_sensitive_field(&required.to_ascii_uppercase()));
        }

        // Pastikan field konfigurasi non-rahasia tidak ikut tersaring.
        for safe in [
            "client_id",
            "token_version",
            "token_path",
            "token_url",
            "token_type",
            "key_version",
            "auth_type",
        ] {
            assert!(!is_sensitive_field(safe), "{safe} bukan rahasia");
        }
    }

    #[test]
    fn redact_json_recursively_masks_nested_and_array_fields() {
        let input = json!({
            "client_id": "hub-corpu",
            "client_secret": "s3cr3t-1",
            "nested": {
                "password": "pw",
                "passphrase": "pp",
                "aes_key": "k3y",
                "token_path": "/oauth/token",
                "headers": {
                    "Authorization": "Bearer abc.def.ghi",
                    "Set-Cookie": "sid=xyz"
                }
            },
            "items": [
                { "api_key": "ak-1", "access_token": "at-1", "refresh_token": "rt-1" },
                { "secret_ciphertext": "hex", "secret_hash": "argon2", "secret": "s" }
            ]
        });

        let redacted = redact_json(&input);
        assert_eq!(redacted["client_id"], "hub-corpu");
        assert_eq!(redacted["client_secret"], REDACTED_VALUE);
        assert_eq!(redacted["nested"]["password"], REDACTED_VALUE);
        assert_eq!(redacted["nested"]["passphrase"], REDACTED_VALUE);
        assert_eq!(redacted["nested"]["aes_key"], REDACTED_VALUE);
        assert_eq!(redacted["nested"]["token_path"], "/oauth/token");
        assert_eq!(redacted["nested"]["headers"]["Authorization"], REDACTED_VALUE);
        assert_eq!(redacted["nested"]["headers"]["Set-Cookie"], REDACTED_VALUE);
        assert_eq!(redacted["items"][0]["api_key"], REDACTED_VALUE);
        assert_eq!(redacted["items"][0]["access_token"], REDACTED_VALUE);
        assert_eq!(redacted["items"][0]["refresh_token"], REDACTED_VALUE);
        assert_eq!(redacted["items"][1]["secret_ciphertext"], REDACTED_VALUE);
        assert_eq!(redacted["items"][1]["secret_hash"], REDACTED_VALUE);
        assert_eq!(redacted["items"][1]["secret"], REDACTED_VALUE);
    }

    #[test]
    fn redact_headers_masks_credentials_and_preserves_safe_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer secret-jwt"));
        headers.insert("cookie", HeaderValue::from_static("session=abc"));
        headers.insert("set-cookie", HeaderValue::from_static("session=xyz"));
        headers.insert("x-api-key", HeaderValue::from_static("kunci-rahasia"));
        headers.insert("x-correlation-id", HeaderValue::from_static("corr-123"));

        let map = redact_headers(&headers);
        assert_eq!(map["authorization"], REDACTED_VALUE);
        assert_eq!(map["cookie"], REDACTED_VALUE);
        assert_eq!(map["set-cookie"], REDACTED_VALUE);
        assert_eq!(map["x-api-key"], REDACTED_VALUE);
        assert_eq!(map["x-correlation-id"], "corr-123");
    }

    #[test]
    fn compute_redacted_diff_produces_structured_diff_without_leaking_secrets() {
        let before = json!({
            "name": "SIM-ASN Lama",
            "timeout_ms": 15000,
            "client_secret": "old-secret-value",
            "unchanged": "same"
        });
        let after = json!({
            "name": "SIM-ASN Baru",
            "timeout_ms": 15000,
            "client_secret": "new-secret-value",
            "unchanged": "same"
        });

        let diff = compute_redacted_diff(&before, &after).expect("diff harus ada");
        assert_eq!(
            diff,
            json!({
                "name": { "from": "SIM-ASN Lama", "to": "SIM-ASN Baru" },
                "client_secret": { "from": REDACTED_VALUE, "to": REDACTED_VALUE },
            })
        );
        let serialized = diff.to_string();
        assert!(!serialized.contains("old-secret-value"));
        assert!(!serialized.contains("new-secret-value"));
    }
}
