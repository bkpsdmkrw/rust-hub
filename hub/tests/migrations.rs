mod common;

use std::collections::BTreeSet;

use laravel::Application;
use laravel::db;
use laravel::testing::InteractsWithDatabase;
use serde_json::Value;

const EXPECTED_TABLES: &[&str] = &[
    "adapters",
    "application_credentials",
    "applications",
    "audit_events",
    "credentials",
    "failed_jobs",
    "field_mappings",
    "hub_admins",
    "integration_endpoints",
    "integration_logs",
    "integrations",
    "jobs",
    "migrations",
    "oauth_authorization_codes",
    "oauth_refresh_tokens",
    "oauth_users",
    "resource_records",
    "sync_job_items",
    "sync_jobs",
    "value_lookups",
    "webhook_deliveries",
    "webhook_subscriptions",
];

#[laravel::test(app = common::app)]
async fn all_expected_tables_exist_and_no_storage_tables(_app: Application) -> laravel::Result<()> {
    let rows = db::query!(
        "SELECT table_name
         FROM information_schema.tables
         WHERE table_schema = 'public'
         ORDER BY table_name"
    )
    .select()
    .await?;

    let actual: BTreeSet<String> = rows
        .iter()
        .map(|row| row.try_get::<String>("table_name"))
        .collect::<laravel::Result<_>>()?;

    for table in EXPECTED_TABLES {
        assert!(
            actual.contains(*table),
            "tabel yang diharapkan tidak ditemukan: {table}"
        );
    }

    let storage_tables: Vec<&String> = actual
        .iter()
        .filter(|name| name.starts_with("storage_"))
        .collect();
    assert!(
        storage_tables.is_empty(),
        "ADR-011 melarang tabel storage_*: {storage_tables:?}"
    );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn adapters_seeder_populates_and_is_idempotent(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    app.assert_database_count("adapters", 4).await;
    for key in ["generic_rest", "sim_asn", "si_asn", "tte"] {
        app.assert_database_has("adapters", serde_json::json!({ "key": key }))
            .await;
    }

    let row = db::query!("SELECT config_schema FROM adapters WHERE key = 'sim_asn'")
        .select_one()
        .await?
        .expect("baris adapter sim_asn harus ada");
    let schema: Value = row.try_get("config_schema")?;
    assert_eq!(schema["properties"]["page_size"]["maximum"], 100);
    assert!(schema["properties"].get("client_secret").is_none());
    assert!(schema["properties"].get("password").is_none());

    // Jalankan ulang seeder langsung untuk membuktikan ON CONFLICT DO UPDATE idempoten.
    hub::seeders::adapters().await?;
    app.assert_database_count("adapters", 4).await;

    Ok(())
}

#[laravel::test(app = common::app)]
async fn hub_admins_check_constraint_enforces_sso_vs_break_glass(_app: Application) -> laravel::Result<()> {
    // Valid SSO admin (tanpa password)
    db::query!(
        "INSERT INTO hub_admins (id, sim_asn_user_id, email, display_name, role, is_break_glass)
         VALUES ('0193a5b0-0000-7000-8000-000000000001'::uuid, 'sim-asn-1', 'admin@karawangkab.go.id', 'Admin SSO', 'hub_admin', false)"
    )
    .insert()
    .await?;

    // Valid break-glass admin (tanpa sim_asn_user_id)
    db::query!(
        "INSERT INTO hub_admins (id, email, display_name, role, password_hash, is_break_glass)
         VALUES ('0193a5b0-0000-7000-8000-000000000002'::uuid, 'breakglass@karawangkab.go.id', 'Break Glass', 'hub_admin', '$argon2id$dummy', true)"
    )
    .insert()
    .await?;

    // Invalid: akun SSO memiliki password_hash -> harus ditolak
    let sso_with_password = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO hub_admins (id, sim_asn_user_id, display_name, role, password_hash, is_break_glass)
             VALUES ('0193a5b0-0000-7000-8000-000000000003'::uuid, 'sim-asn-bad', 'Bad SSO', 'hub_operator', 'hash', false)",
        )
        .insert()
        .await
    })
    .await;
    assert!(sso_with_password.is_err());

    // Invalid: break-glass tanpa password_hash -> harus ditolak
    let break_glass_no_password = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO hub_admins (id, display_name, role, is_break_glass)
             VALUES ('0193a5b0-0000-7000-8000-000000000004'::uuid, 'Bad Break Glass', 'hub_admin', true)",
        )
        .insert()
        .await
    })
    .await;
    assert!(break_glass_no_password.is_err());

    // Invalid: break-glass memiliki sim_asn_user_id -> harus ditolak
    let break_glass_with_sso = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO hub_admins (id, sim_asn_user_id, display_name, role, password_hash, is_break_glass)
             VALUES ('0193a5b0-0000-7000-8000-000000000005'::uuid, 'sim-asn-bad2', 'Bad Break Glass 2', 'hub_admin', 'hash', true)",
        )
        .insert()
        .await
    })
    .await;
    assert!(break_glass_with_sso.is_err());

    Ok(())
}

