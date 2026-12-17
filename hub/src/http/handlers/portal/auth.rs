//! Handler autentikasi portal admin HUB: SSO SIM-ASN + Break-Glass (ADR-012, T21).

use laravel::http::{Json, Query, Redirect, Request, Response, StatusCode};
use laravel::inertia::{self, Inertia, Page, ValidationErrors, props};
use serde::Deserialize;
use serde_json::json;

use crate::actions::portal_auth::{
    PortalAuthError, UNREGISTERED_ADMIN_MESSAGE, begin_portal_sso, complete_portal_sso,
    is_sso_ready, login_break_glass, logout_portal_admin,
};
use crate::http::problem::problem;

#[laravel::query]
#[derive(Debug, Default)]
pub struct PortalSsoCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BreakGlassLoginPayload {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
}

/// `GET /masuk` — Halaman login portal admin (SSO SIM-ASN + break-glass).
pub async fn show_login() -> Page {
    let sso_ready = is_sso_ready().await;
    inertia::render(
        "Auth/Login",
        props! {
            sso_provider => "SIM-ASN BKPSDM Kabupaten Karawang",
            sso_flow => "OAuth 2.0 Authorization Code + PKCE (S256)",
            sso_ready => sso_ready,
            sso_url => "/masuk/sso",
            break_glass_url => "/masuk/break-glass",
        },
    )
}

/// `GET /masuk/sso` — Mulai alur OAuth delegation + PKCE S256 ke SIM-ASN.
pub async fn sso_redirect(request: Request) -> Response {
    let Ok(session) = request.session() else {
        return Response::new(
            Redirect::to("/masuk").with("error", "Sesi web tidak tersedia."),
        );
    };

    let callback_url = format!("{}/callback/sim-asn", request.origin());
    match begin_portal_sso(session, &callback_url).await {
        Ok(authorize_url) => Response::new(Redirect::to(authorize_url)),
        Err(PortalAuthError::NotConfigured(_)) => Response::new(Redirect::to("/masuk").with(
            "error",
            "Integrasi SSO SIM-ASN belum aktif. Gunakan akun darurat break-glass bila diperlukan.",
        )),
        Err(_) => Response::new(Redirect::to("/masuk").with(
            "error",
            "Gagal memulai alur masuk SSO SIM-ASN.",
        )),
    }
}

/// `GET /callback/sim-asn` (dan `/masuk/callback` untuk kompatibilitas) — Verifikasi state,
/// tukar code ke SIM-ASN, periksa `hub_admins`.
pub async fn sso_callback(
    Query(query): Query<PortalSsoCallbackQuery>,
    request: Request,
) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let ip = request.ip().to_string();
    let Ok(session) = request.session() else {
        return Response::new(
            Redirect::to("/masuk").with("error", "Sesi web tidak tersedia."),
        );
    };

    match complete_portal_sso(
        session,
        query.code.as_deref(),
        query.state.as_deref(),
        query.error.as_deref(),
        Some(&ip),
        correlation_id.as_deref(),
    )
    .await
    {
        Ok(_) => Response::new(
            Redirect::to("/portal").with("status", "Berhasil masuk ke portal HUB."),
        ),
        Err(PortalAuthError::UnregisteredOrSuspended) => Response::new(
            Redirect::to("/masuk").with("error", UNREGISTERED_ADMIN_MESSAGE),
        ),
        Err(PortalAuthError::InvalidState) => Response::new(
            Redirect::to("/masuk").with("error", "Sesi atau parameter state SSO tidak valid."),
        ),
        Err(PortalAuthError::NotConfigured(_)) => Response::new(
            Redirect::to("/masuk").with("error", "Integrasi SSO SIM-ASN belum aktif."),
        ),
        Err(PortalAuthError::UpstreamError(detail)) => Response::new(
            Redirect::to("/masuk").with(
                "error",
                format!(
                    "Tidak dapat memverifikasi identitas ke SIM-ASN saat ini ({detail})."
                ),
            ),
        ),
        Err(_) => Response::new(
            Redirect::to("/masuk").with("error", "Autentikasi SSO portal gagal."),
        ),
    }
}

fn parse_break_glass_payload(request: &Request) -> Option<BreakGlassLoginPayload> {
    let bytes = request.content()?;
    let content_type = request
        .header("content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();

    if content_type.contains("application/json") {
        serde_json::from_slice::<BreakGlassLoginPayload>(bytes).ok()
    } else if content_type.contains("application/x-www-form-urlencoded") {
        let mut email = String::new();
        let mut password = String::new();
        let text = std::str::from_utf8(bytes).ok()?;
        for pair in text.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let key = percent_decode(k);
                let val = percent_decode(v);
                if key == "email" {
                    email = val;
                } else if key == "password" {
                    password = val;
                }
            }
        }
        Some(BreakGlassLoginPayload { email, password })
    } else {
        serde_json::from_slice::<BreakGlassLoginPayload>(bytes).ok()
    }
}

pub(crate) fn percent_decode(input: &str) -> String {
    let replaced = input.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `POST /masuk/break-glass` — Autentikasi darurat break-glass (tercatat audit berhasil & gagal).
pub async fn break_glass_login(inertia: Option<Inertia>, request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let ip = request.ip().to_string();
    let wants_json = request.wants_json() && request.header("x-inertia").is_none();

    let Ok(session) = request.session() else {
        return Response::new(
            Redirect::to("/masuk").with("error", "Sesi web tidak tersedia."),
        );
    };

    let payload = parse_break_glass_payload(&request).unwrap_or(BreakGlassLoginPayload {
        email: String::new(),
        password: String::new(),
    });

    match login_break_glass(
        session,
        &payload.email,
        &payload.password,
        Some(&ip),
        correlation_id.as_deref(),
    )
    .await
    {
        Ok(admin) => {
            if wants_json {
                Response::new((StatusCode::OK, Json(json!({ "data": admin }))))
            } else {
                Response::new(
                    Redirect::to("/portal")
                        .with("status", "Berhasil masuk menggunakan akun break-glass."),
                )
            }
        }
        Err(_) => {
            let msg = "Email atau kata sandi akun break-glass tidak valid.";
            if wants_json {
                problem(
                    StatusCode::UNAUTHORIZED,
                    "invalid-break-glass-credentials",
                    "Unauthorized",
                    msg,
                    correlation_id.as_deref(),
                )
            } else {
                if let Some(inertia) = inertia {
                    inertia.with_errors(ValidationErrors::new().with("email", msg));
                }
                Response::new(Redirect::to("/masuk").with("error", msg))
            }
        }
    }
}

/// `POST /keluar` — Hapus sesi admin portal dan catat audit.
pub async fn logout(request: Request) -> Response {
    let correlation_id = request.id().map(str::to_owned);
    let ip = request.ip().to_string();
    if let Ok(session) = request.session() {
        let _ = logout_portal_admin(session, Some(&ip), correlation_id.as_deref()).await;
    }

    if request.wants_json() && request.header("x-inertia").is_none() {
        Response::new((
            StatusCode::OK,
            Json(json!({ "data": { "logged_out": true } })),
        ))
    } else {
        Response::new(
            Redirect::to("/masuk").with("status", "Anda telah keluar dari portal HUB."),
        )
    }
}
