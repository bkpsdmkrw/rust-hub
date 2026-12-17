//! API konsumen HUB. Prefix `/api` dari framework, diubah menjadi `/api/v1`
//! di `src/lib.rs`; kontrak lengkap ada di `docs/04` Bagian H.

use laravel::http::middleware::LimitBody;
use laravel::http::{Json, StatusCode};
use laravel::routing::Router;
use serde_json::{Value, json};

use crate::http::handlers::api::{apps, integrations, oauth, resources, sync_jobs, webhooks};
use crate::http::middleware::{
    AuditGateway, AuthenticateApplication, AuthenticateIdentity, EnforceLimits, RedactSecrets,
    RequireScope, VerifyOptionalWriteHmac,
};

/// `GET /api/v1/health` — liveness dan readiness database dasar.
///
/// Tidak membocorkan detail error atau string koneksi ke respons publik.
pub async fn health() -> (StatusCode, Json<Value>) {
    let db_ok = matches!(
        laravel::db::query!("SELECT 1").scalar::<i32>().await,
        Ok(Some(1))
    );

    if db_ok {
        (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "service": "bkpsdm-hub",
                "version": env!("CARGO_PKG_VERSION"),
                "checks": {
                    "database": "ok",
                },
            })),
        )
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "degraded",
                "service": "bkpsdm-hub",
                "version": env!("CARGO_PKG_VERSION"),
                "checks": {
                    "database": "error",
                },
            })),
        )
    }
}

pub fn routes(route: &mut Router) {
    route
        .middleware(LimitBody::none())
        .middleware(RedactSecrets)
        .group(|route| {
            route.get("/health", health);

            route
                .middleware(EnforceLimits::new())
                .middleware(AuditGateway)
                .group(|route| {
                    route.post("/apps/token", apps::token);
                    route.post("/oauth/token", oauth::token);
                    route.post("/webhooks/inbound/{code}", webhooks::inbound);
                });

            route
                .middleware(AuthenticateIdentity)
                .middleware(EnforceLimits::new())
                .group(|route| {
                    route.get("/users/me", oauth::users_me);
                });

            route
                .middleware(AuthenticateApplication)
                .middleware(EnforceLimits::new())
                .middleware(AuditGateway)
                .middleware(VerifyOptionalWriteHmac)
                .group(|route| {
                    route.get("/apps/me", apps::me);

                    // Integrasi TTE & alias v1
                    route.post("/integrations/tte/sign", resources::tte_sign);
                    route.post("/tte/sign", resources::alias_tte_sign);

                    // Manajemen integrasi, mapping, lookup, pratinjau, uji koneksi, laporan usage (T09, T10, T16)
                    route
                        .middleware(RequireScope::new("integration:read"))
                        .group(|route| {
                            route.get("/integrations", integrations::index);
                            route.get("/integrations/{code}", integrations::show);
                        });
                    route
                        .middleware(RequireScope::new("integration:write"))
                        .group(|route| {
                            route.post("/integrations", integrations::store);
                            route.put("/integrations/{code}", integrations::update);
                            route.patch("/integrations/{code}", integrations::update);
                            route.delete("/integrations/{code}", integrations::destroy);
                            route.put("/integrations/{code}/endpoints", integrations::put_endpoint);
                            route.put(
                                "/integrations/{code}/endpoints/{endpoint_code}/mappings",
                                integrations::put_mappings,
                            );
                            route.put("/integrations/{code}/lookups", integrations::put_lookup);
                            route.post("/integrations/{code}/preview", integrations::preview);
                        });
                    route
                        .middleware(RequireScope::new("integration:test"))
                        .group(|route| {
                            route.post("/integrations/{code}/test", integrations::test_connection);
                        });
                    route
                        .middleware(RequireScope::new("credential:write"))
                        .group(|route| {
                            route.put(
                                "/integrations/{code}/credentials",
                                integrations::put_credentials,
                            );
                        });
                    route
                        .middleware(RequireScope::new("usage:read"))
                        .group(|route| {
                            route.get("/reports/usage", integrations::usage_report);
                        });

                    // Pemicuan sync & pantauan sync_jobs (T12)
                    route
                        .middleware(RequireScope::new("integration:sync"))
                        .group(|route| {
                            route.post("/integrations/{code}/sync", sync_jobs::trigger);
                        });
                    route
                        .middleware(RequireScope::new("sync:read"))
                        .group(|route| {
                            route.get("/sync-jobs", sync_jobs::index);
                            route.get("/sync-jobs/{id}", sync_jobs::show);
                        });

                    // Webhook keluar (T15)
                    route
                        .middleware(RequireScope::any(&[
                            "webhooks:manage",
                            "webhook:read",
                            "webhook:write",
                        ]))
                        .group(|route| {
                            route.get("/webhooks", webhooks::index);
                            route.get("/webhooks/{id}", webhooks::show);
                            route.get("/webhooks/{id}/deliveries", webhooks::deliveries);
                        });
                    route
                        .middleware(RequireScope::any(&["webhooks:manage", "webhook:write"]))
                        .group(|route| {
                            route.post("/webhooks", webhooks::store);
                            route.put("/webhooks/{id}", webhooks::update);
                            route.patch("/webhooks/{id}", webhooks::update);
                            route.delete("/webhooks/{id}", webhooks::destroy);
                        });

                    // Resource kanonis & alias v1 (T14, T20)
                    route.get("/resources/{resource}", resources::index);
                    route.get("/resources/{resource}/{external_id}", resources::show);
                    route.get("/sim-asn/pegawai/{id}", resources::alias_sim_asn_pegawai);
                    route.get("/si-asn/pegawai/{nip}", resources::alias_si_asn_pegawai);
                });
        });
}
