//! Model tabel `resource_records` (cache transit resource kanonis).

use std::collections::HashSet;

use laravel::db::{self, Json, Row, Transaction};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResourceRecord {
    pub id: Uuid,
    pub integration_id: Uuid,
    pub resource: String,
    pub external_id: String,
    pub payload: Value,
    pub checksum: String,
    pub source_updated_at: Option<Timestamp>,
    pub synced_at: Timestamp,
    pub expires_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchUpsertCounts {
    pub created: u64,
    pub updated: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone)]
pub struct ResourceListQuery {
    pub application_id: Uuid,
    pub resource: String,
    pub integration_code: Option<String>,
    pub employee_types: Option<Vec<String>>,
    pub updated_since: Option<Timestamp>,
    pub page: u32,
    pub per_page: u32,
}

#[derive(Debug, Clone)]
pub struct ResourcePage {
    pub records: Vec<ResourceRecord>,
    pub total: u64,
    pub page: u32,
    pub per_page: u32,
    pub last_page: u32,
    pub full_sync_required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    Created,
    Updated,
    Skipped,
}

#[derive(Debug, Clone)]
pub struct UpsertResourceInput {
    pub integration_id: Uuid,
    pub resource: String,
    pub external_id: String,
    pub payload: Value,
    pub checksum: String,
    pub source_updated_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
}

fn from_row(row: &Row) -> laravel::Result<ResourceRecord> {
    Ok(ResourceRecord {
        id: row.try_get("id")?,
        integration_id: row.try_get("integration_id")?,
        resource: row.try_get("resource")?,
        external_id: row.try_get("external_id")?,
        payload: row.try_get("payload")?,
        checksum: row.try_get("checksum")?,
        source_updated_at: row.try_get("source_updated_at")?,
        synced_at: row.try_get("synced_at")?,
        expires_at: row.try_get("expires_at")?,
    })
}

pub async fn find_by_external_id(
    integration_id: Uuid,
    resource: &str,
    external_id: &str,
) -> laravel::Result<Option<ResourceRecord>> {
    let row = db::query!(
        "SELECT id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at
         FROM resource_records
         WHERE integration_id = {integration_id}
           AND resource = {resource}
           AND external_id = {external_id}"
    )
    .select_one()
    .await?;

    row.as_ref().map(from_row).transpose()
}

/// Upsert idempoten berbasis `(integration_id, resource, external_id)` dan `checksum`.
pub async fn upsert_if_changed(
    input: &UpsertResourceInput,
) -> laravel::Result<(ResourceRecord, UpsertOutcome)> {
    let integration_id = input.integration_id;
    let resource = &input.resource;
    let external_id = &input.external_id;
    let payload = &input.payload;
    let checksum = &input.checksum;
    let source_updated_at = input.source_updated_at;
    let expires_at = input.expires_at;

    if let Some(existing) = find_by_external_id(integration_id, resource, external_id).await? {
        if existing.checksum == *checksum {
            let existing_id = existing.id;
            let row = db::query!(
                "UPDATE resource_records
                 SET synced_at = now(),
                     expires_at = COALESCE({expires_at}, expires_at)
                 WHERE id = {existing_id}
                 RETURNING id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at"
            )
            .update_returning()
            .await?
            .expect("UPDATE ... RETURNING resource_records harus mengembalikan satu baris");

            return Ok((from_row(&row)?, UpsertOutcome::Skipped));
        }

        let existing_id = existing.id;
        let row = db::query!(
            "UPDATE resource_records
             SET payload = {payload},
                 checksum = {checksum},
                 source_updated_at = {source_updated_at},
                 synced_at = now(),
                 expires_at = COALESCE({expires_at}, expires_at)
             WHERE id = {existing_id}
             RETURNING id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at"
        )
        .update_returning()
        .await?
        .expect("UPDATE ... RETURNING resource_records harus mengembalikan satu baris");

        return Ok((from_row(&row)?, UpsertOutcome::Updated));
    }

    let id = Uuid::now_v7();
    let row = db::query!(
        "INSERT INTO resource_records
         (id, integration_id, resource, external_id, payload, checksum, source_updated_at, expires_at)
         VALUES ({id}, {integration_id}, {resource}, {external_id}, {payload}, {checksum}, {source_updated_at}, {expires_at})
         RETURNING id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at"
    )
    .insert_returning()
    .await?
    .expect("INSERT ... RETURNING resource_records harus mengembalikan satu baris");

    Ok((from_row(&row)?, UpsertOutcome::Created))
}

