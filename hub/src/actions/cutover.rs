//! Utilitas cutover & verifikasi paritas gateway v1 vs v2 (T20, Bagian G.10 & N.4).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use laravel::http::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Jumlah minimum sampel record untuk verifikasi cutover (Bagian N.4).
pub const MIN_CUTOVER_SAMPLES: usize = 10;

/// Tanggal Sunset RFC 7231 bawaan untuk alias gateway v1 (masa paralel >= 14 hari).
pub const DEFAULT_V1_SUNSET: &str = "Wed, 30 Jun 2027 23:59:59 GMT";

/// Resolusi nilai header `Sunset` dari env `HUB_V1_SUNSET` atau default.
#[must_use]
pub fn v1_sunset_header_value() -> String {
    std::env::var("HUB_V1_SUNSET")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_V1_SUNSET.to_owned())
}

/// Pasang header standar depresiasi RFC 8594 (`Deprecation`, `Sunset`, `Link`) pada alias v1.
pub fn apply_v1_deprecation_headers(response: Response, successor_path: &str) -> Response {
    response
        .with_header("Deprecation", "true")
        .with_header("Sunset", v1_sunset_header_value())
        .with_header("Link", format!("<{successor_path}>; rel=\"successor-version\""))
}

#[derive(Debug)]
pub enum CutoverError {
    Io(std::io::Error),
    Json(serde_json::Error),
    InvalidInput(String),
    InsufficientSamples { found: usize, required: usize },
}

impl fmt::Display for CutoverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "Gagal membaca berkas sampel cutover: {err}"),
            Self::Json(err) => write!(f, "Format JSON sampel cutover tidak valid: {err}"),
            Self::InvalidInput(msg) => f.write_str(msg),
            Self::InsufficientSamples { found, required } => write!(
                f,
                "Jumlah sampel cutover kurang: ditemukan {found}, minimal {required} record."
            ),
        }
    }
}

impl std::error::Error for CutoverError {}

impl From<std::io::Error> for CutoverError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for CutoverError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CutoverVerifyOptions {
    pub min_samples: usize,
}

