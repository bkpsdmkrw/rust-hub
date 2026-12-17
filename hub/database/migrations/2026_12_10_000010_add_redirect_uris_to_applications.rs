use laravel::db::Transaction;

const SQL: &str = r#"
ALTER TABLE applications
    ADD COLUMN redirect_uris jsonb NOT NULL DEFAULT '[]'::jsonb;
"#;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(SQL).unprepared().await?;
    Ok(())
}