#[laravel::test(app = common::app)]
async fn oauth_authorization_codes_pkce_constraint(_app: Application) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO applications (id, code, name, owner_unit)
         VALUES ('0193a5b0-0000-7000-8000-000000000010'::uuid, 'corpu', 'Karawang Corpu', 'BKPSDM')"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO oauth_users (id, sim_asn_user_id, display_name)
         VALUES ('0193a5b0-0000-7000-8000-000000000011'::uuid, 'user-1', 'ASN Satu')"
    )
    .insert()
    .await?;

    // Valid: PKCE terisi lengkap
    db::query!(
        "INSERT INTO oauth_authorization_codes
         (id, application_id, user_id, code_hash, redirect_uri, code_challenge, code_challenge_method, expires_at)
         VALUES (
             '0193a5b0-0000-7000-8000-000000000012'::uuid,
             '0193a5b0-0000-7000-8000-000000000010'::uuid,
             '0193a5b0-0000-7000-8000-000000000011'::uuid,
             'hash-ok-pkce',
             'https://corpu.karawangkab.go.id/auth/callback',
             'challenge-123',
             'S256',
             now() + interval '5 minutes'
         )"
    )
    .insert()
    .await?;

    // Valid: keduanya NULL
    db::query!(
        "INSERT INTO oauth_authorization_codes
         (id, application_id, user_id, code_hash, redirect_uri, expires_at)
         VALUES (
             '0193a5b0-0000-7000-8000-000000000013'::uuid,
             '0193a5b0-0000-7000-8000-000000000010'::uuid,
             '0193a5b0-0000-7000-8000-000000000011'::uuid,
             'hash-ok-null',
             'https://corpu.karawangkab.go.id/auth/callback',
             now() + interval '5 minutes'
         )"
    )
    .insert()
    .await?;

    // Invalid: method S256 tanpa code_challenge
    let method_without_challenge = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO oauth_authorization_codes
             (id, application_id, user_id, code_hash, redirect_uri, code_challenge_method, expires_at)
             VALUES (
                 '0193a5b0-0000-7000-8000-000000000014'::uuid,
                 '0193a5b0-0000-7000-8000-000000000010'::uuid,
                 '0193a5b0-0000-7000-8000-000000000011'::uuid,
                 'hash-bad',
                 'https://corpu.karawangkab.go.id/auth/callback',
                 'S256',
                 now() + interval '5 minutes'
             )",
        )
        .insert()
        .await
    })
    .await;
    assert!(method_without_challenge.is_err());

    Ok(())
}

