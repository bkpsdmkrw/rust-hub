//! Database seeders untuk BKPSDM HUB.

use serde_json::{Value, json};

struct AdapterSeed {
    key: &'static str,
    name: &'static str,
    kind: &'static str,
    version: &'static str,
    config_schema: fn() -> Value,
    description: &'static str,
}

fn generic_rest_schema() -> Value {
    json!({
        "type": "object",
        "required": ["base_url"],
        "properties": {
            "base_url": { "type": "string", "format": "uri", "title": "Base URL" },
            "api_key_in": { "type": "string", "enum": ["header", "query"], "default": "header" },
            "api_key_name": { "type": "string", "default": "X-API-Key" },
            "token_url": { "type": "string", "format": "uri" },
            "scope": { "type": "string", "default": "" },
            "timeout_ms": { "type": "integer", "default": 15000, "minimum": 1000 }
        }
    })
}

fn sim_asn_schema() -> Value {
    json!({
        "type": "object",
        "required": ["base_url", "token_path", "scope"],
        "properties": {
            "base_url": { "type": "string", "format": "uri", "title": "Base URL" },
            "token_path": { "type": "string", "default": "/oauth/token" },
            "scope": { "type": "string", "default": "*" },
            "timeout_ms": { "type": "integer", "default": 15000, "minimum": 1000 },
            "page_size": { "type": "integer", "default": 100, "maximum": 100 },
            "detail_enrichment": { "type": "boolean", "default": false },
            "client_id": { "type": "string", "title": "OAuth Client ID (SSO)" },
            "oauth_authorize_path": { "type": "string", "default": "/oauth/authorize", "title": "Authorize Path" },
            "oauth_token_path": { "type": "string", "default": "/oauth/token", "title": "Token Path (SSO)" },
            "oauth_userinfo_path": { "type": "string", "default": "/api/me", "title": "Userinfo Path" },
            "oauth_callback_url": { "type": "string", "format": "uri", "title": "Callback URL SSO", "description": "Kosongkan untuk memakai {origin}/callback/sim-asn." },
            "oauth_scope": { "type": "string", "default": "openid profile email", "title": "OAuth Scope (SSO)" },
            "oauth_use_pkce": { "type": "boolean", "default": false, "title": "Gunakan PKCE (S256)", "description": "Aktifkan hanya bila server OAuth menyimpan code_challenge dari halaman authorize." }
        }
    })
}

fn si_asn_schema() -> Value {
    json!({
        "type": "object",
        "required": ["base_url"],
        "properties": {
            "base_url": { "type": "string", "format": "uri", "title": "Base URL" },
            "token_path": { "type": "string", "default": "/oauth/token", "title": "Token Path" },
            "token_url": { "type": "string", "format": "uri", "title": "Token URL", "description": "URL absolut token, contoh https://apimws.bkn.go.id/oauth2/token." },
            "username": { "type": "string", "title": "Username BKN", "description": "Username BKN untuk Basic Auth. Password BKN disimpan sebagai kredensial write-only." },
            "timeout_ms": { "type": "integer", "default": 15000, "minimum": 1000 }
        }
    })
}

fn tte_schema() -> Value {
    json!({
        "type": "object",
        "required": ["base_url"],
        "properties": {
            "base_url": { "type": "string", "format": "uri", "title": "Base URL" },
            "timeout_ms": { "type": "integer", "default": 15000, "minimum": 1000 }
        }
    })
}

const ADAPTER_SEEDS: &[AdapterSeed] = &[
    AdapterSeed {
        key: "generic_rest",
        name: "Generic REST Adapter",
        kind: "generic",
        version: "1.0",
        config_schema: generic_rest_schema,
        description: "Adapter REST generik berbasis konfigurasi endpoint, autentikasi, dan paginasi.",
    },
    AdapterSeed {
        key: "sim_asn",
        name: "SIM-ASN BKPSDM Karawang",
        kind: "custom",
        version: "1.0",
        config_schema: sim_asn_schema,
        description: "Adapter resmi SIM-ASN (OAuth2 client_credentials, paginasi maksimum 100).",
    },
    AdapterSeed {
        key: "si_asn",
        name: "SI-ASN BKN",
        kind: "custom",
        version: "1.0",
        config_schema: si_asn_schema,
        description: "Adapter integrasi SI-ASN BKN.",
    },
    AdapterSeed {
        key: "tte",
        name: "Tanda Tangan Elektronik (TTE)",
        kind: "custom",
        version: "1.0",
        config_schema: tte_schema,
        description: "Adapter layanan tanda tangan elektronik.",
    },
];

/// Seeder tabel `adapters` secara idempoten (tanpa kolom atau skema rahasia).
#[laravel::db::seeder]
pub async fn adapters() -> laravel::Result<()> {
    for seed in ADAPTER_SEEDS {
        let key = seed.key;
        let name = seed.name;
        let kind = seed.kind;
        let version = seed.version;
        let schema = laravel::db::Json((seed.config_schema)());
        let description = seed.description;

        laravel::db::query!(
            "INSERT INTO adapters (key, name, kind, version, config_schema, description)
             VALUES ({key}, {name}, {kind}, {version}, {schema}, {description})
             ON CONFLICT (key) DO UPDATE SET
                 name = EXCLUDED.name,
                 kind = EXCLUDED.kind,
                 version = EXCLUDED.version,
                 config_schema = EXCLUDED.config_schema,
                 description = EXCLUDED.description"
        )
        .insert()
        .await?;
    }

    Ok(())
}

/// Seeder bawaan aplikasi HUB.
#[laravel::db::seeder(default)]
pub async fn database() -> laravel::Result<()> {
    adapters().await?;
    Ok(())
}
