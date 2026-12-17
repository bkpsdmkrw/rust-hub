mod common;

use hub::actions::portal_auth::{CreateBreakGlassAdminInput, create_break_glass_admin};
use hub::models::{application, integration, integration_endpoint};
use laravel::Application;
use laravel::db;
use laravel::http::StatusCode;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use uuid::Uuid;

async fn setup_admin_and_login(
    app: &Application,
    email: &str,
    role: &str,
    password: &str,
) -> laravel::Result<laravel::testing::TestResponse> {
    create_break_glass_admin(CreateBreakGlassAdminInput {
        email: email.to_owned(),
        display_name: format!("Admin {role}"),
        role: role.to_owned(),
        password: password.to_owned(),
    })
    .await
    .expect("pembuatan akun break-glass harus berhasil");

    let login_res = app
        .post("/masuk/break-glass")
        .header("Accept", "application/json")
        .json(json!({
            "email": email,
            "password": password,
        }))
        .await;
    login_res.assert_ok();
    Ok(login_res)
}

#[laravel::test(app = common::app)]
async fn unauthenticated_portal_requests_are_blocked_and_dev_docs_are_public(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    // 1. Akses portal tanpa login ditolak -> redirect ke /masuk (atau 401 untuk JSON).
    for path in [
        "/portal",
        "/portal/aplikasi",
        "/portal/integrasi",
        "/portal/sinkronisasi",
        "/portal/webhook",
        "/portal/log",
        "/portal/audit",
    ] {
        let html_res = app.get(path).await;
        assert!(
            matches!(html_res.status().as_u16(), 302 | 303),
            "rute {path} harus redirect ke /masuk saat belum login, bukan {}",
            html_res.status()
        );

        let json_res = app.get(path).header("Accept", "application/json").await;
        json_res.assert_status(StatusCode::UNAUTHORIZED);
    }

    // 2. Developer Portal (/developer dan /dokumen-api) dapat diakses publik.
    for doc_path in ["/developer", "/dokumen-api"] {
        let page = app.get(doc_path).await.assert_ok().assert_inertia();
        page.component("Developer/Index")
            .equals("api_version", "v1")
            .equals("base_path", "/api/v1")
            .has_count("domains", 9)
            .equals("domains.0.key", "app-token")
            .equals("domains.1.key", "oauth-broker")
            .equals("domains.2.key", "integrations")
            .equals("domains.3.key", "sync")
            .equals("domains.4.key", "resources")
            .equals("domains.5.key", "webhooks")
            .equals("domains.6.key", "usage")
            .equals("domains.7.key", "problem-details")
            .equals("domains.8.key", "v1-aliases");
    }

    Ok(())
}

#[laravel::test(app = common::app)]
async fn portal_rbac_enforces_auditor_readonly_and_operator_boundaries(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let auditor_session =
        setup_admin_and_login(&app, "auditor@bkpsdm.karawangkab.go.id", "hub_auditor", "Auditor#2026!")
            .await?;

    // Auditor boleh membaca semua layar portal.
    app.get("/portal")
        .with_cookies_from(&auditor_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/Dashboard");

    app.get("/portal/audit")
        .with_cookies_from(&auditor_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/Audit");

    app.get("/portal/log")
        .with_cookies_from(&auditor_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/Logs");

    // Auditor ditolak 403 saat mencoba operasi tulis.
    app.post("/portal/aplikasi")
        .with_cookies_from(&auditor_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "forbidden-app",
            "name": "Forbidden App",
            "owner_unit": "BKPSDM"
        }))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    app.post("/portal/integrasi")
        .with_cookies_from(&auditor_session)
        .header("Accept", "application/json")
        .json(json!({
            "adapter_key": "generic_rest",
            "code": "forbidden-int",
            "name": "Forbidden Integration",
            "auth_type": "none",
            "config": { "base_url": "https://api.example.com" }
        }))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    // Operator boleh membuat integrasi, namun tidak boleh mendaftarkan aplikasi (khusus hub_admin).
    let operator_session = setup_admin_and_login(
        &app,
        "operator@bkpsdm.karawangkab.go.id",
        "hub_operator",
        "Operator#2026!",
    )
    .await?;

    app.post("/portal/aplikasi")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "op-blocked-app",
            "name": "Blocked",
            "owner_unit": "BKPSDM"
        }))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    app.post("/portal/integrasi")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({
            "adapter_key": "generic_rest",
            "code": "op-rest",
            "name": "Mitra Operator REST",
            "auth_type": "bearer",
            "config": { "base_url": "https://mitra.example.org" }
        }))
        .await
        .assert_status(StatusCode::CREATED);

    Ok(())
}

