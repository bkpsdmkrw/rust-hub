//! Handler HTTP API konsumen (`/api/v1/*`) dan helper bersama parsing query/auth.

pub mod apps;
pub mod integrations;
pub mod oauth;
pub mod resources;
pub mod sync_jobs;
pub mod webhooks;

use std::collections::HashMap;

use laravel::http::{Request, Response, StatusCode};

use crate::actions::applications::AuthenticatedApplication;
use crate::http::problem::problem;

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[must_use]
pub fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;

    while idx < bytes.len() {
        match bytes[idx] {
            b'+' => {
                out.push(b' ');
                idx += 1;
            }
            b'%' if idx + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2])) {
                    out.push((hi << 4) | lo);
                    idx += 3;
                } else {
                    out.push(b'%');
                    idx += 1;
                }
            }
            other => {
                out.push(other);
                idx += 1;
            }
        }
    }

    String::from_utf8_lossy(&out).into_owned()
}

#[must_use]
pub fn parse_query_pairs(query: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(raw) = query else {
        return map;
    };

    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(k);
        if !key.is_empty() {
            map.insert(key, percent_decode(v));
        }
    }

    map
}

pub fn parse_positive_u32(
    raw: Option<&str>,
    default: u32,
    field: &str,
) -> Result<u32, String> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };

    let parsed = val
        .parse::<u32>()
        .map_err(|_| format!("Parameter `{field}` harus berupa bilangan bulat positif."))?;
    if parsed == 0 {
        return Err(format!("Parameter `{field}` minimal bernilai 1."));
    }
    Ok(parsed)
}

#[allow(clippy::result_large_err)]
pub fn require_authenticated_app<'a>(
    request: &'a Request,
    correlation_id: Option<&str>,
) -> Result<&'a AuthenticatedApplication, Response> {
    request
        .extension::<AuthenticatedApplication>()
        .ok_or_else(|| {
            problem(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Unauthorized",
                "Identitas aplikasi tidak tersedia.",
                correlation_id,
            )
        })
}
