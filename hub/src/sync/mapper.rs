//! Mesin pemetaan field, transformasi nilai, dan penghitungan checksum kanonis.

use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};

use serde_json::{Map, Number, Value};
use sha2::{Digest as _, Sha256};

use crate::models::field_mapping::FieldMapping;

#[derive(Debug, Clone, PartialEq)]
pub struct MappedRecord {
    pub external_id: String,
    pub payload: Value,
    pub checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingError {
    MissingRequiredField(String),
    MissingExternalId,
    InvalidTransform(String),
}

impl fmt::Display for MappingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRequiredField(field) => {
                write!(f, "field wajib `{field}` kosong atau tidak tersedia")
            }
            Self::MissingExternalId => {
                f.write_str("field `external_id` wajib terpetakan dan tidak boleh kosong")
            }
            Self::InvalidTransform(msg) => write!(f, "transformasi tidak valid: {msg}"),
        }
    }
}

impl std::error::Error for MappingError {}

fn canonicalize_json(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.clone(), canonicalize_json(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

/// Hitung checksum SHA-256 deterministik atas payload JSON kanonis (`sha256:...`).
#[must_use]
pub fn compute_checksum(payload: &Value) -> String {
    let canonical = canonicalize_json(payload);
    let bytes = serde_json::to_vec(&canonical).expect("nilai JSON valid selalu terserialisasi");
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    format!("sha256:{hex}")
}

fn extract_dotted_path(root: &Value, path: &str) -> Value {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Value::Null;
    }

    let mut current = root;
    for segment in trimmed.split('.') {
        match current {
            Value::Object(map) => match map.get(segment) {
                Some(next) if !next.is_null() => current = next,
                _ => return Value::Null,
            },
            _ => return Value::Null,
        }
    }
    current.clone()
}

fn parse_default_value(raw: &str) -> Value {
    serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}

fn parse_iso8601_date(raw: &str) -> Result<String, MappingError> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(MappingError::InvalidTransform(format!(
            "bukan tanggal ISO-8601: `{trimmed}`"
        )));
    }
    let date_part = &trimmed[..10];
    let valid_digits = date_part
        .bytes()
        .enumerate()
        .all(|(idx, b)| idx == 4 || idx == 7 || b.is_ascii_digit());
    if !valid_digits {
        return Err(MappingError::InvalidTransform(format!(
            "bukan tanggal ISO-8601: `{trimmed}`"
        )));
    }
    Ok(date_part.to_owned())
}

fn apply_single_transform(
    val: Value,
    step: &str,
    lookups: &HashMap<String, Value>,
) -> Result<Value, MappingError> {
    let step = step.trim();
    if step.is_empty() {
        return Ok(val);
    }

    if let Some(lookup_name) = step.strip_prefix("lookup:") {
        let table = lookups.get(lookup_name).ok_or_else(|| {
            MappingError::InvalidTransform(format!("tabel lookup `{lookup_name}` tidak ditemukan"))
        })?;
        return Ok(match val {
            Value::Null => Value::Null,
            Value::String(ref s) => table
                .get(s.as_str())
                .cloned()
                .unwrap_or_else(|| Value::String(s.clone())),
            Value::Number(ref n) => table
                .get(n.to_string())
                .cloned()
                .unwrap_or(Value::Number(n.clone())),
            Value::Bool(b) => table
                .get(if b { "true" } else { "false" })
                .cloned()
                .unwrap_or(Value::Bool(b)),
            other => other,
        });
    }

    match step {
        "trim" => Ok(match val {
            Value::String(s) => Value::String(s.trim().to_owned()),
            other => other,
        }),
        "upper" => Ok(match val {
            Value::String(s) => Value::String(s.to_uppercase()),
            other => other,
        }),
        "lower" => Ok(match val {
            Value::String(s) => Value::String(s.to_lowercase()),
            other => other,
        }),
        "iso8601_date" => match val {
            Value::Null => Ok(Value::Null),
            Value::String(s) if s.trim().is_empty() => Ok(Value::Null),
            Value::String(s) => Ok(Value::String(parse_iso8601_date(&s)?)),
            other => Err(MappingError::InvalidTransform(format!(
                "iso8601_date mengharapkan string, mendapat {other}"
            ))),
        },
        "iso8601" => match val {
            Value::Null => Ok(Value::Null),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    Ok(Value::Null)
                } else {
                    Ok(Value::String(trimmed.to_owned()))
                }
            }
            other => Err(MappingError::InvalidTransform(format!(
                "iso8601 mengharapkan string, mendapat {other}"
            ))),
        },
        "decimal" => match val {
            Value::Null => Ok(Value::Null),
            Value::Number(n) => Ok(Value::Number(n)),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Ok(Value::Null);
                }
                let num = trimmed.parse::<Number>().map_err(|_| {
                    MappingError::InvalidTransform(format!("bukan angka desimal valid: `{trimmed}`"))
                })?;
                Ok(Value::Number(num))
            }
            other => Err(MappingError::InvalidTransform(format!(
                "decimal mengharapkan angka/string, mendapat {other}"
            ))),
        },
        other => Err(MappingError::InvalidTransform(format!(
            "langkah `{other}` tidak dikenal"
        ))),
    }
}