impl Default for CutoverVerifyOptions {
    fn default() -> Self {
        Self {
            min_samples: MIN_CUTOVER_SAMPLES,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SamplePair {
    pub v1: Value,
    pub v2: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FieldParityDiff {
    pub field: String,
    pub v1_value: Value,
    pub v2_value: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SampleParityDiff {
    pub external_id: String,
    pub reason: String,
    pub v1_sha256: Option<String>,
    pub v2_sha256: Option<String>,
    pub differing_fields: Vec<FieldParityDiff>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CutoverParityReport {
    pub passed: bool,
    pub total_samples: usize,
    pub matched_count: usize,
    pub mismatch_count: usize,
    pub missing_in_v2: Vec<String>,
    pub missing_in_v1: Vec<String>,
    pub diffs: Vec<SampleParityDiff>,
    pub verified_ids: Vec<String>,
}

/// Parse berkas sampel cutover JSON.
///
/// Mendukung:
/// - `{ "v1": [...], "v2": [...] }` (atau `{ "v1": { "data": [...] }, "v2": { "data": [...] } }`)
/// - `{ "samples": [ { "v1": {...}, "v2": {...} }, ... ] }`
/// - `[ { "v1": {...}, "v2": {...} }, ... ]`
pub fn parse_cutover_samples(raw_json: &str) -> Result<(Vec<Value>, Vec<Value>), CutoverError> {
    let parsed: Value = serde_json::from_str(raw_json)?;

    if let Some(arr) = parsed.as_array() {
        let pairs: Vec<SamplePair> = serde_json::from_value(Value::Array(arr.clone()))?;
        return Ok(pairs.into_iter().map(|p| (p.v1, p.v2)).unzip());
    }

    if let Some(samples) = parsed.get("samples").and_then(Value::as_array) {
        let pairs: Vec<SamplePair> = serde_json::from_value(Value::Array(samples.clone()))?;
        return Ok(pairs.into_iter().map(|p| (p.v1, p.v2)).unzip());
    }

    if let (Some(v1_val), Some(v2_val)) = (parsed.get("v1"), parsed.get("v2")) {
        let v1_list = extract_record_array(v1_val, "v1")?;
        let v2_list = extract_record_array(v2_val, "v2")?;
        return Ok((v1_list, v2_list));
    }

    Err(CutoverError::InvalidInput(
        "Format sampel harus berupa `{ \"v1\": [...], \"v2\": [...] }`, `{ \"samples\": [...] }`, atau array `{ \"v1\": ..., \"v2\": ... }`."
            .to_owned(),
    ))
}

fn extract_record_array(val: &Value, label: &str) -> Result<Vec<Value>, CutoverError> {
    if let Some(arr) = val.as_array() {
        return Ok(arr.clone());
    }
    if let Some(arr) = val.get("data").and_then(Value::as_array) {
        return Ok(arr.clone());
    }
    Err(CutoverError::InvalidInput(format!(
        "Bagian `{label}` harus berupa array record atau objek paginator dengan `data`."
    )))
}

/// Bandingkan sampel record v1 vs v2 dari path file JSON.
pub fn compare_v1_v2_samples_from_path(
    path: &Path,
    options: CutoverVerifyOptions,
) -> Result<CutoverParityReport, CutoverError> {
    let raw = std::fs::read_to_string(path)?;
    let (v1_records, v2_records) = parse_cutover_samples(&raw)?;
    compare_v1_v2_samples(&v1_records, &v2_records, options)
}

/// Bandingkan minimal 10 sampel record v1 vs v2 secara kanonis berdasarkan kunci UUID `id`/`external_id`.
///
/// Mendukung `nip: null` / `employee_number: null` dan `skpd: null` / `unit_kerja: null`.
pub fn compare_v1_v2_samples(
    v1_records: &[Value],
    v2_records: &[Value],
    options: CutoverVerifyOptions,
) -> Result<CutoverParityReport, CutoverError> {
    let mut v1_by_id: BTreeMap<Uuid, BTreeMap<String, Value>> = BTreeMap::new();
    for (idx, raw) in v1_records.iter().enumerate() {
        let (uuid, canonical) = canonicalize_record(raw)
            .map_err(|msg| CutoverError::InvalidInput(format!("Sampel v1[{idx}]: {msg}")))?;
        v1_by_id.insert(uuid, canonical);
    }

    let mut v2_by_id: BTreeMap<Uuid, BTreeMap<String, Value>> = BTreeMap::new();
    for (idx, raw) in v2_records.iter().enumerate() {
        let (uuid, canonical) = canonicalize_record(raw)
            .map_err(|msg| CutoverError::InvalidInput(format!("Sampel v2[{idx}]: {msg}")))?;
        v2_by_id.insert(uuid, canonical);
    }

    let all_ids: BTreeSet<Uuid> = v1_by_id.keys().chain(v2_by_id.keys()).copied().collect();
    if all_ids.len() < options.min_samples {
        return Err(CutoverError::InsufficientSamples {
            found: all_ids.len(),
            required: options.min_samples,
        });
    }

    let mut matched_count = 0_usize;
    let mut missing_in_v2 = Vec::new();
    let mut missing_in_v1 = Vec::new();
    let mut diffs = Vec::new();
    let mut verified_ids = Vec::new();

    for id in &all_ids {
        let id_str = id.to_string();
        match (v1_by_id.get(id), v2_by_id.get(id)) {
            (Some(c1), Some(c2)) => {
                let bytes1 = serde_json::to_vec(c1)?;
                let bytes2 = serde_json::to_vec(c2)?;
                if bytes1 == bytes2 {
                    matched_count += 1;
                    verified_ids.push(id_str);
                } else {
                    let differing_fields = diff_canonical_maps(c1, c2);
                    diffs.push(SampleParityDiff {
                        external_id: id_str,
                        reason: "Isi data kanonis berbeda antara v1 dan v2.".to_owned(),
                        v1_sha256: Some(sha256_hex(&bytes1)),
                        v2_sha256: Some(sha256_hex(&bytes2)),
                        differing_fields,
                    });
                }
            }
            (Some(c1), None) => {
                let bytes1 = serde_json::to_vec(c1)?;
                missing_in_v2.push(id_str.clone());
                diffs.push(SampleParityDiff {
                    external_id: id_str,
                    reason: "Record ditemukan di v1 tetapi hilang di v2.".to_owned(),
                    v1_sha256: Some(sha256_hex(&bytes1)),
                    v2_sha256: None,
                    differing_fields: Vec::new(),
                });
            }
            (None, Some(c2)) => {
                let bytes2 = serde_json::to_vec(c2)?;
                missing_in_v1.push(id_str.clone());
                diffs.push(SampleParityDiff {
                    external_id: id_str,
                    reason: "Record ditemukan di v2 tetapi tidak ada di v1.".to_owned(),
                    v1_sha256: None,
                    v2_sha256: Some(sha256_hex(&bytes2)),
                    differing_fields: Vec::new(),
                });
            }
            (None, None) => {}
        }
    }

    let mismatch_count = diffs.len();
    let passed = mismatch_count == 0
        && missing_in_v1.is_empty()
        && missing_in_v2.is_empty()
        && matched_count >= options.min_samples;

    Ok(CutoverParityReport {
        passed,
        total_samples: all_ids.len(),
        matched_count,
        mismatch_count,
        missing_in_v2,
        missing_in_v1,
        diffs,
        verified_ids,
    })
}

fn unwrap_record_object(raw: &Value) -> Result<&Map<String, Value>, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "Record sampel harus berupa objek JSON.".to_owned())?;
    if let Some(inner) = obj.get("data").and_then(Value::as_object) {
        return Ok(inner);
    }
    Ok(obj)
}

fn canonicalize_record(raw: &Value) -> Result<(Uuid, BTreeMap<String, Value>), String> {
    let obj = unwrap_record_object(raw)?;

    let raw_id = obj
        .get("external_id")
        .or_else(|| obj.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Kunci UUID `external_id` / `id` wajib ada dan tidak boleh kosong.".to_owned())?;

    let uuid = Uuid::parse_str(raw_id)
        .map_err(|_| format!("Kunci `{raw_id}` bukan UUID yang valid (NIP tidak boleh dipakai sebagai kunci)."))?;

    let is_v1_raw_shape = obj.contains_key("nama")
        || obj.contains_key("jenis")
        || obj.contains_key("skpd")
        || obj.contains_key("unit_kerja")
        || (obj.contains_key("id") && !obj.contains_key("external_id"));

    let mut out = BTreeMap::new();
    out.insert("external_id".to_owned(), Value::String(uuid.to_string()));

    if is_v1_raw_shape {
        insert_opt(&mut out, "employee_type", obj.get("jenis").or_else(|| obj.get("employee_type")));
        // `nip` nullable tetap dipertahankan eksplisit (`null` bila tidak ada)
        out.insert(
            "employee_number".to_owned(),
            normalize_value(obj.get("nip").or_else(|| obj.get("employee_number")).unwrap_or(&Value::Null)),
        );
        insert_opt(&mut out, "legacy_employee_number", obj.get("nip_lama").or_else(|| obj.get("legacy_employee_number")));
        insert_opt(&mut out, "national_employee_id", obj.get("pns_id").or_else(|| obj.get("national_employee_id")));
        insert_opt(&mut out, "full_name", obj.get("nama").or_else(|| obj.get("full_name")));
        insert_opt(&mut out, "full_name_with_titles", obj.get("nama_lengkap").or_else(|| obj.get("full_name_with_titles")));
        insert_opt(&mut out, "title_prefix", obj.get("gelar_depan").or_else(|| obj.get("title_prefix")));
        insert_opt(&mut out, "title_suffix", obj.get("gelar_belakang").or_else(|| obj.get("title_suffix")));
        insert_opt(&mut out, "gender", obj.get("jenis_kelamin").or_else(|| obj.get("gender")));
        insert_opt(&mut out, "birth_place", obj.get("tempat_lahir").or_else(|| obj.get("birth_place")));
        insert_opt_date(&mut out, "birth_date", obj.get("tanggal_lahir").or_else(|| obj.get("birth_date")));
        insert_opt(&mut out, "religion", obj.get("agama").or_else(|| obj.get("religion")));
        insert_opt(&mut out, "employment_status", obj.get("status").or_else(|| obj.get("employment_status")));
        insert_opt_date(&mut out, "started_at", obj.get("tanggal_mulai_bekerja").or_else(|| obj.get("started_at")));
        insert_opt_date(&mut out, "ended_at", obj.get("tanggal_selesai_bekerja").or_else(|| obj.get("ended_at")));

        // `tanggal_pensiun` bisa null atau objek `{ tanggal_pensiun: "..." }`
        if let Some(pens) = obj.get("tanggal_pensiun").or_else(|| obj.get("retirement_date")) {
            let val = match pens {
                Value::Object(inner) => inner.get("tanggal_pensiun").unwrap_or(&Value::Null),
                other => other,
            };
            out.insert("retirement_date".to_owned(), normalize_date_value(val));
        }

        insert_opt(&mut out, "years_of_service", obj.get("masa_kerja").or_else(|| obj.get("years_of_service")));

        // `skpd` nullable -> organization_* tetap ada (null bila skpd: null)
        match obj.get("skpd") {
            Some(Value::Object(skpd)) => {
                out.insert("organization_external_id".to_owned(), normalize_value(skpd.get("id").unwrap_or(&Value::Null)));
                out.insert("organization_name".to_owned(), normalize_value(skpd.get("nama").unwrap_or(&Value::Null)));
                out.insert("organization_short_name".to_owned(), normalize_value(skpd.get("singkatan").unwrap_or(&Value::Null)));
                out.insert("organization_type".to_owned(), normalize_value(skpd.get("jenis").unwrap_or(&Value::Null)));
            }
            Some(Value::Null) => {
                out.insert("organization_external_id".to_owned(), Value::Null);
                out.insert("organization_name".to_owned(), Value::Null);
                out.insert("organization_short_name".to_owned(), Value::Null);
                out.insert("organization_type".to_owned(), Value::Null);
            }
            None => {
                insert_opt(&mut out, "organization_external_id", obj.get("organization_external_id"));
                insert_opt(&mut out, "organization_name", obj.get("organization_name"));
                insert_opt(&mut out, "organization_short_name", obj.get("organization_short_name"));
                insert_opt(&mut out, "organization_type", obj.get("organization_type"));
            }
            Some(_) => {}
        }

        // `unit_kerja` nullable
        match obj.get("unit_kerja") {
            Some(Value::Object(unit)) => {
                out.insert("unit_external_id".to_owned(), normalize_value(unit.get("id").unwrap_or(&Value::Null)));
                out.insert("unit_name".to_owned(), normalize_value(unit.get("nama").unwrap_or(&Value::Null)));
            }
            Some(Value::Null) => {
                out.insert("unit_external_id".to_owned(), Value::Null);
                out.insert("unit_name".to_owned(), Value::Null);
            }
            None => {
                insert_opt(&mut out, "unit_external_id", obj.get("unit_external_id"));
                insert_opt(&mut out, "unit_name", obj.get("unit_name"));
            }
            Some(_) => {}
        }

        // `custom_fields: null` menjadi `[]` (Bagian G.7b)
        if let Some(cf) = obj.get("custom_fields") {
            let normalized_cf = match cf {
                Value::Null => Value::Array(Vec::new()),
                other => normalize_value(other),
            };
            out.insert("custom_fields".to_owned(), normalized_cf);
        }
    } else {
        for (k, v) in obj {
            // Abaikan metadata waktu sinkronisasi yang bersifat volatil antar eksekusi.
            if matches!(k.as_str(), "id" | "external_id" | "synced_at") {
                continue;
            }
            let normalized = if k == "custom_fields" && v.is_null() {
                Value::Array(Vec::new())
            } else {
                normalize_value(v)
            };
            out.insert(k.clone(), normalized);
        }
    }

    Ok((uuid, out))
}

fn insert_opt(out: &mut BTreeMap<String, Value>, key: &str, val: Option<&Value>) {
    if let Some(v) = val {
        out.insert(key.to_owned(), normalize_value(v));
    }
}

fn insert_opt_date(out: &mut BTreeMap<String, Value>, key: &str, val: Option<&Value>) {
    if let Some(v) = val {
        out.insert(key.to_owned(), normalize_date_value(v));
    }
}

fn normalize_date_value(val: &Value) -> Value {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.len() >= 10 && trimmed.as_bytes()[4] == b'-' && trimmed.as_bytes()[7] == b'-' {
                Value::String(trimmed[..10].to_owned())
            } else {
                Value::String(trimmed.to_owned())
            }
        }
        other => normalize_value(other),
    }
}

fn normalize_value(val: &Value) -> Value {
    match val {
        Value::String(s) => Value::String(s.trim().to_owned()),
        Value::Array(items) => Value::Array(items.iter().map(normalize_value).collect()),
        Value::Object(map) => {
            let mut sorted = Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                sorted.insert(k.clone(), normalize_value(&map[k]));
            }
            Value::Object(sorted)
        }
        other => other.clone(),
    }
}

fn diff_canonical_maps(
    c1: &BTreeMap<String, Value>,
    c2: &BTreeMap<String, Value>,
) -> Vec<FieldParityDiff> {
    let keys: BTreeSet<&String> = c1.keys().chain(c2.keys()).collect();
    let mut diffs = Vec::new();
    for key in keys {
        let v1 = c1.get(key).cloned().unwrap_or(Value::Null);
        let v2 = c2.get(key).cloned().unwrap_or(Value::Null);
        if v1 != v2 {
            diffs.push(FieldParityDiff {
                field: key.clone(),
                v1_value: v1,
                v2_value: v2,
            });
        }
    }
    diffs
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}
