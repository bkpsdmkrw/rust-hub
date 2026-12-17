mod common;

use std::collections::HashMap;

use hub::actions::credentials::store_credential;
use hub::actions::portal_auth::{
    CreateBreakGlassAdminInput, UNREGISTERED_ADMIN_MESSAGE, create_break_glass_admin,
};
use hub::crypto::CredentialBox;
use hub::http::middleware::{AuthenticatePortalAdmin, RequirePortalRole};
use hub::models::hub_admin;
use hub::models::integration::{self, NewIntegration};
use laravel::Application;
use laravel::db;
use laravel::http::client::{self, Request as ClientRequest};
use laravel::http::{Json, StatusCode};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use uuid::Uuid;

fn portal_rbac_test_app() -> Application {
    hub::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", common::test_database_url())
        .refresh_database()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.middleware(AuthenticatePortalAdmin).group(|route| {
                    route
                        .middleware(RequirePortalRole::any_portal_role())
                        .group(|route| {
                            route.get("/_test/portal/any", || async {
                                (StatusCode::OK, Json(json!({ "ok": "any" })))
                            });
                        });
                    route
                        .middleware(RequirePortalRole::operator_or_admin())
                        .group(|route| {
                            route.get("/_test/portal/operator", || async {
                                (StatusCode::OK, Json(json!({ "ok": "operator" })))
                            });
                        });
                    route
                        .middleware(RequirePortalRole::admin_only())
                        .group(|route| {
                            route.get("/_test/portal/admin", || async {
                                (StatusCode::OK, Json(json!({ "ok": "admin" })))
                            });
                        });
                });
            });
        })
        .create()
}

async fn setup_sim_asn_sso_integration() -> laravel::Result<()> {
    hub::seeders::adapters().await?;

    let sim_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN BKPSDM Karawang".to_owned(),
        category: "identity".to_owned(),
        base_url: Some("https://sim-asn.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({
            "client_id": "hub-portal-sso-client",
            "authorize_path": "/oauth/authorize",
            "token_path": "/oauth/token",
            "userinfo_path": "/api/me",
            "scope": "openid profile email",
            "use_pkce": true
        }),
    })
    .await?;

    let crypto_box = CredentialBox::from_config().expect("APP_KEY tersedia di env test");
    store_credential(
        &crypto_box,
        sim_int.id,
        "client_secret",
        "sim-asn-sso-secret",
        None,
    )
    .await
    .expect("simpan client_secret SIM-ASN");

    Ok(())
}

fn parse_query_map(url: &str) -> HashMap<String, String> {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or_default();
    let query = query.split_once('#').map(|(q, _)| q).unwrap_or(query);
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let replaced = input.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Ok(hi), Ok(lo)) = (
                u8::from_str_radix(&replaced[i + 1..i + 2], 16),
                u8::from_str_radix(&replaced[i + 2..i + 3], 16),
            )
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