fn is_missing_required(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

/// Terapkan daftar `FieldMapping` dan `value_lookups` pada satu record mentah sumber.
pub fn apply_mappings(
    raw: &Value,
    mappings: &[FieldMapping],
    lookups: &HashMap<String, Value>,
) -> Result<MappedRecord, MappingError> {
    let mut external_id: Option<String> = None;
    let mut payload_map = Map::new();

    for mapping in mappings {
        let mut val = extract_dotted_path(raw, &mapping.source_path);
        if val.is_null()
            && let Some(def) = mapping.default_value.as_deref()
        {
            val = parse_default_value(def);
        }

        if let Some(transform) = mapping.transform.as_deref() {
            for step in transform.split('|') {
                val = apply_single_transform(val, step, lookups)?;
            }
        }

        if mapping.is_required && is_missing_required(&val) {
            return Err(MappingError::MissingRequiredField(
                mapping.target_path.clone(),
            ));
        }

        if mapping.target_path == "external_id" {
            let ext = match &val {
                Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            external_id = ext;
        } else {
            payload_map.insert(mapping.target_path.clone(), val);
        }
    }

    let external_id = external_id.ok_or(MappingError::MissingExternalId)?;
    let payload = Value::Object(payload_map);
    let checksum = compute_checksum(&payload);

    Ok(MappedRecord {
        external_id,
        payload,
        checksum,
    })
}

fn set_dotted_path(root: &mut Map<String, Value>, path: &str, value: Value) {
    let segments: Vec<&str> = path
        .trim()
        .split('.')
        .filter(|seg| !seg.trim().is_empty())
        .collect();
    if segments.is_empty() {
        return;
    }

    let mut current = root;
    for seg in &segments[..segments.len() - 1] {
        let entry = current
            .entry((*seg).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        current = entry
            .as_object_mut()
            .expect("baru dipastikan berupa object JSON");
    }

    if let Some(last) = segments.last() {
        current.insert((*last).to_owned(), value);
    }
}

fn apply_outbound_lookup(
    val: Value,
    step: &str,
    lookups: &HashMap<String, Value>,
) -> Result<Value, MappingError> {
    let Some(lookup_name) = step.strip_prefix("lookup:") else {
        return apply_single_transform(val, step, lookups);
    };
    let table = lookups.get(lookup_name).ok_or_else(|| {
        MappingError::InvalidTransform(format!("tabel lookup `{lookup_name}` tidak ditemukan"))
    })?;

    if let Some(obj) = table.as_object() {
        let key_str = match &val {
            Value::Null => return Ok(Value::Null),
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
            other => return Ok(other.clone()),
        };
        if let Some(found) = obj.get(&key_str) {
            return Ok(found.clone());
        }
        if let Some((orig_key, _)) = obj.iter().find(|(_, v)| v.as_str() == Some(key_str.as_str()))
        {
            return Ok(Value::String(orig_key.clone()));
        }
    }

    Ok(val)
}

/// Terapkan `FieldMapping` secara outbound dari payload kanonis HUB ke bentuk sistem tujuan eksternal.
pub fn apply_outbound_mappings(
    canonical_payload: &Value,
    external_id_hint: Option<&str>,
    mappings: &[FieldMapping],
    lookups: &HashMap<String, Value>,
) -> Result<Value, MappingError> {
    if mappings.is_empty() {
        return Ok(canonical_payload.clone());
    }

    let mut out = Map::new();
    for mapping in mappings {
        let mut val = extract_dotted_path(canonical_payload, &mapping.target_path);
        if val.is_null() && mapping.target_path == "external_id"
            && let Some(hint) = external_id_hint
            && !hint.trim().is_empty()
        {
            val = Value::String(hint.trim().to_owned());
        }
        if val.is_null() {
            val = extract_dotted_path(canonical_payload, &mapping.source_path);
        }
        if val.is_null()
            && let Some(def) = mapping.default_value.as_deref()
        {
            val = parse_default_value(def);
        }

        if let Some(transform) = mapping.transform.as_deref() {
            for step in transform.split('|') {
                val = apply_outbound_lookup(val, step.trim(), lookups)?;
            }
        }

        if mapping.is_required && is_missing_required(&val) {
            return Err(MappingError::MissingRequiredField(
                mapping.target_path.clone(),
            ));
        }

        set_dotted_path(&mut out, &mapping.source_path, val);
    }

    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn fm(
        source: &str,
        target: &str,
        transform: Option<&str>,
        is_required: bool,
        default_value: Option<&str>,
    ) -> FieldMapping {
        FieldMapping {
            id: Uuid::nil(),
            endpoint_id: Uuid::nil(),
            source_path: source.to_owned(),
            target_path: target.to_owned(),
            transform: transform.map(str::to_owned),
            is_required,
            default_value: default_value.map(str::to_owned),
        }
    }

    #[test]
    fn maps_nested_nulls_defaults_and_transforms_safely() {
        let raw = json!({
            "id": "934cf6d8-e244-4e17-9555-f67a4dbd64f7",
            "jenis": "PNS",
            "nip": null,
            "nama": "  Budi Santoso ",
            "tanggal_lahir": "1980-01-01T00:00:00Z",
            "tanggal_pensiun": null,
            "skpd": null,
            "custom_fields": null
        });

        let mappings = vec![
            fm("id", "external_id", None, true, None),
            fm("jenis", "employee_type", Some("trim|lookup:jenis_pegawai"), true, None),
            fm("nip", "employee_number", None, false, None),
            fm("nama", "full_name", Some("trim"), true, None),
            fm("tanggal_lahir", "birth_date", Some("iso8601_date"), false, None),
            fm(
                "tanggal_pensiun.tanggal_pensiun",
                "retirement_date",
                Some("iso8601_date"),
                false,
                None,
            ),
            fm("skpd.nama", "organization_name", None, false, None),
            fm("custom_fields", "custom_fields", None, false, Some("[]")),
        ];

        let mut lookups = HashMap::new();
        lookups.insert("jenis_pegawai".to_owned(), json!({ "PNS": "pns" }));

        let mapped = apply_mappings(&raw, &mappings, &lookups).expect("mapping harus sukses");
        assert_eq!(mapped.external_id, "934cf6d8-e244-4e17-9555-f67a4dbd64f7");
        assert_eq!(mapped.payload["employee_type"], "pns");
        assert_eq!(mapped.payload["employee_number"], Value::Null);
        assert_eq!(mapped.payload["full_name"], "Budi Santoso");
        assert_eq!(mapped.payload["birth_date"], "1980-01-01");
        assert_eq!(mapped.payload["retirement_date"], Value::Null);
        assert_eq!(mapped.payload["organization_name"], Value::Null);
        assert_eq!(mapped.payload["custom_fields"], json!([]));
        assert!(mapped.checksum.starts_with("sha256:"));
        assert_eq!(mapped.checksum.len(), 71);
    }

    #[test]
    fn required_field_missing_returns_error() {
        let raw = json!({ "id": "uuid-1", "nama": "   " });
        let mappings = vec![
            fm("id", "external_id", None, true, None),
            fm("nama", "full_name", Some("trim"), true, None),
        ];

        let err = apply_mappings(&raw, &mappings, &HashMap::new()).unwrap_err();
        assert_eq!(
            err,
            MappingError::MissingRequiredField("full_name".to_owned())
        );
    }

    #[test]
    fn compute_checksum_is_key_order_independent() {
        let a = json!({ "b": 2, "a": { "y": 1, "x": 0 } });
        let b = json!({ "a": { "x": 0, "y": 1 }, "b": 2 });
        assert_eq!(compute_checksum(&a), compute_checksum(&b));
    }
}
