use laravel::db::Transaction;

const SQL: &str = r#"
CREATE TABLE adapters (
    key             text PRIMARY KEY,
    name            text NOT NULL,
    kind            text NOT NULL CHECK (kind IN ('generic','custom')),
    version         text NOT NULL,
    config_schema   jsonb NOT NULL,
    description     text
);

CREATE TABLE integrations (
    id              uuid PRIMARY KEY,
    application_id  uuid REFERENCES applications(id) ON DELETE RESTRICT,
    adapter_key     text NOT NULL REFERENCES adapters(key),
    code            text NOT NULL,
    name            text NOT NULL,
    category        text NOT NULL,
    base_url        text,
    auth_type       text NOT NULL
                    CHECK (auth_type IN ('none','api_key','bearer','basic','oauth2_cc','siasn_oauth2')),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','testing','active','disabled')),
    timeout_ms      int NOT NULL DEFAULT 15000,
    retry_policy    jsonb NOT NULL DEFAULT '{"max":3,"backoff_ms":[1000,5000,30000]}',
    config          jsonb NOT NULL DEFAULT '{}',
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (application_id, code)
);
CREATE INDEX ON integrations (application_id, status);

-- Rahasia. Tidak ada kolom plaintext atau nonce (ADR-010).
CREATE TABLE credentials (
    id              uuid PRIMARY KEY,
    integration_id  uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    slot            text NOT NULL,
    ciphertext      bytea NOT NULL,
    key_version     text NOT NULL,
    status          text NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active','transition','retired','failed')),
    not_before      timestamptz,
    expires_at      timestamptz,
    rotated_at      timestamptz,
    last_used_at    timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (integration_id, slot, status) DEFERRABLE INITIALLY DEFERRED
);
"#;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(SQL).unprepared().await?;
    Ok(())
}