#[laravel::test(app = common::app)]
async fn sync_jobs_partial_unique_idempotency_index(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    db::query!(
        "INSERT INTO integrations (id, adapter_key, code, name, category, auth_type)
         VALUES ('0193a5b0-0000-7000-8000-000000000020'::uuid, 'sim_asn', 'sim-asn', 'SIM-ASN', 'directory', 'oauth2_cc')"
    )
    .insert()
    .await?;

    // Dua baris dengan idempotency_key NULL harus diizinkan.
    for job_id in [
        "0193a5b0-0000-7000-8000-000000000021",
        "0193a5b0-0000-7000-8000-000000000022",
    ] {
        db::query!(
            "INSERT INTO sync_jobs (id, integration_id, endpoint_code, direction)
             VALUES ({job_id}::uuid, '0193a5b0-0000-7000-8000-000000000020'::uuid, 'employees.list', 'inbound')"
        )
        .insert()
        .await?;
    }

    // Baris pertama dengan idempotency_key non-null sukses.
    db::query!(
        "INSERT INTO sync_jobs (id, integration_id, endpoint_code, direction, idempotency_key)
         VALUES ('0193a5b0-0000-7000-8000-000000000023'::uuid, '0193a5b0-0000-7000-8000-000000000020'::uuid, 'employees.list', 'inbound', 'idem-key-1')"
    )
    .insert()
    .await?;

    // Baris kedua dengan idempotency_key yang sama pada integrasi sama harus gagal.
    let duplicate_idem = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO sync_jobs (id, integration_id, endpoint_code, direction, idempotency_key)
             VALUES ('0193a5b0-0000-7000-8000-000000000024'::uuid, '0193a5b0-0000-7000-8000-000000000020'::uuid, 'employees.list', 'inbound', 'idem-key-1')",
        )
        .insert()
        .await
    })
    .await;
    assert!(duplicate_idem.is_err());

    Ok(())
}

#[laravel::test(app = common::app)]
async fn credentials_deferrable_unique_constraint(app: Application) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    db::query!(
        "INSERT INTO integrations (id, adapter_key, code, name, category, auth_type)
         VALUES ('0193a5b0-0000-7000-8000-000000000030'::uuid, 'sim_asn', 'sim-asn-cred', 'SIM-ASN Cred', 'directory', 'oauth2_cc')"
    )
    .insert()
    .await?;

    db::query!(
        "INSERT INTO credentials (id, integration_id, slot, ciphertext, key_version, status)
         VALUES ('0193a5b0-0000-7000-8000-000000000031'::uuid, '0193a5b0-0000-7000-8000-000000000030'::uuid, 'client_secret', '\\x0102'::bytea, 'v1', 'active')"
    )
    .insert()
    .await?;

    // Di dalam satu transaksi, insert 'active' baru sebelum mengubah yang lama ke 'transition' harus berhasil
    // karena constraint bersifat DEFERRABLE INITIALLY DEFERRED.
    db::transaction(async |tx| {
        tx.query(
            "INSERT INTO credentials (id, integration_id, slot, ciphertext, key_version, status)
             VALUES ('0193a5b0-0000-7000-8000-000000000032'::uuid, '0193a5b0-0000-7000-8000-000000000030'::uuid, 'client_secret', '\\x0304'::bytea, 'v2', 'active')",
        )
        .insert()
        .await?;

        tx.query(
            "UPDATE credentials
             SET status = 'transition'
             WHERE id = '0193a5b0-0000-7000-8000-000000000031'::uuid",
        )
        .update()
        .await?;

        tx.query("SET CONSTRAINTS ALL IMMEDIATE").statement().await?;
        Ok(())
    })
    .await?;

    // Jika dua baris tetap 'active' saat constraint diperiksa segera, transaksi harus gagal.
    let duplicate_active = db::transaction(async |tx| {
        tx.query(
            "INSERT INTO credentials (id, integration_id, slot, ciphertext, key_version, status)
             VALUES ('0193a5b0-0000-7000-8000-000000000033'::uuid, '0193a5b0-0000-7000-8000-000000000030'::uuid, 'client_secret', '\\x0506'::bytea, 'v3', 'active')",
        )
        .insert()
        .await?;

        tx.query("SET CONSTRAINTS ALL IMMEDIATE").statement().await
    })
    .await;
    assert!(duplicate_active.is_err());

    Ok(())
}