#[laravel::test(app = common::app)]
async fn portal_admin_crud_applications_integrations_write_only_credentials_if_match_and_audit(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let admin_session =
        setup_admin_and_login(&app, "admin@bkpsdm.karawangkab.go.id", "hub_admin", "SuperAdmin#2026!")
            .await?;

    // 1. Daftarkan aplikasi dengan redirect_uris.
    app.post("/portal/aplikasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "corpu",
            "name": "Karawang Corpu",
            "owner_unit": "BKPSDM Pengembangan",
            "description": "Aplikasi Corporate University",
            "redirect_uris_text": "https://corpu.karawangkab.go.id/auth/callback"
        }))
        .await
        .assert_ok();

    let corpu = application::find_by_code("corpu")
        .await?
        .expect("aplikasi corpu harus tersimpan");
    assert_eq!(
        corpu.redirect_uris,
        vec!["https://corpu.karawangkab.go.id/auth/callback".to_owned()]
    );

    // 2. Terbitkan kredensial aplikasi -> client_secret muncul sekali pada respons/flash, lalu cabut.
    let cred_res = app
        .post(format!("/portal/aplikasi/{}/kredensial", corpu.id))
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "name": "corpu-primary",
            "scopes_text": "employees:read integration:sync sync:read"
        }))
        .await;
    cred_res.assert_status(StatusCode::CREATED);
    let cred_json: Value = cred_res.json();
    let client_secret = cred_json["data"]["client_secret"]
        .as_str()
        .expect("client_secret tampil sekali saat diterbitkan")
        .to_owned();
    assert!(client_secret.starts_with("hub_sec_"));

    // GET /portal/aplikasi tidak pernah membocorkan client_secret atau secret_hash.
    let apps_page = app
        .get("/portal/aplikasi")
        .with_cookies_from(&admin_session)
        .await;
    apps_page
        .assert_ok()
        .assert_dont_see(&client_secret)
        .assert_dont_see("secret_hash")
        .assert_inertia()
        .component("Portal/Applications")
        .has_count("applications", 1);

    // 3. Buat integrasi generik berbasis config_schema.
    app.post("/portal/integrasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "application_id": corpu.id,
            "adapter_key": "generic_rest",
            "code": "mitra-diklat",
            "name": "Portal Diklat Mitra",
            "category": "directory",
            "auth_type": "bearer",
            "timeout_ms": 12000,
            "config": {
                "base_url": "https://api.diklat.example.org",
                "timeout_ms": 12000
            }
        }))
        .await
        .assert_status(StatusCode::CREATED);

    // 4. Simpan kredensial integrasi write-only dan pastikan rahasia tidak pernah tampil di GET detail.
    let integration_secret = "super-secret-bearer-token-value-998877";
    app.post("/portal/integrasi/mitra-diklat/kredensial")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "slot": "bearer_token",
            "value": integration_secret,
            "rotate": false
        }))
        .await
        .assert_ok()
        .assert_dont_see(integration_secret);

    let detail_res = app
        .get("/portal/integrasi/mitra-diklat")
        .with_cookies_from(&admin_session)
        .await;
    detail_res
        .assert_ok()
        .assert_dont_see(integration_secret)
        .assert_dont_see("ciphertext")
        .assert_inertia()
        .component("Portal/IntegrationDetail")
        .equals("integration.code", "mitra-diklat")
        .has_count("credentials", 1)
        .equals("credentials.0.slot", "bearer_token")
        .equals("credentials.0.status", "active");

    // 5. Uji optimistic concurrency If-Match pada edit integrasi.
    let integ = integration::find_by_code("mitra-diklat")
        .await?
        .expect("integrasi mitra-diklat harus ada");

    app.put("/portal/integrasi/mitra-diklat")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .header("If-Match", "2000-01-01T00:00:00Z")
        .json(json!({ "name": "Harus Konflik" }))
        .await
        .assert_status(StatusCode::CONFLICT);

    app.put("/portal/integrasi/mitra-diklat")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .header("If-Match", integ.updated_at.to_string())
        .json(json!({ "name": "Portal Diklat Mitra v2" }))
        .await
        .assert_ok();

    // 6. Tambah endpoint, field_mappings, value_lookup, dan pratinjau 5 baris teredaksi.
    app.post("/portal/integrasi/mitra-diklat/endpoint")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "employees.list",
            "method": "GET",
            "path": "/api/pegawai",
            "direction": "inbound",
            "resource": "employees"
        }))
        .await
        .assert_ok();

    let integ_id = integ.id;
    let ep_row = db::query!(
        "SELECT id FROM integration_endpoints WHERE integration_id = {integ_id} AND code = 'employees.list'"
    )
    .select_one()
    .await?
    .expect("endpoint harus tersimpan");
    let ep_id: Uuid = ep_row.try_get("id")?;

    for (src, tgt, req) in [
        ("id", "external_id", true),
        ("nama", "full_name", true),
        ("nip", "employee_number", false),
    ] {
        app.post("/portal/integrasi/mitra-diklat/mapping")
            .with_cookies_from(&admin_session)
            .header("Accept", "application/json")
            .json(json!({
                "endpoint_id": ep_id,
                "source_path": src,
                "target_path": tgt,
                "is_required": req
            }))
            .await
            .assert_ok();
    }

    let preview_res = app
        .post("/portal/integrasi/mitra-diklat/pratinjau")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "endpoint_code": "employees.list",
            "samples": [
                { "id": "u-1", "nama": "Budi Santoso", "nip": "198001012005011001" }
            ]
        }))
        .await;
    preview_res
        .assert_ok()
        .assert_dont_see("198001012005011001");
    let preview_json: Value = preview_res.json();
    assert_eq!(preview_json["data"]["rows"][0]["ok"], true);
    assert_eq!(preview_json["data"]["rows"][0]["external_id"], "u-1");

    // 7. Pastikan halaman sinkronisasi, webhook, log, dan audit ter-render serta audit_events tercatat.
    app.get("/portal/sinkronisasi")
        .with_cookies_from(&admin_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/SyncHistory");

    app.get("/portal/webhook")
        .with_cookies_from(&admin_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/Webhooks");

    let audit_page = app
        .get("/portal/audit")
        .with_cookies_from(&admin_session)
        .await
        .assert_ok()
        .assert_dont_see(integration_secret)
        .assert_dont_see(&client_secret)
        .assert_inertia();
    audit_page.component("Portal/Audit");

    let audit_count_row = db::query!(
        "SELECT COUNT(*)::bigint AS total FROM audit_events WHERE actor_type = 'hub_admin'"
    )
    .select_one()
    .await?
    .expect("COUNT audit_events");
    let audit_count: i64 = audit_count_row.try_get("total")?;
    assert!(
        audit_count >= 5,
        "harus tercatat audit_events untuk operasi tulis portal, terhitung {audit_count}"
    );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn portal_rbac_blocks_operator_credentials_supports_empty_scopes_delete_and_app_dashboard_filter(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let admin_session =
        setup_admin_and_login(&app, "admin2@bkpsdm.karawangkab.go.id", "hub_admin", "SuperAdmin#2026!")
            .await?;
    let operator_session = setup_admin_and_login(
        &app,
        "op2@bkpsdm.karawangkab.go.id",
        "hub_operator",
        "Operator#2026!",
    )
    .await?;

    // 1. Daftarkan dua aplikasi: corpu dan sipreti
    app.post("/portal/aplikasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "corpu",
            "name": "Karawang Corpu",
            "owner_unit": "BKPSDM"
        }))
        .await
        .assert_ok();

    app.post("/portal/aplikasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "sipreti",
            "name": "SIPRETI",
            "owner_unit": "BKPSDM"
        }))
        .await
        .assert_ok();

    let corpu = application::find_by_code("corpu").await?.unwrap();
    let sipreti = application::find_by_code("sipreti").await?.unwrap();

    // 2. HUB-FR-04: Penerbitan kredensial aplikasi tanpa scope (default kosong) sukses dan scopes == []
    let empty_cred_res = app
        .post(format!("/portal/aplikasi/{}/kredensial", corpu.id))
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "name": "corpu-default-empty",
            "scopes_text": ""
        }))
        .await;
    empty_cred_res.assert_status(StatusCode::CREATED);

    let creds = hub::models::application_credential::list_by_application_id(corpu.id).await?;
    assert_eq!(creds.len(), 1);
    assert!(creds[0].scopes.is_empty(), "default scope harus kosong");
    let cred_id = creds[0].id;

    // 3. Perbarui scope kredensial & status/redirect_uris aplikasi lewat portal (hub_admin)
    app.post(format!("/portal/aplikasi/{}/kredensial/{cred_id}/scope", corpu.id))
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({ "scopes_text": "employees:read webhook:write" }))
        .await
        .assert_ok();

    let updated_cred = hub::models::application_credential::list_by_application_id(corpu.id)
        .await?
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(updated_cred.scopes, vec!["employees:read", "webhook:write"]);
    assert_eq!(updated_cred.token_version, 2);

    app.post(format!("/portal/aplikasi/{}/status", corpu.id))
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "status": "active",
            "redirect_uris_text": "https://corpu.karawangkab.go.id/callback"
        }))
        .await
        .assert_ok();
    assert_eq!(
        application::find_by_id(corpu.id).await?.unwrap().redirect_uris,
        vec!["https://corpu.karawangkab.go.id/callback".to_owned()]
    );

    // 4. Buat integrasi milik corpu & integrasi milik sipreti, lalu uji operator dilarang ubah kredensial (PRD §3)
    app.post("/portal/integrasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "application_id": corpu.id,
            "adapter_key": "generic_rest",
            "code": "corpu-int",
            "name": "Integrasi Corpu",
            "auth_type": "bearer",
            "config": { "base_url": "https://corpu-src.example.org" }
        }))
        .await
        .assert_status(StatusCode::CREATED);

    app.post("/portal/integrasi")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .json(json!({
            "application_id": sipreti.id,
            "adapter_key": "generic_rest",
            "code": "sipreti-int",
            "name": "Integrasi SIPRETI",
            "auth_type": "none",
            "config": { "base_url": "https://sipreti-src.example.org" }
        }))
        .await
        .assert_status(StatusCode::CREATED);

    app.post("/portal/integrasi/corpu-int/kredensial")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({ "slot": "bearer_token", "value": "should-fail-403" }))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    // 5. Filter dasbor portal per aplikasi (HUB-FR-60)
    app.get("/portal?application=corpu")
        .with_cookies_from(&admin_session)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Portal/Dashboard")
        .equals("dashboard.selected_application", "corpu")
        .equals("dashboard.applications.total", 1)
        .equals("dashboard.integrations.total", 1);

    // 6. Tambah lalu hapus endpoint, lookup, dan integrasi lewat rute DELETE portal
    app.post("/portal/integrasi/corpu-int/endpoint")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({
            "code": "emp.list",
            "method": "GET",
            "path": "/api/emp",
            "direction": "inbound",
            "resource": "employees"
        }))
        .await
        .assert_ok();

    app.post("/portal/integrasi/corpu-int/lookup")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({ "name": "jenis", "mapping_json": "{\"PNS\":\"pns\"}" }))
        .await
        .assert_ok();

    let corpu_int = integration::find_by_code("corpu-int").await?.unwrap();
    let ep = integration_endpoint::find_by_code(corpu_int.id, "emp.list").await?.unwrap();

    app.post("/portal/integrasi/corpu-int/mapping")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .json(json!({
            "endpoint_id": ep.id,
            "source_path": "id",
            "target_path": "external_id",
            "is_required": true
        }))
        .await
        .assert_ok();

    let mappings = hub::models::field_mapping::list_by_endpoint(ep.id).await?;
    assert_eq!(mappings.len(), 1);
    let mapping_id = mappings[0].id;

    app.delete(format!("/portal/integrasi/corpu-int/endpoint/emp.list/mapping/{mapping_id}"))
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .await
        .assert_ok();
    assert!(hub::models::field_mapping::list_by_endpoint(ep.id).await?.is_empty());

    app.delete("/portal/integrasi/corpu-int/lookup/jenis")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .await
        .assert_ok();

    app.delete("/portal/integrasi/corpu-int/endpoint/emp.list")
        .with_cookies_from(&operator_session)
        .header("Accept", "application/json")
        .await
        .assert_ok();

    app.delete("/portal/integrasi/corpu-int")
        .with_cookies_from(&admin_session)
        .header("Accept", "application/json")
        .await
        .assert_ok();
    assert!(integration::find_by_code("corpu-int").await?.is_none());

    // 7. Pastikan Developer Portal mendokumentasikan webhook masuk & full_sync_required
    let dev_res = app.get("/developer").await;
    dev_res
        .assert_ok()
        .assert_inertia()
        .component("Developer/Index")
        .equals("domains.5.endpoints.1.path", "/api/v1/webhooks/inbound/{code}")
        .equals("domains.5.endpoints.1.method", "POST");
    let domains = hub::http::handlers::portal::docs::build_api_domains();
    assert!(domains[4].endpoints[0].response_example.contains("full_sync_required"));

    Ok(())
}