#[laravel::test(app = common::app)]
async fn portal_sso_sim_asn_login_succeeds_updates_last_login_and_logs_out(
    app: Application,
) -> laravel::Result<()> {
    setup_sim_asn_sso_integration().await?;

    let admin = hub_admin::insert_sso_admin(
        Uuid::now_v7(),
        "sim-asn-admin-1",
        Some("admin@karawangkab.go.id"),
        "Administrator HUB",
        "hub_admin",
    )
    .await?;
    assert!(admin.last_login_at.is_none());

    // Halaman /masuk menandakan sso_ready = true saat integrasi aktif.
    app.get("/masuk")
        .await
        .assert_ok()
        .assert_inertia()
        .component("Auth/Login")
        .equals("sso_ready", true);

    // 1. Mulai SSO -> 302 ke SIM-ASN /oauth/authorize dengan PKCE S256 & state
    let sso_res = app.get("/masuk/sso").await;
    sso_res.assert_status(302);
    let location = sso_res
        .header("location")
        .expect("Location header wajib ada")
        .to_owned();
    assert!(location.starts_with("https://sim-asn.test/oauth/authorize?"));

    let params = parse_query_map(&location);
    assert_eq!(params.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(
        params.get("client_id").map(String::as_str),
        Some("hub-portal-sso-client")
    );
    assert_eq!(
        params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state = params.get("state").expect("state wajib ada").clone();
    let challenge = params
        .get("code_challenge")
        .expect("code_challenge wajib ada")
        .clone();

    let fake = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", move |req: &ClientRequest| {
            let body = req.data();
            let verifier = body["code_verifier"].as_str().unwrap_or_default();
            let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if body["grant_type"] == "authorization_code"
                && body["client_id"] == "hub-portal-sso-client"
                && body["client_secret"] == "sim-asn-sso-secret"
                && body["code"] == "sim-auth-code-1"
                && computed == challenge
            {
                client::response().json(json!({
                    "token_type": "Bearer",
                    "access_token": "sim-asn-user-token-1",
                    "expires_in": 3600
                }))
            } else {
                client::response().status(401)
            }
        })
        .with("https://sim-asn.test/api/me", |req: &ClientRequest| {
            if req.header("authorization") == Some("Bearer sim-asn-user-token-1") {
                client::response().json(json!({
                    "data": {
                        "id": "sim-asn-admin-1",
                        "email": "admin@karawangkab.go.id",
                        "name": "Administrator HUB"
                    }
                }))
            } else {
                client::response().status(401)
            }
        });

    // 2. Callback SIM-ASN -> masuk portal, update last_login_at, catat audit_events
    let cb_res = app
        .get(format!("/callback/sim-asn?code=sim-auth-code-1&state={state}"))
        .with_cookies_from(&sso_res)
        .await;
    cb_res.assert_redirect_to("/portal");
    drop(fake);

    let refreshed = hub_admin::find_by_id(admin.id).await?.unwrap();
    assert!(refreshed.last_login_at.is_some());

    // Akses route berproteksi portal admin berhasil
    app.get("/portal")
        .with_cookies_from(&cb_res)
        .await
        .assert_ok();

    // Audit tercatat
    app.assert_database_has(
        "audit_events",
        json!({
            "actor_type": "hub_admin",
            "actor_id": admin.id.to_string(),
            "action": "portal_admin.sso_login",
            "target_id": admin.id.to_string(),
        }),
    )
    .await;

    // 3. Logout -> sesi bersih & tercatat audit
    let logout_res = app
        .post("/keluar")
        .with_cookies_from(&cb_res)
        .await;
    logout_res.assert_redirect_to("/masuk");

    app.assert_database_has(
        "audit_events",
        json!({
            "actor_type": "hub_admin",
            "actor_id": admin.id.to_string(),
            "action": "portal_admin.logout",
        }),
    )
    .await;

    // Setelah keluar, route terproteksi menolak / redirect ke /masuk
    app.get("/portal")
        .with_cookies_from(&logout_res)
        .await
        .assert_redirect_to("/masuk");

    Ok(())
}

#[laravel::test(app = portal_rbac_test_app)]
async fn portal_sso_rejects_unregistered_suspended_and_bad_state(
    app: Application,
) -> laravel::Result<()> {
    setup_sim_asn_sso_integration().await?;

    hub_admin::insert_sso_admin(
        Uuid::now_v7(),
        "sim-asn-suspended",
        Some("suspended@karawangkab.go.id"),
        "Admin Nonaktif",
        "hub_operator",
    )
    .await?;
    let suspended = hub_admin::find_by_sim_asn_user_id("sim-asn-suspended")
        .await?
        .unwrap();
    hub_admin::update_status(suspended.id, "suspended").await?;

    // 1. State salah -> ditolak & tidak dapat sesi
    let sso_res = app.get("/masuk/sso").await;
    sso_res.assert_status(302);
    let bad_state_cb = app
        .get("/masuk/callback?code=any&state=wrong-state-xyz")
        .with_cookies_from(&sso_res)
        .await;
    bad_state_cb.assert_redirect_to("/masuk");
    app.get("/_test/portal/any")
        .with_cookies_from(&bad_state_cb)
        .await
        .assert_redirect_to("/masuk");

    // 2. Pengguna SIM-ASN tidak terdaftar di hub_admins -> "Akun belum terdaftar di HUB"
    let sso_res2 = app.get("/masuk/sso").await;
    let state2 = parse_query_map(sso_res2.header("location").unwrap())
        .remove("state")
        .unwrap();

    let fake = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "tok-unregistered",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/me", |req: &ClientRequest| {
            if req.header("authorization") == Some("Bearer tok-unregistered") {
                client::response().json(json!({
                    "data": {
                        "id": "sim-asn-stranger-999",
                        "email": "stranger@karawangkab.go.id",
                        "name": "Rahasia Orang Luar"
                    }
                }))
            } else {
                client::response().json(json!({
                    "data": {
                        "id": "sim-asn-suspended",
                        "email": "suspended@karawangkab.go.id",
                        "name": "Admin Nonaktif"
                    }
                }))
            }
        });

    let unreg_cb = app
        .get(format!("/masuk/callback?code=c1&state={state2}"))
        .with_cookies_from(&sso_res2)
        .await;
    unreg_cb.assert_redirect_to("/masuk");

    let login_after = app
        .get("/masuk")
        .with_cookies_from(&unreg_cb)
        .await;
    login_after
        .assert_ok()
        .assert_dont_see("sim-asn-stranger-999")
        .assert_dont_see("Rahasia Orang Luar");
    login_after
        .assert_inertia()
        .equals("ui_kit.flash.error", UNREGISTERED_ADMIN_MESSAGE);

    app.get("/_test/portal/any")
        .with_cookies_from(&unreg_cb)
        .await
        .assert_redirect_to("/masuk");

    // 3. Pengguna berstatus suspended juga ditolak dengan pesan yang sama
    let sso_res3 = app.get("/masuk/sso").await;
    let state3 = parse_query_map(sso_res3.header("location").unwrap())
        .remove("state")
        .unwrap();
    drop(fake);
    let _fake_suspended = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "tok-suspended",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/me", |_req: &ClientRequest| {
            client::response().json(json!({
                "data": {
                    "id": "sim-asn-suspended",
                    "email": "suspended@karawangkab.go.id",
                    "name": "Admin Nonaktif"
                }
            }))
        });

    let susp_cb = app
        .get(format!("/masuk/callback?code=c2&state={state3}"))
        .with_cookies_from(&sso_res3)
        .await;
    susp_cb.assert_redirect_to("/masuk");
    app.get("/masuk")
        .with_cookies_from(&susp_cb)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("ui_kit.flash.error", UNREGISTERED_ADMIN_MESSAGE);

    Ok(())
}

