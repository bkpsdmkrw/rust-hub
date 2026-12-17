//! Portal web HUB (Inertia + Svelte 5) & rute OAuth broker berbasis session.

use laravel::routing::Router;

use crate::http::handlers::api::oauth;
use crate::http::handlers::portal::{auth, dashboard, docs, landing};
use crate::http::middleware::AuthenticatePortalAdmin;

pub fn routes(route: &mut Router) {
    // Halaman publik & preferensi tema
    route.get("/", landing::index);
    route.post("/cek-status", landing::check_status);
    route.get("/integrasi", landing::integrations);
    route.get("/aplikasi", landing::applications);
    route.post("/theme/{mode}", landing::set_theme);

    // Developer Portal (T17)
    route.get("/developer", docs::index);
    route.get("/dokumen-api", docs::index);

    // Autentikasi Admin Portal: SSO SIM-ASN + Break-Glass (T21)
    route.get("/masuk", auth::show_login);
    route.get("/masuk/sso", auth::sso_redirect);
    // Callback SSO SIM-ASN (path yang terdaftar di OAuth client SIM-ASN).
    route.get("/callback/sim-asn", auth::sso_callback);
    // Kompatibilitas path lama.
    route.get("/masuk/callback", auth::sso_callback);
    route.post("/masuk/break-glass", auth::break_glass_login);
    route.post("/keluar", auth::logout);

    // OAuth Broker pengguna aplikasi berbasis session web (T22, ADR-014)
    route.get("/api/v1/oauth/authorize", oauth::authorize);
    route.get("/api/v1/auth/callback", oauth::callback);

    // Portal Admin & Self-Service (T09, T10, T16, T21)
    route.middleware(AuthenticatePortalAdmin).group(|route| {
        route.get("/portal", dashboard::dashboard);

        route.get("/portal/aplikasi", dashboard::applications_index);
        route.post("/portal/aplikasi", dashboard::applications_store);
        route.post(
            "/portal/aplikasi/{id}/status",
            dashboard::applications_update_status,
        );
        route.post(
            "/portal/aplikasi/{id}/kredensial",
            dashboard::applications_issue_credential,
        );
        route.post(
            "/portal/aplikasi/{id}/kredensial/{cred_id}/scope",
            dashboard::applications_update_credential_scopes,
        );
        route.post(
            "/portal/aplikasi/{id}/kredensial/{cred_id}/cabut",
            dashboard::applications_revoke_credential,
        );

        route.get("/portal/integrasi", dashboard::integrations_index);
        route.post("/portal/integrasi", dashboard::integrations_store);
        route.get("/portal/integrasi/{code}", dashboard::integration_detail);
        route.put("/portal/integrasi/{code}", dashboard::integration_update);
        route.delete("/portal/integrasi/{code}", dashboard::integration_destroy);
        route.post(
            "/portal/integrasi/{code}/kredensial",
            dashboard::integration_store_credential,
        );
        route.post(
            "/portal/integrasi/{code}/uji-koneksi",
            dashboard::integration_test_connection,
        );
        route.post(
            "/portal/integrasi/{code}/endpoint",
            dashboard::integration_upsert_endpoint,
        );
        route.delete(
            "/portal/integrasi/{code}/endpoint/{endpoint_code}",
            dashboard::integration_delete_endpoint,
        );
        route.post(
            "/portal/integrasi/{code}/mapping",
            dashboard::integration_add_mapping,
        );
        route.delete(
            "/portal/integrasi/{code}/endpoint/{endpoint_code}/mapping/{mapping_id}",
            dashboard::integration_delete_mapping,
        );
        route.post(
            "/portal/integrasi/{code}/lookup",
            dashboard::integration_upsert_lookup,
        );
        route.delete(
            "/portal/integrasi/{code}/lookup/{name}",
            dashboard::integration_delete_lookup,
        );
        route.post(
            "/portal/integrasi/{code}/pratinjau",
            dashboard::integration_preview_mapping,
        );
        route.get(
            "/portal/integrasi/{code}/pratinjau",
            dashboard::integration_preview_redirect,
        );

        route.get("/portal/sinkronisasi", dashboard::sync_history);
        route.post("/portal/sinkronisasi/picu", dashboard::sync_trigger);
        route.post("/portal/sinkronisasi/{id}/ulang", dashboard::sync_retry);

        route.get("/portal/webhook", dashboard::webhooks_index);
        route.post("/portal/webhook", dashboard::webhooks_store);
        route.post("/portal/webhook/{id}/toggle", dashboard::webhooks_toggle);
        route.delete("/portal/webhook/{id}", dashboard::webhooks_destroy);

        route.get("/portal/log", dashboard::logs_index);
        route.get("/portal/audit", dashboard::audit_index);
    });

    route.fallback(async || laravel::abort(404));
}
