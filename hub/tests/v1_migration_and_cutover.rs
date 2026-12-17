mod common;

use hub::actions::cutover::{
    CutoverError, CutoverVerifyOptions, compare_v1_v2_samples, parse_cutover_samples,
};
use hub::actions::v1_migration::{
    V1MigrationError, V1MigrationOptions, load_v1_export, run_v1_migration,
    run_v1_migration_from_path,
};
use hub::crypto::CredentialBox;
use hub::models::{application, application_credential, credential, integration};
use laravel::Application;
use laravel::db;
use laravel::http::StatusCode;
use laravel::http::client::{self, Request};
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use serde_json::{Value, json};
use uuid::Uuid;

fn build_v1_sample_export(
    app_id: Uuid,
    int_id: Uuid,
    secret_plain: &str,
    v1_password: &str,
) -> Value {
    json!({
        "applications": [
            {
                "id": app_id,
                "name": "Corpu Karawang",
                "slug": "corpu",
                "client_id": "v1_corpu_client",
                "client_secret_hash": "$argon2id$v=19$m=19456,t=2,p=1$fakehash",
                "allowed_scopes": ["employees:read", "integration:sync"],
                "redirect_uris": ["https://corpu.karawangkab.go.id/auth/callback"],
                "is_active": true,
                "token_version": 3,
                "owner_unit": "BKPSDM"
            }
        ],
        "integrations": [
            {
                "id": int_id,
                "name": "SIM-ASN Legacy",
                "slug": "sim-asn",
                "base_url": "https://api.sim-asn.bkpsdm.karawangkab.go.id",
                "is_active": true
            }
        ],
        "integration_credentials": [
            {
                "id": 1,
                "integration_id": int_id,
                "key": "client_secret",
                "value": secret_plain,
                "is_secret": true
            },
            {
                "id": 2,
                "integration_id": int_id,
                "key": "client_id",
                "value": "hub-simasn-v1",
                "is_secret": false
            },
            {
                "id": 3,
                "integration_id": int_id,
                "key": "token_path",
                "value": "/oauth/token",
                "is_secret": false
            }
        ],
        "audit_logs": [
            {
                "id": "88888888-8888-4888-8888-888888888881",
                "application_id": app_id,
                "service": "sim-asn",
                "operation": "pegawai.detail",
                "outcome": "success",
                "status_code": 200,
                "latency_ms": 42,
                "request_id": "req-v1-001",
                "ip": "103.10.20.30",
                "created_at": "2026-11-15T08:30:00Z"
            }
        ],
        "users": [
            {
                "name": "Admin Terdaftar",
                "email": "admin.sso@karawangkab.go.id",
                "role": "hub_admin",
                "password": v1_password
            },
            {
                "name": "Admin Belum Ada Di SIM-ASN",
                "email": "orphan.user@karawangkab.go.id",
                "role": "operator",
                "password": v1_password
            }
        ],
        "sim_asn_users": [
            {
                "id": "simasn-user-1001",
                "email": "Admin.SSO@karawangkab.go.id",
                "name": "Admin Terdaftar"
            }
        ],
        "storage_blobs": [
            { "id": 1, "sha256": "abc" },
            { "id": 2, "sha256": "def" }
        ],
        "storage_files": [
            { "id": 10, "name": "sk.pdf" }
        ],
        "storage_folders": [
            { "id": 20, "name": "arsip" }
        ]
    })
}