#[laravel::test(app = portal_rbac_test_app)]
async fn break_glass_login_audits_success_and_failure_and_enforces_rbac(
    app: Application,
) -> laravel::Result<()> {
    let bg_admin = create_break_glass_admin(CreateBreakGlassAdminInput {
        email: "darurat@bkpsdm.karawangkab.go.id".to_owned(),
        display_name: "Akun Darurat Break-Glass".to_owned(),
        role: "hub_auditor".to_owned(),
        password: "SandiDaruratPanjang!2026".to_owned(),
    })
    .await
    .expect("pembuatan akun break-glass harus berhasil");

    assert!(bg_admin.is_break_glass);
    assert!(bg_admin.sim_asn_user_id.is_none());
    assert!(
        bg_admin
            .password_hash
            .as_deref()
            .is_some_and(|h| h.starts_with("$2"))
    );

    // Pastikan serialisasi JSON tidak pernah membocorkan password_hash
    let serialized: Value = serde_json::to_value(&bg_admin)?;
    assert!(serialized.get("password_hash").is_none());

    // 1. Login gagal (sandi salah) -> wajib tercatat di audit_events, password tidak bocor
    let bad_login = app
        .post("/masuk/break-glass")
        .form(json!({
            "email": "darurat@bkpsdm.karawangkab.go.id",
            "password": "SandiSalahRahasia999",
        }))
        .await;
    bad_login.assert_redirect_to("/masuk");

    // 1b. Permintaan JSON dengan sandi salah -> 401 Problem Details & tetap diaudit
    app.post("/masuk/break-glass")
        .json(json!({
            "email": "darurat@bkpsdm.karawangkab.go.id",
            "password": "SandiSalahRahasia999",
        }))
        .await
        .assert_status(401);

    let fail_audit = db::query!(
        "SELECT action, changes::text AS changes_text
         FROM audit_events
         WHERE action = 'portal_admin.break_glass_login_failed'
         ORDER BY id DESC
         LIMIT 1"
    )
    .select_one()
    .await?
    .expect("percobaan break-glass gagal wajib diaudit");
    let changes_text: String = fail_audit.try_get("changes_text")?;
    assert!(!changes_text.contains("SandiSalahRahasia999"));

    // 2. Login berhasil (form/Inertia) -> redirect ke /portal + audit_events tercatat
    let ok_login = app
        .post("/masuk/break-glass")
        .form(json!({
            "email": "darurat@bkpsdm.karawangkab.go.id",
            "password": "SandiDaruratPanjang!2026",
        }))
        .await;
    ok_login.assert_redirect_to("/portal");

    app.assert_database_has(
        "audit_events",
        json!({
            "actor_type": "hub_admin",
            "actor_id": bg_admin.id.to_string(),
            "action": "portal_admin.break_glass_login",
            "target_id": bg_admin.id.to_string(),
        }),
    )
    .await;

    // 3. RBAC: role hub_auditor hanya boleh akses any_portal_role, ditolak 403 pada operator & admin
    app.get("/_test/portal/any")
        .with_cookies_from(&ok_login)
        .await
        .assert_ok();
    app.get("/_test/portal/operator")
        .with_cookies_from(&ok_login)
        .await
        .assert_status(403)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/portal-role-denied",
        );
    app.get("/_test/portal/admin")
        .with_cookies_from(&ok_login)
        .await
        .assert_status(403);

    // Naikkan role menjadi hub_operator -> boleh operator, masih 403 di admin_only
    hub_admin::update_role(bg_admin.id, "hub_operator").await?;
    app.get("/_test/portal/operator")
        .with_cookies_from(&ok_login)
        .await
        .assert_ok();
    app.get("/_test/portal/admin")
        .with_cookies_from(&ok_login)
        .await
        .assert_status(403);

    Ok(())
}
