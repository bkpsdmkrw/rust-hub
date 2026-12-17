//! Handler API resource kanonis (`/api/v1/resources/*`) dan alias kompatibilitas v1 (Bagian G.9–G.10, H.2).

use laravel::container::Inject;
use laravel::http::client::Client;
use laravel::http::{Json, Request, Response, StatusCode};
use laravel::routing::Params;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::actions::resources::{
    ResourceActionError, TteSignError, execute_tte_sign, get_canonical_resource,
    get_si_asn_employee_by_nip, list_canonical_resources,
};
use crate::crypto::CredentialBox;
use crate::integrations::AdapterError;
use crate::integrations::registry::AdapterRegistry;
use crate::models::resource_record::ResourceListQuery;
use crate::http::handlers::api::{
    parse_positive_u32, parse_query_pairs, require_authenticated_app,
};
use crate::http::problem::problem;

fn is_valid_resource_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn with_deprecation_headers(response: Response, successor_path: &str) -> Response {
    crate::actions::cutover::apply_v1_deprecation_headers(response, successor_path)
}

/// `GET /api/v1/resources/{resource}` — daftar data kanonis terpaginasi + `meta.stale` + filter `employee_type`.
pub async fn index(Params(resource): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let resource = resource.trim().to_owned();
    if !is_valid_resource_name(&resource) {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-resource",
            "Bad Request",
            "Nama resource tidak valid.",
            correlation_id.as_deref(),
        );
    }

    let required_scope = format!("{resource}:read");
    if !auth.has_scope(&required_scope) {
        return problem(
            StatusCode::FORBIDDEN,
            "scope-denied",
            "Forbidden",
            format!("Token tidak memiliki scope {required_scope}."),
            correlation_id.as_deref(),
        );
    }

    let params = parse_query_pairs(request.uri().query());
    let page = match parse_positive_u32(params.get("page").map(String::as_str), 1, "page") {
        Ok(p) => p,
        Err(msg) => {
            return problem(
                StatusCode::BAD_REQUEST,
                "invalid-query",
                "Bad Request",
                msg,
                correlation_id.as_deref(),
            );
        }
    };
    let per_page =
        match parse_positive_u32(params.get("per_page").map(String::as_str), 100, "per_page") {
            Ok(p) => p.clamp(1, 100),
            Err(msg) => {
                return problem(
                    StatusCode::BAD_REQUEST,
                    "invalid-query",
                    "Bad Request",
                    msg,
                    correlation_id.as_deref(),
                );
            }
        };

    let updated_since = match params
        .get("updated_since")
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match raw.parse::<Timestamp>() {
            Ok(ts) => Some(ts),
            Err(_) => {
                return problem(
                    StatusCode::BAD_REQUEST,
                    "invalid-query",
                    "Bad Request",
                    "Parameter `updated_since` harus berformat timestamp ISO-8601/RFC 3339.",
                    correlation_id.as_deref(),
                );
            }
        },
        None => None,
    };

    let employee_types = params
        .get("employee_type")
        .map(|raw| {
            raw.split(',')
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty());

    let integration_code = params
        .get("integration")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    match list_canonical_resources(ResourceListQuery {
        application_id: auth.application_id,
        resource,
        integration_code,
        employee_types,
        updated_since,
        page,
        per_page,
    })
    .await
    {
        Ok(body) => Response::new((StatusCode::OK, Json(body))),
        Err(ResourceActionError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi atau resource tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat daftar resource kanonis.",
            correlation_id.as_deref(),
        ),
    }
}

/// `GET /api/v1/resources/{resource}/{external_id}` — satu record kanonis terisolasi aplikasi.
pub async fn show(
    Params((resource, external_id)): Params<(String, String)>,
    request: Request,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    let resource = resource.trim();
    if !is_valid_resource_name(resource) {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-resource",
            "Bad Request",
            "Nama resource tidak valid.",
            correlation_id.as_deref(),
        );
    }

    let required_scope = format!("{resource}:read");
    if !auth.has_scope(&required_scope) {
        return problem(
            StatusCode::FORBIDDEN,
            "scope-denied",
            "Forbidden",
            format!("Token tidak memiliki scope {required_scope}."),
            correlation_id.as_deref(),
        );
    }

    let params = parse_query_pairs(request.uri().query());
    let integration_code = params
        .get("integration")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    match get_canonical_resource(
        auth.application_id,
        resource,
        external_id.trim(),
        integration_code.as_deref(),
    )
    .await
    {
        Ok(Some(body)) => Response::new((StatusCode::OK, Json(body))),
        Ok(None) | Err(ResourceActionError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Resource yang diminta tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat record resource.",
            correlation_id.as_deref(),
        ),
    }
}