/// Upsert satu halaman record secara batch dalam transaksi dengan hitungan `created`/`updated`/`skipped`.
pub async fn upsert_batch_tx(
    tx: &mut Transaction<'_>,
    integration_id: Uuid,
    resource: &str,
    inputs: &[UpsertResourceInput],
) -> laravel::Result<BatchUpsertCounts> {
    if inputs.is_empty() {
        return Ok(BatchUpsertCounts::default());
    }

    // Pisahkan jika terdapat `external_id` duplikat dalam batch yang sama agar
    // PostgreSQL `ON CONFLICT DO UPDATE` tidak pernah menyentuh baris yang sama dua kali.
    let mut chunks: Vec<Vec<&UpsertResourceInput>> = Vec::new();
    let mut current: Vec<&UpsertResourceInput> = Vec::with_capacity(inputs.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(inputs.len());

    for item in inputs {
        if !seen.insert(item.external_id.as_str()) {
            chunks.push(std::mem::take(&mut current));
            seen.clear();
            seen.insert(item.external_id.as_str());
        }
        current.push(item);
    }
    if !current.is_empty() {
        chunks.push(current);
    }

    let mut total = BatchUpsertCounts::default();

    for chunk in chunks {
        let mut serialized = Vec::with_capacity(chunk.len());
        for item in chunk {
            serialized.push(json!({
                "id": Uuid::now_v7(),
                "external_id": item.external_id,
                "payload": item.payload,
                "checksum": item.checksum,
                "source_updated_at": item.source_updated_at.map(|ts| ts.to_string()),
                "expires_at": item.expires_at.map(|ts| ts.to_string()),
            }));
        }
        let items_json = Value::Array(serialized);

        let row = db::query!(
            tx,
            "WITH incoming AS (
                SELECT
                    (x->>'id')::uuid AS id,
                    x->>'external_id' AS external_id,
                    x->'payload' AS payload,
                    x->>'checksum' AS checksum,
                    NULLIF(x->>'source_updated_at', '')::timestamptz AS source_updated_at,
                    NULLIF(x->>'expires_at', '')::timestamptz AS expires_at
                FROM jsonb_array_elements(CAST({items_json} AS jsonb)) AS x
            ),
            existing AS (
                SELECT r.id, r.external_id, r.checksum
                FROM resource_records r
                JOIN incoming i
                  ON r.integration_id = {integration_id}
                 AND r.resource = {resource}
                 AND r.external_id = i.external_id
            ),
            upserted AS (
                INSERT INTO resource_records
                    (id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at)
                SELECT
                    i.id,
                    {integration_id},
                    {resource},
                    i.external_id,
                    i.payload,
                    i.checksum,
                    i.source_updated_at,
                    now(),
                    i.expires_at
                FROM incoming i
                ON CONFLICT (integration_id, resource, external_id) DO UPDATE
                SET
                    payload = CASE
                        WHEN resource_records.checksum = EXCLUDED.checksum THEN resource_records.payload
                        ELSE EXCLUDED.payload
                    END,
                    checksum = CASE
                        WHEN resource_records.checksum = EXCLUDED.checksum THEN resource_records.checksum
                        ELSE EXCLUDED.checksum
                    END,
                    source_updated_at = CASE
                        WHEN resource_records.checksum = EXCLUDED.checksum THEN resource_records.source_updated_at
                        ELSE EXCLUDED.source_updated_at
                    END,
                    synced_at = now(),
                    expires_at = COALESCE(EXCLUDED.expires_at, resource_records.expires_at)
                RETURNING external_id, checksum
            )
            SELECT
                COUNT(*) FILTER (WHERE e.id IS NULL)::bigint AS created,
                COUNT(*) FILTER (WHERE e.id IS NOT NULL AND e.checksum <> u.checksum)::bigint AS updated,
                COUNT(*) FILTER (WHERE e.id IS NOT NULL AND e.checksum = u.checksum)::bigint AS skipped
            FROM upserted u
            LEFT JOIN existing e ON e.external_id = u.external_id"
        )
        .select_one()
        .await?
        .expect("CTE upsert_batch_tx harus mengembalikan satu baris ringkasan");

        let created: i64 = row.try_get("created")?;
        let updated: i64 = row.try_get("updated")?;
        let skipped: i64 = row.try_get("skipped")?;

        total.created += u64::try_from(created).unwrap_or(0);
        total.updated += u64::try_from(updated).unwrap_or(0);
        total.skipped += u64::try_from(skipped).unwrap_or(0);
    }

    Ok(total)
}