#[laravel::test(app = common::app)]
async fn v1_migration_dry_run_and_idempotent_live_migration(
    app: Application,
) -> laravel::Result<()> {
    let app_id = Uuid::now_v7();
    let int_id = Uuid::now_v7();
    let secret_plain = "SUPER_SECRET_V1_PLAIN_VALUE_999";
    let v1_password = "legacy-bcrypt-password-never-copied";

    let export_json = build_v1_sample_export(app_id, int_id, secret_plain, v1_password);
    let tmp_dir = std::env::temp_dir().join(format!("hub_v1_mig_test_{}", Uuid::now_v7()));
    std::fs::create_dir_all(&tmp_dir)?;
    let input_path = tmp_dir.join("export.json");
    let dry_report_path = tmp_dir.join("dry_report.json");
    let live_report_path = tmp_dir.join("live_report.json");
    std::fs::write(&input_path, serde_json::to_string_pretty(&export_json)?)?;

    let crypto_box = CredentialBox::from_config().unwrap();

    // 1. Dry-run tidak menulis ke database
    let dry_report = run_v1_migration_from_path(
        &input_path,
        &crypto_box,
        &V1MigrationOptions {
            dry_run: true,
            report_path: Some(dry_report_path.clone()),
            directory: Vec::new(),
        },
    )
    .await
    .unwrap();

    assert!(dry_report.dry_run);
    assert!(dry_report.secret_count_verified);
    assert_eq!(dry_report.v1_secret_count, 1);
    assert_eq!(dry_report.migrated_secret_count, 1);
    assert_eq!(dry_report.skipped_storage_records, 4);
    assert_eq!(dry_report.admins_migrated, 1);
    assert_eq!(dry_report.unmatched_admins.len(), 1);
    assert_eq!(
        dry_report.unmatched_admins[0].email,
        "orphan.user@karawangkab.go.id"
    );
    app.assert_database_count("applications", 0).await;
    app.assert_database_count("integrations", 0).await;
    app.assert_database_count("credentials", 0).await;
    app.assert_database_count("hub_admins", 0).await;

    let dry_report_raw = std::fs::read_to_string(&dry_report_path)?;
    assert!(!dry_report_raw.contains(secret_plain));
    assert!(!dry_report_raw.contains(v1_password));

    // 2. Live run pertama
    let live_report = run_v1_migration_from_path(
        &input_path,
        &crypto_box,
        &V1MigrationOptions {
            dry_run: false,
            report_path: Some(live_report_path.clone()),
            directory: Vec::new(),
        },
    )
    .await
    .unwrap();

    assert!(!live_report.dry_run);
    assert!(live_report.secret_count_verified);
    assert_eq!(live_report.applications_created, 1);
    assert_eq!(live_report.application_credentials_migrated, 1);
    assert_eq!(live_report.integrations_created, 1);
    assert_eq!(live_report.v1_secret_count, 1);
    assert_eq!(live_report.migrated_secret_count, 1);
    assert_eq!(live_report.non_secret_configs_merged, 2);
    assert_eq!(live_report.audit_logs_migrated, 1);
    assert_eq!(live_report.admins_migrated, 1);
    assert_eq!(live_report.unmatched_admins.len(), 1);
    assert_eq!(live_report.skipped_storage_records, 4);

    // Verifikasi aplikasi & token_version
    let migrated_app = application::find_by_code("corpu").await?.unwrap();
    assert_eq!(migrated_app.id, app_id);
    let app_cred = application_credential::find_with_application_by_client_id("v1_corpu_client")
        .await?
        .unwrap();
    assert_eq!(app_cred.credential.token_version, 3);
    assert_eq!(
        app_cred.credential.scopes,
        vec!["employees:read", "integration:sync"]
    );

    // Verifikasi integrasi berstatus awal `draft` & config non-rahasia tergabung
    let migrated_int = integration::find_by_code("sim-asn").await?.unwrap();
    assert_eq!(migrated_int.status, "draft");
    assert_eq!(
        migrated_int.base_url.as_deref(),
        Some("https://api.sim-asn.bkpsdm.karawangkab.go.id")
    );
    assert_eq!(migrated_int.config["client_id"], "hub-simasn-v1");
    assert_eq!(migrated_int.config["token_path"], "/oauth/token");
    assert!(migrated_int.config.get("client_secret").is_none());

    // Verifikasi kredensial terenkripsi dengan CredentialBox
    let cred_row = credential::find_active(migrated_int.id, "client_secret")
        .await?
        .unwrap();
    assert_eq!(cred_row.key_version, crypto_box.active_key_version());
    assert_eq!(crypto_box.open(&cred_row.as_sealed()).unwrap(), secret_plain);

    // Verifikasi audit_events (`changes` null)
    let audit_row = db::query!(
        "SELECT actor_type, actor_id, action, changes, correlation_id
         FROM audit_events
         WHERE action = 'sim-asn.pegawai.detail'"
    )
    .select_one()
    .await?
    .unwrap();
    assert_eq!(audit_row.try_get::<String>("actor_type")?, "application");
    assert_eq!(
        audit_row.try_get::<Option<String>>("actor_id")?,
        Some(app_id.to_string())
    );
    assert_eq!(audit_row.try_get::<Option<Value>>("changes")?, None);
    assert_eq!(
        audit_row.try_get::<Option<String>>("correlation_id")?,
        Some("req-v1-001".to_owned())
    );

    // Verifikasi hub_admins tanpa password v1
    app.assert_database_count("hub_admins", 1).await;
    let admin_row = db::query!(
        "SELECT sim_asn_user_id, email, role, is_break_glass, password_hash
         FROM hub_admins
         WHERE sim_asn_user_id = 'simasn-user-1001'"
    )
    .select_one()
    .await?
    .unwrap();
    assert_eq!(admin_row.try_get::<String>("role")?, "hub_admin");
    assert!(!admin_row.try_get::<bool>("is_break_glass")?);
    assert_eq!(
        admin_row.try_get::<Option<String>>("password_hash")?,
        None
    );

    let live_report_raw = std::fs::read_to_string(&live_report_path)?;
    assert!(!live_report_raw.contains(secret_plain));
    assert!(!live_report_raw.contains(v1_password));

    // 3. Jalankan ulang (idempoten) -> tidak ada duplikasi
    let rerun_report = run_v1_migration_from_path(
        &input_path,
        &crypto_box,
        &V1MigrationOptions {
            dry_run: false,
            report_path: None,
            directory: Vec::new(),
        },
    )
    .await
    .unwrap();

    assert_eq!(rerun_report.applications_created, 0);
    assert_eq!(rerun_report.applications_updated, 1);
    assert_eq!(rerun_report.integrations_created, 0);
    assert_eq!(rerun_report.integrations_updated, 1);
    assert_eq!(rerun_report.audit_logs_migrated, 0);
    assert_eq!(rerun_report.audit_logs_skipped_existing, 1);
    assert!(rerun_report.secret_count_verified);

    app.assert_database_count("applications", 1).await;
    app.assert_database_count("application_credentials", 1).await;
    app.assert_database_count("integrations", 1).await;
    app.assert_database_count("credentials", 1).await;
    app.assert_database_count("audit_events", 1).await;
    app.assert_database_count("hub_admins", 1).await;

    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[laravel::test(app = common::app)]
async fn v1_migration_rejects_null_secret_count_mismatch(_app: Application) -> laravel::Result<()> {
    let int_id = Uuid::now_v7();
    let bundle_json = json!({
        "integrations": [
            { "id": int_id, "name": "TTE", "slug": "tte", "base_url": "https://tte.example.test" }
        ],
        "integration_credentials": [
            { "integration_id": int_id, "key": "api_key", "value": null, "is_secret": true }
        ]
    });
    let bundle: hub::actions::v1_migration::V1ExportBundle = serde_json::from_value(bundle_json)?;
    let crypto_box = CredentialBox::from_config().unwrap();

    let err = run_v1_migration(&bundle, &crypto_box, &V1MigrationOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        V1MigrationError::SecretCountMismatch {
            v1_count: 1,
            migrated_count: 0
        }
    ));
    Ok(())
}

