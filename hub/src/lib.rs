//! BKPSDM HUB — central integration platform.
//!
//! Kerangka ini mengikuti `docs/04-spesifikasi-teknis-hub.md` Bagian C.
//! Modul yang belum diisi sengaja kosong: batas modul ditetapkan lebih dulu,
//! implementasi menyusul per task (T01…T22).

pub mod actions;
pub mod crypto;
pub mod http;
pub mod integrations;
pub mod jobs;
pub mod models;
pub mod routes;
pub mod security;
pub mod seeders;
pub mod sync;

use std::process::ExitCode;

use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;

laravel::db::migrations!(pub fn migrations = "database/migrations");

/// Konfigurasi builder aplikasi HUB agar dipakai bersama oleh binary dan integration test.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_config(|config, env| {
            config.discover(env!("CARGO_CRATE_NAME"), env);
        })
        .with_migrations(migrations())
        .with_seeders(|seeders, _| {
            seeders.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_services(|services| {
            services.instance(integrations::default_registry());
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(laravel::inertia::middleware(
                    http::middleware::HandleInertiaRequests,
                ));
            });
        })
        .with_commands(|commands, _| {
            routes::console::register(commands);
        })
        .with_schedule(|schedule, _| {
            schedule.command("sync:schedule-dispatch").every_minute();
            schedule
                .job(jobs::rotate_credential::RotateCredentialJob)
                .hourly();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .api_prefix("/api/v1")
                .health("/up");
        })
}

/// Bangun dan jalankan aplikasi HUB.
pub fn run() -> ExitCode {
    configure().run()
}