pub async fn list_by_resource(
    integration_id: Uuid,
    resource: &str,
    employee_types: Option<&[String]>,
) -> laravel::Result<Vec<ResourceRecord>> {
    let rows = match employee_types {
        Some(types) if !types.is_empty() => {
            let types_json = Json(types);
            db::query!(
                "SELECT id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at
                 FROM resource_records
                 WHERE integration_id = {integration_id}
                   AND resource = {resource}
                   AND payload->>'employee_type' IN (
                       SELECT jsonb_array_elements_text(CAST({types_json} AS jsonb))
                   )
                 ORDER BY external_id ASC"
            )
            .select()
            .await?
        }
        Some(_) => return Ok(Vec::new()),
        None => {
            db::query!(
                "SELECT id, integration_id, resource, external_id, payload, checksum, source_updated_at, synced_at, expires_at
                 FROM resource_records
                 WHERE integration_id = {integration_id}
                   AND resource = {resource}
                 ORDER BY external_id ASC"
            )
            .select()
            .await?
        }
    };

    rows.iter().map(from_row).collect()
}

/// Daftar record kanonis terpaginasi dengan isolasi `application_id` dan filter O-08 / `updated_since`.
pub async fn paginate_visible(query: &ResourceListQuery) -> laravel::Result<ResourcePage> {
    let application_id = query.application_id;
    let resource = &query.resource;
    let integration_code = query.integration_code.as_deref();
    let updated_since_str = query.updated_since.map(|ts| ts.to_string());
    let page = query.page.max(1);
    let per_page = query.per_page.clamp(1, 100);
    let limit = i64::from(per_page);
    let offset = i64::from(page - 1) * limit;

    let (total_i64, rows) = match query.employee_types.as_deref() {
        Some([]) => {
            return Ok(ResourcePage {
                records: Vec::new(),
                total: 0,
                page,
                per_page,
                last_page: 1,
                full_sync_required: false,
            });
        }
        Some(types) => {
            let types_json = Json(types);
            let total_row = db::query!(
                "SELECT COUNT(*)::bigint AS total
                 FROM resource_records r
                 JOIN integrations i ON i.id = r.integration_id
                 WHERE r.resource = {resource}
                   AND (i.application_id = {application_id} OR i.application_id IS NULL)
                   AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
                   AND (CAST({updated_since_str} AS timestamptz) IS NULL OR COALESCE(r.source_updated_at, r.synced_at) >= CAST({updated_since_str} AS timestamptz))
                   AND r.payload->>'employee_type' IN (
                       SELECT jsonb_array_elements_text(CAST({types_json} AS jsonb))
                   )"
            )
            .select_one()
            .await?
            .expect("COUNT(*) resource_records harus mengembalikan satu baris");
            let total: i64 = total_row.try_get("total")?;

            let rows = db::query!(
                "SELECT r.id, r.integration_id, r.resource, r.external_id, r.payload, r.checksum, r.source_updated_at, r.synced_at, r.expires_at
                 FROM resource_records r
                 JOIN integrations i ON i.id = r.integration_id
                 WHERE r.resource = {resource}
                   AND (i.application_id = {application_id} OR i.application_id IS NULL)
                   AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
                   AND (CAST({updated_since_str} AS timestamptz) IS NULL OR COALESCE(r.source_updated_at, r.synced_at) >= CAST({updated_since_str} AS timestamptz))
                   AND r.payload->>'employee_type' IN (
                       SELECT jsonb_array_elements_text(CAST({types_json} AS jsonb))
                   )
                 ORDER BY r.external_id ASC, r.synced_at DESC
                 LIMIT {limit} OFFSET {offset}"
            )
            .select()
            .await?;

            (total, rows)
        }
        None => {
            let total_row = db::query!(
                "SELECT COUNT(*)::bigint AS total
                 FROM resource_records r
                 JOIN integrations i ON i.id = r.integration_id
                 WHERE r.resource = {resource}
                   AND (i.application_id = {application_id} OR i.application_id IS NULL)
                   AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
                   AND (CAST({updated_since_str} AS timestamptz) IS NULL OR COALESCE(r.source_updated_at, r.synced_at) >= CAST({updated_since_str} AS timestamptz))"
            )
            .select_one()
            .await?
            .expect("COUNT(*) resource_records harus mengembalikan satu baris");
            let total: i64 = total_row.try_get("total")?;

            let rows = db::query!(
                "SELECT r.id, r.integration_id, r.resource, r.external_id, r.payload, r.checksum, r.source_updated_at, r.synced_at, r.expires_at
                 FROM resource_records r
                 JOIN integrations i ON i.id = r.integration_id
                 WHERE r.resource = {resource}
                   AND (i.application_id = {application_id} OR i.application_id IS NULL)
                   AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
                   AND (CAST({updated_since_str} AS timestamptz) IS NULL OR COALESCE(r.source_updated_at, r.synced_at) >= CAST({updated_since_str} AS timestamptz))
                 ORDER BY r.external_id ASC, r.synced_at DESC
                 LIMIT {limit} OFFSET {offset}"
            )
            .select()
            .await?;

            (total, rows)
        }
    };

    let total = u64::try_from(total_i64).unwrap_or(0);
    let per_page_u64 = u64::from(per_page);
    let last_page_u64 = total.div_ceil(per_page_u64).max(1);
    let last_page = u32::try_from(last_page_u64).unwrap_or(u32::MAX);
    let records = rows.iter().map(from_row).collect::<laravel::Result<Vec<_>>>()?;

    let full_sync_required = if query.updated_since.is_some() {
        let missing_row = db::query!(
            "SELECT EXISTS(
                SELECT 1
                FROM resource_records r
                JOIN integrations i ON i.id = r.integration_id
                WHERE r.resource = {resource}
                  AND (i.application_id = {application_id} OR i.application_id IS NULL)
                  AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
                  AND r.source_updated_at IS NULL
            ) AS has_missing"
        )
        .select_one()
        .await?
        .expect("EXISTS source_updated_at IS NULL harus mengembalikan satu baris");
        missing_row.try_get::<bool>("has_missing")?
    } else {
        false
    };

    Ok(ResourcePage {
        records,
        total,
        page,
        per_page,
        last_page,
        full_sync_required,
    })
}