#[test]
fn v1_integration_credential_debug_redacts_secret_value() {
    let raw = json!({
        "applications": [],
        "integrations": [],
        "integration_credentials": [
            { "integration_id": Uuid::now_v7(), "key": "client_secret", "value": "RAHASIA_123", "is_secret": true }
        ]
    });
    let tmp = std::env::temp_dir().join(format!("hub_debug_redact_{}.json", Uuid::now_v7()));
    std::fs::write(&tmp, raw.to_string()).unwrap();
    let bundle = load_v1_export(&tmp).unwrap();
    let _ = std::fs::remove_file(&tmp);

    let dbg = format!("{:?}", bundle.integration_credentials[0]);
    assert!(!dbg.contains("RAHASIA_123"));
    assert!(dbg.contains("[redacted]"));
}

#[test]
fn cutover_compare_requires_minimum_10_samples_and_uuid_keys() {
    let sample = json!({
        "id": Uuid::now_v7().to_string(),
        "nama": "Budi",
        "nip": null,
        "skpd": null,
        "jenis": "politisi",
        "status": "active"
    });
    let v2 = json!({
        "external_id": sample["id"],
        "full_name": "Budi",
        "employee_number": null,
        "organization_external_id": null,
        "organization_name": null,
        "organization_short_name": null,
        "organization_type": null,
        "employee_type": "politisi",
        "employment_status": "active"
    });

    let err = compare_v1_v2_samples(&[sample], &[v2], CutoverVerifyOptions::default()).unwrap_err();
    assert!(matches!(
        err,
        CutoverError::InsufficientSamples {
            found: 1,
            required: 10
        }
    ));

    // Tolak NIP sebagai kunci ketika id bukan UUID
    let bad_key = json!({
        "id": "198001012005011001",
        "nama": "Salah Kunci"
    });
    let err_key = compare_v1_v2_samples(
        &vec![bad_key.clone(); 10],
        &vec![bad_key; 10],
        CutoverVerifyOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err_key, CutoverError::InvalidInput(_)));
}