/// Alias v1 `GET /api/v1/sim-asn/pegawai/{id}` → data kanonis `employees` dari integrasi `sim-asn`.
pub async fn alias_sim_asn_pegawai(Params(id): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    if !auth.has_scope("employees:read") && !auth.has_scope("sim-asn:read") {
        return problem(
            StatusCode::FORBIDDEN,
            "scope-denied",
            "Forbidden",
            "Token tidak memiliki scope employees:read.",
            correlation_id.as_deref(),
        );
    }

    let clean_id = id.trim();
    let successor = format!("/api/v1/resources/employees/{clean_id}");

    match get_canonical_resource(auth.application_id, "employees", clean_id, Some("sim-asn"))
        .await
    {
        Ok(Some(body)) => {
            with_deprecation_headers(Response::new((StatusCode::OK, Json(body))), &successor)
        }
        Ok(None) | Err(ResourceActionError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Data pegawai SIM-ASN tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat data pegawai SIM-ASN.",
            correlation_id.as_deref(),
        ),
    }
}

/// Alias v1 `GET /api/v1/si-asn/pegawai/{nip}` → integrasi `si-asn`/`si_asn` + resource `employees`.
pub async fn alias_si_asn_pegawai(Params(nip): Params<String>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    if !auth.has_scope("employees:read") && !auth.has_scope("si-asn:read") {
        return problem(
            StatusCode::FORBIDDEN,
            "scope-denied",
            "Forbidden",
            "Token tidak memiliki scope employees:read.",
            correlation_id.as_deref(),
        );
    }

    match get_si_asn_employee_by_nip(auth.application_id, nip.trim()).await {
        Ok(Some(body)) => with_deprecation_headers(
            Response::new((StatusCode::OK, Json(body))),
            "/api/v1/resources/employees",
        ),
        Ok(None) | Err(ResourceActionError::NotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Data pegawai SI-ASN tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(_) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memuat data pegawai SI-ASN.",
            correlation_id.as_deref(),
        ),
    }
}

/// `POST /api/v1/integrations/tte/sign` — jalur kanonis penandatanganan elektronik TTE.
pub async fn tte_sign(registry: Inject<AdapterRegistry>, request: Request) -> Response {
    handle_tte_sign(registry, request, false).await
}

/// Alias v1 `POST /api/v1/tte/sign` — memanggil adapter yang sama dengan header `Deprecation`.
pub async fn alias_tte_sign(registry: Inject<AdapterRegistry>, request: Request) -> Response {
    handle_tte_sign(registry, request, true).await
}

async fn handle_tte_sign(
    registry: Inject<AdapterRegistry>,
    request: Request,
    is_deprecated_alias: bool,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let auth = match require_authenticated_app(&request, correlation_id.as_deref()) {
        Ok(auth) => auth,
        Err(resp) => return resp,
    };

    if !auth.has_scope("tte:sign") && !auth.has_scope("integration:sync") {
        return problem(
            StatusCode::FORBIDDEN,
            "scope-denied",
            "Forbidden",
            "Token tidak memiliki scope tte:sign.",
            correlation_id.as_deref(),
        );
    }

    let body = request.content().map_or(&[][..], |bytes| bytes.as_ref());
    let Ok(payload @ Value::Object(_)) = serde_json::from_slice::<Value>(body) else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid-request",
            "Bad Request",
            "Payload JSON harus berupa objek dokumen yang akan ditandatangani.",
            correlation_id.as_deref(),
        );
    };

    let Ok(crypto_box) = CredentialBox::from_config() else {
        return problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Konfigurasi kunci enkripsi tidak valid.",
            correlation_id.as_deref(),
        );
    };

    match execute_tte_sign(
        auth.application_id,
        payload,
        &registry,
        &crypto_box,
        Client::new(),
    )
    .await
    {
        Ok(res_body) => {
            let ok = Response::new((StatusCode::OK, Json(res_body)));
            if is_deprecated_alias {
                with_deprecation_headers(ok, "/api/v1/integrations/tte/sign")
            } else {
                ok
            }
        }
        Err(TteSignError::NotFound | TteSignError::EndpointNotFound) => problem(
            StatusCode::NOT_FOUND,
            "not-found",
            "Not Found",
            "Integrasi TTE atau endpoint penandatanganan tidak ditemukan.",
            correlation_id.as_deref(),
        ),
        Err(TteSignError::Adapter(AdapterError::AuthFailed(_))) => problem(
            StatusCode::BAD_GATEWAY,
            "upstream-auth-failed",
            "Bad Gateway",
            "Autentikasi ke layanan TTE eksternal gagal.",
            correlation_id.as_deref(),
        ),
        Err(TteSignError::Adapter(AdapterError::Http {
            status: Some(400..=499),
            message,
            ..
        })) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "upstream-rejected",
            "Unprocessable Entity",
            message,
            correlation_id.as_deref(),
        ),
        Err(TteSignError::Adapter(_)) => problem(
            StatusCode::BAD_GATEWAY,
            "bad-gateway",
            "Bad Gateway",
            "Layanan TTE eksternal mengembalikan kegagalan.",
            correlation_id.as_deref(),
        ),
        Err(
            TteSignError::Credentials(_)
            | TteSignError::AdapterUnavailable(_)
            | TteSignError::Internal(_),
        ) => problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal-error",
            "Internal Server Error",
            "Gagal memproses permintaan penandatanganan TTE.",
            correlation_id.as_deref(),
        ),
    }
}