pub async fn find_one_visible(
    application_id: Uuid,
    resource: &str,
    external_id: &str,
    integration_code: Option<&str>,
) -> laravel::Result<Option<(ResourceRecord, String)>> {
    let row = db::query!(
        "SELECT r.id, r.integration_id, r.resource, r.external_id, r.payload, r.checksum, r.source_updated_at, r.synced_at, r.expires_at,
                i.code AS integration_code
         FROM resource_records r
         JOIN integrations i ON i.id = r.integration_id
         WHERE r.resource = {resource}
           AND r.external_id = {external_id}
           AND (i.application_id = {application_id} OR i.application_id IS NULL)
           AND (CAST({integration_code} AS text) IS NULL OR i.code = CAST({integration_code} AS text))
         ORDER BY r.synced_at DESC
         LIMIT 1"
    )
    .select_one()
    .await?;

    match row {
        Some(r) => {
            let int_code: String = r.try_get("integration_code")?;
            Ok(Some((from_row(&r)?, int_code)))
        }
        None => Ok(None),
    }
}

pub async fn find_si_asn_employee_visible(
    application_id: Uuid,
    nip: &str,
) -> laravel::Result<Option<(ResourceRecord, String)>> {
    let row = db::query!(
        "SELECT r.id, r.integration_id, r.resource, r.external_id, r.payload, r.checksum, r.source_updated_at, r.synced_at, r.expires_at,
                i.code AS integration_code
         FROM resource_records r
         JOIN integrations i ON i.id = r.integration_id
         WHERE r.resource = 'employees'
           AND (i.code IN ('si-asn', 'si_asn') OR i.adapter_key = 'si_asn')
           AND (i.application_id = {application_id} OR i.application_id IS NULL)
           AND (r.external_id = {nip} OR r.payload->>'employee_number' = {nip})
         ORDER BY r.synced_at DESC
         LIMIT 1"
    )
    .select_one()
    .await?;

    match row {
        Some(r) => {
            let int_code: String = r.try_get("integration_code")?;
            Ok(Some((from_row(&r)?, int_code)))
        }
        None => Ok(None),
    }
}

/// Ambil batch record kanonis untuk sinkronisasi outbound (`Cursor::Offset`).
pub async fn list_outbound_batch(
    target_integration_id: Uuid,
    resource: &str,
    offset: u64,
    limit: u32,
) -> laravel::Result<Vec<ResourceRecord>> {
    let limit_i64 = i64::from(limit.clamp(1, 100));
    let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

    let rows = db::query!(
        "SELECT r.id, r.integration_id, r.resource, r.external_id, r.payload, r.checksum, r.source_updated_at, r.synced_at, r.expires_at
         FROM resource_records r
         JOIN integrations src ON src.id = r.integration_id
         JOIN integrations target ON target.id = {target_integration_id}
         WHERE r.resource = {resource}
           AND (
               src.id = {target_integration_id}
               OR src.application_id IS NULL
               OR target.application_id IS NULL
               OR src.application_id = target.application_id
           )
         ORDER BY r.external_id ASC, r.synced_at DESC
         LIMIT {limit_i64} OFFSET {offset_i64}"
    )
    .select()
    .await?;

    rows.iter().map(from_row).collect()
}