#[test]
fn cutover_compare_passes_10_samples_including_null_nip_and_null_skpd() {
    let mut v1_list = Vec::new();
    let mut v2_list = Vec::new();

    for idx in 0..10 {
        let id = Uuid::now_v7().to_string();
        if idx < 3 {
            // Kasus politisi: nip: null, skpd: null, unit_kerja: null, custom_fields: null
            v1_list.push(json!({
                "id": id,
                "jenis": "politisi",
                "nip": null,
                "nama": format!("Anggota Dewan {idx}"),
                "status": "active",
                "tanggal_pensiun": null,
                "skpd": null,
                "unit_kerja": null,
                "custom_fields": null
            }));
            v2_list.push(json!({
                "external_id": id,
                "employee_type": "politisi",
                "employee_number": null,
                "full_name": format!("Anggota Dewan {idx}"),
                "employment_status": "active",
                "retirement_date": null,
                "organization_external_id": null,
                "organization_name": null,
                "organization_short_name": null,
                "organization_type": null,
                "unit_external_id": null,
                "unit_name": null,
                "custom_fields": [],
                "synced_at": "2026-12-10T01:00:00Z"
            }));
        } else {
            v1_list.push(json!({
                "id": id,
                "jenis": "pns",
                "nip": format!("19800101200501100{idx}"),
                "nama": format!("Pegawai ASN {idx}"),
                "status": "active",
                "tanggal_pensiun": { "tanggal_pensiun": "2040-02-01" },
                "skpd": { "id": 1, "nama": "BKPSDM", "singkatan": "BKPSDM", "jenis": "badan" },
                "unit_kerja": { "id": 11, "nama": "Bidang Mutasi" },
                "custom_fields": []
            }));
            v2_list.push(json!({
                "external_id": id,
                "employee_type": "pns",
                "employee_number": format!("19800101200501100{idx}"),
                "full_name": format!("Pegawai ASN {idx}"),
                "employment_status": "active",
                "retirement_date": "2040-02-01",
                "organization_external_id": 1,
                "organization_name": "BKPSDM",
                "organization_short_name": "BKPSDM",
                "organization_type": "badan",
                "unit_external_id": 11,
                "unit_name": "Bidang Mutasi",
                "custom_fields": [],
                "synced_at": "2026-12-10T02:00:00Z"
            }));
        }
    }

    let report =
        compare_v1_v2_samples(&v1_list, &v2_list, CutoverVerifyOptions::default()).unwrap();
    assert!(report.passed);
    assert_eq!(report.total_samples, 10);
    assert_eq!(report.matched_count, 10);
    assert_eq!(report.mismatch_count, 0);

    // Uji parse_cutover_samples dan deteksi selisih
    v2_list[5]["full_name"] = json!("Nama Berbeda");
    let wrapped = json!({ "v1": v1_list, "v2": v2_list }).to_string();
    let (parsed_v1, parsed_v2) = parse_cutover_samples(&wrapped).unwrap();
    let diff_report =
        compare_v1_v2_samples(&parsed_v1, &parsed_v2, CutoverVerifyOptions::default()).unwrap();
    assert!(!diff_report.passed);
    assert_eq!(diff_report.matched_count, 9);
    assert_eq!(diff_report.mismatch_count, 1);
    assert_eq!(diff_report.diffs[0].differing_fields[0].field, "full_name");
}

