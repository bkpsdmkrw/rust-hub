//! Middleware Inertia untuk portal web BKPSDM HUB (ADR-007, BKPSDM UI Kit).

use bkpsdm_ui_kit::{BrandConfig, FlashBag, ThemePref, UiKitSharedProps, theme_set_cookie};
use laravel::http::Request;
use laravel::inertia::{self, Props, props};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SystemHealthSummary {
    pub database: &'static str,
    pub version: &'static str,
}

pub struct HandleInertiaRequests;

impl HandleInertiaRequests {
    /// Bangun `UiKitSharedProps` dengan identitas BKPSDM HUB dan flash session.
    pub fn build_ui_kit_props(cookie_header: Option<&str>, flash: FlashBag) -> UiKitSharedProps {
        let brand = BrandConfig {
            name: String::from("BKPSDM HUB"),
            sub: String::from("BKPSDM Kabupaten Karawang"),
            ..BrandConfig::default()
        };

        UiKitSharedProps::from_cookie_header(cookie_header)
            .with_brand(brand)
            .with_flash(flash)
    }
}

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let cookie_header = request.header("cookie");
        let session = request.session().ok();
        let flash = FlashBag::new()
            .with_success_opt(session.as_ref().and_then(|s| s.get::<String>("status")))
            .with_error_opt(session.as_ref().and_then(|s| s.get::<String>("error")))
            .with_warning_opt(session.as_ref().and_then(|s| s.get::<String>("warning")))
            .with_info_opt(session.as_ref().and_then(|s| s.get::<String>("info")));

        let ui_kit = Self::build_ui_kit_props(cookie_header, flash);
        let db_ok = matches!(
            laravel::db::query!("SELECT 1").scalar::<i32>().await,
            Ok(Some(1))
        );

        let system_health = SystemHealthSummary {
            database: if db_ok { "ok" } else { "error" },
            version: env!("CARGO_PKG_VERSION"),
        };

        let portal_admin = if let Some(sess) = session {
            crate::actions::portal_auth::resolve_session_admin(sess).await
        } else {
            None
        };

        Ok(props! {
            ui_kit => ui_kit,
            app_name => laravel::config().app.name.clone(),
            current_path => request.path().to_owned(),
            system_health => system_health,
            portal_admin => portal_admin,
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}

/// Bangun header `Set-Cookie` untuk preferensi tema UI Kit (`light` / `dark` / `system`).
pub fn theme_cookie_header(mode: &str, is_https: bool) -> Option<String> {
    let pref = mode.parse::<ThemePref>().ok()?;
    Some(theme_set_cookie(pref, is_https))
}