#[laravel::test(app = common::app)]
async fn v1_aliases_emit_deprecation_sunset_and_successor_link_headers(
    app: Application,
) -> laravel::Result<()> {
    app.seed(hub::seeders::adapters).await;

    let registered = hub::actions::applications::register_application(
        hub::actions::applications::RegisterApplicationInput {
            code: "corpu-cutover".to_owned(),
            name: "Corpu Cutover".to_owned(),
            owner_unit: "BKPSDM".to_owned(),
            description: None,
        },
    )
    .await
    .unwrap();
    let issued = hub::actions::applications::issue_credential(
        hub::actions::applications::IssueCredentialInput {
            application_id: registered.id,
            name: "cutover-cred".to_owned(),
            scopes: vec![
                "employees:read".to_owned(),
                "tte:sign".to_owned(),
            ],
            expires_at: None,
        },
    )
    .await
    .unwrap();

    let token_res = app
        .post("/api/v1/apps/token")
        .json(json!({
            "grant_type": "client_credentials",
            "client_id": issued.credential.client_id,
            "client_secret": issued.client_secret,
        }))
        .await;
    token_res.assert_ok();
    let token = token_res.json()["data"]["access_token"]
        .as_str()
        .unwrap()
        .to_owned();

    // Seed integrasi sim-asn, si-asn, dan tte
    let sim_int = integration::insert(&integration::NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://simasn.example.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 5000,
        retry_policy: json!({"max": 1, "backoff_ms": [100]}),
        config: json!({}),
    })
    .await?;

    let si_int = integration::insert(&integration::NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "si_asn".to_owned(),
        code: "si-asn".to_owned(),
        name: "SI-ASN".to_owned(),
        category: "directory".to_owned(),
        base_url: Some("https://siasn.example.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 5000,
        retry_policy: json!({"max": 1, "backoff_ms": [100]}),
        config: json!({}),
    })
    .await?;

    let emp_uuid = Uuid::now_v7().to_string();
    let payload = json!({
        "employee_type": "pns",
        "employee_number": "198501012010011001",
        "full_name": "Pegawai Cutover"
    });
    for int_id in [sim_int.id, si_int.id] {
        hub::models::resource_record::upsert_if_changed(&hub::models::resource_record::UpsertResourceInput {
            integration_id: int_id,
            resource: "employees".to_owned(),
            external_id: emp_uuid.clone(),
            payload: payload.clone(),
            checksum: "sha256:abc".to_owned(),
            source_updated_at: None,
            expires_at: None,
        })
        .await?;
    }

    // 1. Alias SIM-ASN
    let res_sim = app
        .get(format!("/api/v1/sim-asn/pegawai/{emp_uuid}"))
        .header("Authorization", format!("Bearer {token}"))
        .await;
    res_sim.assert_ok();
    assert_eq!(res_sim.header("deprecation"), Some("true"));
    assert!(res_sim.header("sunset").is_some());
    assert_eq!(
        res_sim.header("link"),
        Some(format!("</api/v1/resources/employees/{emp_uuid}>; rel=\"successor-version\"").as_str())
    );

    // 2. Alias SI-ASN
    let res_si = app
        .get("/api/v1/si-asn/pegawai/198501012010011001")
        .header("Authorization", format!("Bearer {token}"))
        .await;
    res_si.assert_ok();
    assert_eq!(res_si.header("deprecation"), Some("true"));
    assert!(res_si.header("sunset").is_some());
    assert_eq!(
        res_si.header("link"),
        Some("</api/v1/resources/employees>; rel=\"successor-version\"")
    );

    // 3. Alias TTE Sign
    let tte_int = integration::insert(&integration::NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "generic_rest".to_owned(),
        code: "tte".to_owned(),
        name: "TTE".to_owned(),
        category: "signature".to_owned(),
        base_url: Some("https://tte.example.test".to_owned()),
        auth_type: "bearer".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 5000,
        retry_policy: json!({"max": 1, "backoff_ms": [100]}),
        config: json!({}),
    })
    .await?;

    hub::models::integration_endpoint::insert(&hub::models::integration_endpoint::NewIntegrationEndpoint {
        id: Uuid::now_v7(),
        integration_id: tte_int.id,
        code: "documents.sign".to_owned(),
        method: "POST".to_owned(),
        path: "/api/sign".to_owned(),
        direction: "outbound".to_owned(),
        resource: None,
        pagination: None,
        request_schema: None,
        response_schema: None,
    })
    .await?;

    let crypto_box = CredentialBox::from_config().unwrap();
    hub::actions::credentials::store_credential(&crypto_box, tte_int.id, "token", "tte-secret", None)
        .await
        .unwrap();

    let _fake = client::fake()
        .prevent_stray_requests()
        .with("https://tte.example.test/api/sign", |_: &Request| {
            client::response()
                .status(StatusCode::OK)
                .json(json!({ "signed": true, "document_id": "doc-1" }))
        });

    let res_tte = app
        .post("/api/v1/tte/sign")
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({ "document_id": "doc-1" }))
        .await;
    res_tte.assert_ok();
    assert_eq!(res_tte.header("deprecation"), Some("true"));
    assert!(res_tte.header("sunset").is_some());
    assert_eq!(
        res_tte.header("link"),
        Some("</api/v1/integrations/tte/sign>; rel=\"successor-version\"")
    );

    Ok(())
}
