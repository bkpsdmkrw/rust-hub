//! Handler Developer Portal publik (`/developer` dan `/dokumen-api`, T17).
//!
//! Menyajikan kontrak API `/api/v1` per domain lengkap dengan contoh request/response,
//! tanpa membocorkan URL upstream, secret, atau kredensial nyata (ADR-005).

use laravel::inertia::{self, Page, props};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct DeveloperEndpointDoc {
    pub method: &'static str,
    pub path: &'static str,
    pub scope: &'static str,
    pub summary: &'static str,
    pub headers: Vec<&'static str>,
    pub request_example: Option<&'static str>,
    pub response_example: &'static str,
    pub notes: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeveloperDomainDoc {
    pub key: &'static str,
    pub title: &'static str,
    pub badge: &'static str,
    pub description: &'static str,
    pub endpoints: Vec<DeveloperEndpointDoc>,
}

#[allow(clippy::too_many_lines)]
pub fn build_api_domains() -> Vec<DeveloperDomainDoc> {
    vec![
        DeveloperDomainDoc {
            key: "app-token",
            title: "1. App Token (Client Credentials)",
            badge: "Auth Mesin",
            description: "Autentikasi aplikasi konsumen memakai grant client_credentials (JWT HS256 typ=app, TTL 3600 detik, pencabutan instan lewat token_version).",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/apps/token",
                    scope: "publik (client_id + client_secret)",
                    summary: "Menukar kredensial aplikasi menjadi Bearer access_token JWT ber-scope.",
                    headers: vec!["Content-Type: application/json"],
                    request_example: Some(
                        r#"{
  "grant_type": "client_credentials",
  "client_id": "hub_app_corpu_01",
  "client_secret": "<client_secret_dari_portal>",
  "scope": "employees:read integration:sync sync:read"
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "access_token": "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9...",
    "token_type": "Bearer",
    "expires_in": 3600,
    "scope": "employees:read integration:sync sync:read"
  }
}"#,
                    notes: vec![
                        "JWT memuat claim typ=\"app\", sub=client_id, app_id, scope, dan token_version.",
                        "Jika kredensial dicabut di portal, token lama langsung ditolak (401) tanpa menunggu TTL 3600 detik habis.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/apps/me",
                    scope: "Bearer app token",
                    summary: "Memeriksa identitas aplikasi, client_id, scope aktif, dan token_version pemegang token.",
                    headers: vec!["Authorization: Bearer <access_token>"],
                    request_example: None,
                    response_example: r#"{
  "data": {
    "application_id": "01945000-0000-7000-8000-000000000001",
    "code": "corpu",
    "name": "Karawang Corpu",
    "client_id": "hub_app_corpu_01",
    "scopes": ["employees:read", "integration:sync", "sync:read"],
    "token_version": 1
  }
}"#,
                    notes: vec!["Gunakan endpoint ini untuk verifikasi koneksi awal token aplikasi."],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "oauth-broker",
            title: "2. OAuth Broker Pengguna (ADR-014)",
            badge: "SSO Pengguna",
            description: "Delegasi login pengguna aplikasi (seperti ASN di Corpu) ke SSO SIM-ASN melalui HUB sebagai OAuth2 Authorization Code + PKCE broker.",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/oauth/authorize",
                    scope: "web redirect (client_id + redirect_uri terdaftar)",
                    summary: "Memulai alur login pengguna ke SIM-ASN. redirect_uri wajib terdaftar di aplikasi dan state wajib diisi.",
                    headers: vec!["Query: client_id, redirect_uri, response_type=code, state, code_challenge, code_challenge_method=S256"],
                    request_example: Some(
                        r#"GET /api/v1/oauth/authorize?client_id=hub_app_corpu_01&response_type=code&redirect_uri=https%3A%2F%2Fcorpu.karawangkab.go.id%2Fauth%2Fcallback&state=st_98ab12&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256"#,
                    ),
                    response_example: r#"HTTP/1.1 302 Found
Location: https://<sim-asn-host>/oauth/authorize?...
// Setelah pengguna login di SIM-ASN:
// Callback masuk ke GET /api/v1/auth/callback
// lalu HUB meneruskan 302 ke redirect_uri aplikasi:
Location: https://corpu.karawangkab.go.id/auth/callback?code=hub_code_...&state=st_98ab12"#,
                    notes: vec![
                        "Bila redirect_uri tidak terdaftar pada aplikasi, HUB menolak dengan HTTP 400 Problem Details (tidak pernah redirect ke URI asing).",
                        "Authorization code disimpan sebagai SHA-256 hash, berlaku maks 5 menit, dan hanya dapat dipakai satu kali (used_at).",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/oauth/token",
                    scope: "client_id + client_secret + PKCE code_verifier",
                    summary: "Menukar authorization code atau refresh_token menjadi identity access_token (typ=identity, TTL 900 detik).",
                    headers: vec!["Content-Type: application/json"],
                    request_example: Some(
                        r#"{
  "grant_type": "authorization_code",
  "client_id": "hub_app_corpu_01",
  "client_secret": "<client_secret>",
  "code": "hub_code_...",
  "redirect_uri": "https://corpu.karawangkab.go.id/auth/callback",
  "code_verifier": "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "access_token": "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9...",
    "token_type": "Bearer",
    "expires_in": 900,
    "refresh_token": "hub_rt_...",
    "scope": "openid profile"
  }
}"#,
                    notes: vec![
                        "TTL identity token adalah 900 detik (15 menit), terpisah dari app token 3600 detik.",
                        "Mendukung grant_type=refresh_token dengan rotasi token otomatis.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/users/me",
                    scope: "Bearer identity token (typ=identity)",
                    summary: "Mengambil profil identitas ASN yang terautentikasi tanpa role atau scope bisnis aplikasi.",
                    headers: vec!["Authorization: Bearer <identity_access_token>"],
                    request_example: None,
                    response_example: r#"{
  "data": {
    "id": "01945000-0000-7000-8000-000000000099",
    "sim_asn_user_id": "usr-simasn-4500bb74",
    "email": "budi.santoso@karawangkab.go.id",
    "given_name": "Budi",
    "family_name": "Santoso",
    "full_name": "Budi Santoso",
    "employee_external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13"
  }
}"#,
                    notes: vec![
                        "id adalah kunci pemetaan stabil di aplikasi konsumen; jangan memakai email sebagai primary key.",
                        "employee_external_id bernilai null bila akun belum tertaut ke pegawai dan tetap mengembalikan 200 OK.",
                    ],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "integrations",
            title: "3. Integrasi, If-Match & Uji Koneksi 4 Tahap",
            badge: "T06 · T16",
            description: "Inspeksi dan pengelolaan integrasi milik aplikasi sendiri maupun milik platform (ADR-013/O-07) dengan optimistic concurrency If-Match dan kredensial write-only.",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/integrations",
                    scope: "integration:read",
                    summary: "Daftar integrasi milik aplikasi pemanggil dan integrasi platform (application_id IS NULL).",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: None,
                    response_example: r#"{
  "data": [
    {
      "integration": {
        "id": "01945000-0000-7000-8000-000000000010",
        "code": "sim-asn",
        "name": "SIM-ASN BKPSDM Karawang",
        "adapter_key": "sim_asn",
        "category": "directory",
        "auth_type": "oauth2_cc",
        "status": "active",
        "updated_at": "2026-12-10T03:00:00Z"
      },
      "ownership": "platform",
      "etag": "2026-12-10T03:00:00Z"
    }
  ]
}"#,
                    notes: vec!["Integrasi milik aplikasi lain tidak pernah dikembalikan (akses langsung by code mengembalikan 404)."],
                },
                DeveloperEndpointDoc {
                    method: "PUT",
                    path: "/api/v1/integrations/{code}",
                    scope: "integration:write",
                    summary: "Mengubah konfigurasi integrasi (termasuk platform) dengan wajib menyertakan header If-Match.",
                    headers: vec![
                        "Authorization: Bearer <app_token>",
                        "If-Match: \"2026-12-10T03:00:00Z\"",
                        "Content-Type: application/json",
                        "X-Hub-Timestamp: <opsional_unix_epoch>",
                        "X-Hub-Signature-256: <opsional_sha256_hmac>",
                    ],
                    request_example: Some(
                        r#"{
  "name": "SIM-ASN BKPSDM Karawang",
  "timeout_ms": 20000,
  "config": {
    "base_url": "https://api.sim-asn.bkpsdm.karawangkab.go.id",
    "token_path": "/oauth/token",
    "scope": "*",
    "page_size": 100,
    "schedule_enabled": true,
    "schedule_interval_minutes": 60
  }
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "code": "sim-asn",
    "status": "active",
    "timeout_ms": 20000,
    "updated_at": "2026-12-10T04:15:10Z"
  },
  "etag": "2026-12-10T04:15:10Z"
}"#,
                    notes: vec![
                        "Jika header If-Match tidak cocok dengan updated_at terbaru, server menolak dengan 409 Conflict (Problem Details).",
                        "Jika X-Hub-Timestamp / X-Hub-Signature-256 dikirim, HUB memverifikasi HMAC menggunakan slot signing_secret/webhook_secret integrasi (±300 detik).",
                        "Setiap perubahan mencatat audit_events dan memicu webhook integration.updated.",
                        "Penghapusan integrasi platform (DELETE) ditolak 403 Forbidden untuk aplikasi; hanya HUB Admin melalui portal.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "PUT",
                    path: "/api/v1/integrations/{code}/credentials",
                    scope: "credential:write",
                    summary: "Menyimpan atau merotasi slot rahasia kredensial (write-only, terenkripsi AES-256-GCM).",
                    headers: vec!["Authorization: Bearer <app_token>", "Content-Type: application/json"],
                    request_example: Some(
                        r#"{
  "slot": "client_secret",
  "value": "<nilai_rahasia_baru>",
  "rotate": true
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "slot": "client_secret",
    "status": "active",
    "key_version": "a1b2c3d4",
    "rotated_at": "2026-12-10T04:16:00Z",
    "last_used_at": null
  }
}"#,
                    notes: vec!["Nilai rahasia tidak pernah dikembalikan pada respons atau dicatat di audit_events."],
                },
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/integrations/{code}/test",
                    scope: "integration:test",
                    summary: "Menjalankan uji koneksi 4 tahap (DNS -> TLS -> Auth -> Sample) dengan proteksi SSRF.",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: Some(r#"{}"#),
                    response_example: r#"{
  "data": {
    "integration_id": "01945000-0000-7000-8000-000000000010",
    "integration_code": "sim-asn",
    "previous_status": "testing",
    "status": "active",
    "ok": true,
    "correlation_id": "corr-test-1",
    "stages": [
      { "stage": "dns", "ok": true, "duration_ms": 12, "detail": "Resolusi DNS publik valid." },
      { "stage": "tls", "ok": true, "duration_ms": 48, "detail": "Jabat tangan TLS berhasil." },
      { "stage": "auth", "ok": true, "duration_ms": 210, "detail": "Token autentikasi diterima." },
      { "stage": "sample", "ok": true, "duration_ms": 185, "detail": "HTTP 200" }
    ]
  }
}"#,
                    notes: vec![
                        "Status integrasi hanya berubah menjadi active bila keempat tahap lulus DAN mapping wajib (external_id, full_name) sudah lengkap; jika mapping belum lengkap status menjadi testing.",
                        "Jika tahap Auth gagal pasca rotasi kredensial, kredensial versi N+1 ditandai failed dan versi N (transition) otomatis dikembalikan ke active.",
                    ],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "sync",
            title: "4. Sinkronisasi & Idempotency-Key",
            badge: "T11 · T12",
            description: "Pemicuan sinkronisasi asinkron yang aman diulang (Idempotency-Key per integrasi), dapat dilanjutkan lewat cursor, dan memantau progres per status.",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/integrations/{code}/sync",
                    scope: "integration:sync",
                    summary: "Menjadwalkan job sinkronisasi inbound maupun outbound secara idempoten (HTTP 202 Accepted).",
                    headers: vec![
                        "Authorization: Bearer <app_token>",
                        "Idempotency-Key: 7f3c91a0-corpu-20261210",
                        "Content-Type: application/json",
                    ],
                    request_example: Some(
                        r#"{
  "endpoint": "employees.list",
  "params": {
    "updated_since": "2026-12-01T00:00:00Z"
  }
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "job_id": "01945000-0000-7000-8000-000000000200",
    "integration": "sim-asn",
    "endpoint": "employees.list",
    "status": "pending",
    "created": true
  }
}"#,
                    notes: vec![
                        "Permintaan berulang dengan Idempotency-Key yang sama pada integrasi yang sama mengembalikan job_id eksisting (created: false) tanpa membuat job ganda.",
                        "Endpoint berarah outbound mendorong data kanonis/params.records ke sistem tujuan menggunakan SyncEngine & IntegrationAdapter::push.",
                        "Integrasi aktif dengan config.schedule_enabled=true juga dijadwalkan otomatis oleh scheduler HUB (perintah sync:schedule-dispatch).",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/sync-jobs/{id}",
                    scope: "sync:read",
                    summary: "Memeriksa status, jumlah baris (read/created/updated/skipped/failed), source_total, dan rincian error job.",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: None,
                    response_example: r#"{
  "data": {
    "id": "01945000-0000-7000-8000-000000000200",
    "integration": "sim-asn",
    "endpoint_code": "employees.list",
    "direction": "inbound",
    "status": "succeeded",
    "attempt": 1,
    "counts": {
      "read": 20247,
      "created": 120,
      "updated": 45,
      "skipped": 20082,
      "failed": 0,
      "source_total": 20247,
      "total_discrepancy": 0,
      "pages_skipped_detected": false
    },
    "started_at": "2026-12-10T03:00:01Z",
    "finished_at": "2026-12-10T03:00:38Z"
  }
}"#,
                    notes: vec![
                        "Juga tersedia GET /api/v1/sync-jobs?status=failed&integration=sim-asn&page=1&per_page=20.",
                        "Jika sumber melaporkan total lebih besar daripada jumlah baris terbaca pada sync penuh, pages_skipped_detected bernilai true dan log sync.total_mismatch dicatat.",
                    ],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "resources",
            title: "5. Resource Kanonis, employee_type & meta.stale",
            badge: "T14 · O-08",
            description: "Membaca data kanonis ter-cache di HUB dengan paginasi server-side (per_page maks 100), filter employee_type, dan sinyal degradasi aman meta.stale.",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/resources/{resource}",
                    scope: "<resource>:read (mis. employees:read)",
                    summary: "Daftar resource kanonis terpaginasi. Untuk pegawai gunakan filter ?employee_type=pns,pppk,pppk_pw.",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: Some(
                        r#"GET /api/v1/resources/employees?employee_type=pns,pppk,pppk_pw&updated_since=2026-12-01T00:00:00Z&page=1&per_page=100"#,
                    ),
                    response_example: r#"{
  "data": [
    {
      "external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13",
      "employee_type": "pns",
      "employee_number": "197805211997111001",
      "full_name": "Asep Aang Rahmatullah",
      "organization_external_id": "1",
      "organization_name": "Sekretariat Daerah",
      "employment_status": "active",
      "synced_at": "2026-12-10T03:00:38Z",
      "source_updated_at": "2026-12-10T02:55:00Z"
    }
  ],
  "meta": {
    "page": 1,
    "current_page": 1,
    "per_page": 100,
    "total": 20184,
    "last_page": 202,
    "synced_at": "2026-12-10T03:00:38Z",
    "stale": false,
    "full_sync_required": false,
    "checksum": "sha256:..."
  }
}"#,
                    notes: vec![
                        "per_page dibatasi maksimum 100 mengikuti batas SIM-ASN (O-03).",
                        "external_id adalah UUID stabil; employee_number (NIP) dan organization_* dapat bernilai null (O-04/O-08).",
                        "Jika cache melewati expires_at saat sistem sumber gangguan, meta.stale=true dikembalikan dengan HTTP 200 OK agar aplikasi konsumen tetap hidup.",
                        "Bila parameter updated_since dipakai pada sumber tanpa source_updated_at, meta.full_sync_required bernilai true.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/resources/{resource}/{external_id}",
                    scope: "<resource>:read",
                    summary: "Mengambil satu record kanonis berdasarkan external_id.",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: None,
                    response_example: r#"{
  "data": {
    "external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13",
    "employee_type": "pns",
    "full_name": "Asep Aang Rahmatullah",
    "synced_at": "2026-12-10T03:00:38Z"
  },
  "meta": {
    "resource": "employees",
    "integration": "sim-asn",
    "synced_at": "2026-12-10T03:00:38Z",
    "stale": false,
    "checksum": "sha256:..."
  }
}"#,
                    notes: vec!["Akses record dari integrasi yang tidak terlihat oleh aplikasi mengembalikan 404 Not Found."],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "webhooks",
            title: "6. Webhook Keluar/Masuk & Verifikasi HMAC",
            badge: "T15",
            description: "Langganan event keluar (sync.completed, sync.failed, integration.updated, integration.degraded, credential.expiring) dan endpoint penerima webhook masuk dari sistem eksternal bertanda tangan HMAC-SHA256.",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/webhooks",
                    scope: "webhooks:manage atau webhook:write (baca: webhook:read)",
                    summary: "Mendaftarkan atau memperbarui langganan webhook aplikasi dengan target_url HTTPS.",
                    headers: vec!["Authorization: Bearer <app_token>", "Content-Type: application/json"],
                    request_example: Some(
                        r#"{
  "event": "sync.completed",
  "target_url": "https://corpu.karawangkab.go.id/hooks/hub",
  "secret": "<rahasia_penandatangan_minimal_16_karakter>"
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "id": "01945000-0000-7000-8000-000000000301",
    "application_id": "01945000-0000-7000-8000-000000000001",
    "event": "sync.completed",
    "target_url": "https://corpu.karawangkab.go.id/hooks/hub",
    "active": true,
    "created_at": "2026-12-10T04:00:00Z"
  }
}"#,
                    notes: vec![
                        "Target URL divalidasi SSRF guard (menolak IP privat/loopback/metadata).",
                        "Pengiriman gagal (timeout, 5xx, 408, 429) dicoba ulang otomatis; error 4xx lain tidak di-retry.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/webhooks/inbound/{code}",
                    scope: "publik + X-Hub-Timestamp & X-Hub-Signature-256 (slot webhook_secret)",
                    summary: "Menerima event atau payload dorong dari sistem eksternal untuk integrasi {code} (HTTP 202 Accepted).",
                    headers: vec![
                        "Content-Type: application/json",
                        "X-Hub-Timestamp: <unix_epoch_seconds>",
                        "X-Hub-Signature-256: sha256=<hex_hmac_sha256>",
                    ],
                    request_example: Some(
                        r#"{
  "event": "employee.changed",
  "trigger_sync": true,
  "idempotency_key": "evt-20261210-001"
}"#,
                    ),
                    response_example: r#"{
  "data": {
    "accepted": true,
    "integration": "sim-asn",
    "event": "employee.changed",
    "records_upserted": 0,
    "records_failed": 0,
    "sync_job_id": "01945000-0000-7000-8000-000000000501"
  }
}"#,
                    notes: vec![
                        "Signature dihitung memakai HMAC-SHA256 atas \"{X-Hub-Timestamp}.{raw_body}\" dengan secret slot webhook_secret (mendukung masa transisi rotasi).",
                        "Timestamp wajib dalam rentang ±300 detik dari waktu server; jika gagal mengembalikan 401 invalid-signature.",
                    ],
                },
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "<target_url aplikasi konsumen>",
                    scope: "Keluar dari HUB ke Konsumen",
                    summary: "Format header & verifikasi tanda tangan HMAC-SHA256 pada payload webhook keluar.",
                    headers: vec![
                        "X-Hub-Event: sync.completed",
                        "X-Hub-Delivery: <uuid_delivery>",
                        "X-Hub-Timestamp: <unix_epoch_seconds>",
                        "X-Hub-Signature-256: sha256=<hex_hmac_sha256>",
                    ],
                    request_example: Some(
                        r#"// Verifikasi di aplikasi penerima:
signed_payload = "{X-Hub-Timestamp}.{raw_request_body}"
expected = "sha256=" + hex(HMAC_SHA256(webhook_secret, signed_payload))
assert constant_time_eq(header("X-Hub-Signature-256"), expected)"#,
                    ),
                    response_example: r#"{
  "event": "sync.completed",
  "occurred_at": "2026-12-10T03:00:38Z",
  "application": "corpu",
  "integration": "sim-asn",
  "sync_job_id": "01945000-0000-7000-8000-000000000200",
  "endpoint_code": "employees.list",
  "resource": "employees",
  "status": "succeeded"
}"#,
                    notes: vec![
                        "Tolak timestamp yang selisihnya lebih dari 300 detik untuk mencegah replay attack.",
                        "Daftar event resmi: sync.completed, sync.failed, integration.updated, integration.degraded, credential.expiring.",
                    ],
                },
            ],
        },
        DeveloperDomainDoc {
            key: "usage",
            title: "7. Laporan Usage Aplikasi",
            badge: "T16",
            description: "Ringkasan metrik pemakaian gateway, pekerjaan sinkronisasi, dan pengiriman webhook per periode bagi aplikasi pemanggil.",
            endpoints: vec![DeveloperEndpointDoc {
                method: "GET",
                path: "/api/v1/reports/usage",
                scope: "usage:read",
                summary: "Mengambil statistik pemakaian API & sync berdasarkan rentang tanggal from/to.",
                headers: vec!["Authorization: Bearer <app_token>"],
                request_example: Some(r#"GET /api/v1/reports/usage?from=2026-12-01&to=2026-12-10"#),
                response_example: r#"{
  "data": {
    "application_id": "01945000-0000-7000-8000-000000000001",
    "period": { "from": "2026-12-01T00:00:00Z", "to": "2026-12-10T00:00:00Z" },
    "api_requests": { "total": 14820, "succeeded": 14795, "failed": 25, "avg_duration_ms": 42.5 },
    "sync_jobs": {
      "total": 24, "succeeded": 23, "partial": 0, "failed": 1,
      "records_read": 20247, "records_created": 120, "records_updated": 45, "records_skipped": 20082, "records_failed": 0
    },
    "webhook_deliveries": { "total": 24, "delivered": 24, "pending": 0, "failed": 0 }
  }
}"#,
                notes: vec!["Data diisolasi otomatis pada application_id milik token Bearer pemanggil."],
            }],
        },
        DeveloperDomainDoc {
            key: "problem-details",
            title: "8. Format Error RFC 9457 (Problem Details)",
            badge: "Standar Error",
            description: "Seluruh error API v1 menggunakan struktur Problem Details konsisten dengan correlation_id yang dapat ditelusuri di portal Log Integrasi.",
            endpoints: vec![DeveloperEndpointDoc {
                method: "ALL",
                path: "/api/v1/*",
                scope: "semua endpoint",
                summary: "Struktur error standar untuk 400, 401, 403, 404, 409, 413, 429, dan 5xx.",
                headers: vec!["Content-Type: application/json", "Retry-After: <detik> (khusus 429)"],
                request_example: None,
                response_example: r#"{
  "type": "https://hub.bkpsdm.karawangkab.go.id/errors/scope-denied",
  "title": "Forbidden",
  "status": 403,
  "detail": "Token tidak memiliki scope integration:sync.",
  "correlation_id": "01945000-0000-7000-8000-000000000999"
}"#,
                notes: vec![
                    "409 conflict: header If-Match tidak cocok saat memperbarui integrasi.",
                    "413 payload-too-large: ukuran request body melebihi batas 10 MB.",
                    "429 rate-limited: melebihi batas request per menit aplikasi; patuhi header Retry-After.",
                ],
            }],
        },
        DeveloperDomainDoc {
            key: "v1-aliases",
            title: "9. Alias Kompatibilitas v1 (Cutover)",
            badge: "T20 · Deprecation",
            description: "Jalur warisan HUB PHP v1 tetap aktif selama masa transisi 14 hari dengan adapter v2 yang sama dan memancarkan header Deprecation, Sunset, serta Link rel=\"successor-version\".",
            endpoints: vec![
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/sim-asn/pegawai/{id}",
                    scope: "sim-asn:read atau employees:read",
                    summary: "Alias v1 untuk mengambil satu pegawai berdasarkan UUID SIM-ASN.",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: None,
                    response_example: r#"HTTP/1.1 200 OK
Deprecation: true
Sunset: Wed, 31 Mar 2027 23:59:59 GMT
Link: </api/v1/resources/employees/{external_id}>; rel="successor-version"

{
  "data": {
    "id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13",
    "nip": "197805211997111001",
    "nama": "Asep Aang Rahmatullah",
    "jenis": "pns"
  }
}"#,
                    notes: vec!["Gunakan /api/v1/resources/employees/{external_id} untuk integrasi baru."],
                },
                DeveloperEndpointDoc {
                    method: "GET",
                    path: "/api/v1/si-asn/pegawai/{nip}",
                    scope: "si-asn:read atau employees:read",
                    summary: "Alias v1 lookup pegawai SI-ASN BKN berdasarkan NIP (memancarkan header Deprecation).",
                    headers: vec!["Authorization: Bearer <app_token>"],
                    request_example: None,
                    response_example: r#"HTTP/1.1 200 OK
Deprecation: true
Link: </api/v1/resources/employees?integration=si-asn>; rel="successor-version""#,
                    notes: vec!["Memakai SiAsnAdapter dan audit middleware yang sama dengan jalur v2."],
                },
                DeveloperEndpointDoc {
                    method: "POST",
                    path: "/api/v1/tte/sign",
                    scope: "tte:sign",
                    summary: "Alias v1 untuk POST /api/v1/integrations/tte/sign.",
                    headers: vec!["Authorization: Bearer <app_token>", "Content-Type: application/json"],
                    request_example: Some(
                        r#"{
  "document_id": "sk-mutasi-2026-001",
  "nik": "3215010101800001",
  "passphrase": "<passphrase_penandatangan>"
}"#,
                    ),
                    response_example: r#"HTTP/1.1 200 OK
Deprecation: true
Link: </api/v1/integrations/tte/sign>; rel="successor-version"

{
  "data": {
    "status": "signed",
    "document_id": "sk-mutasi-2026-001"
  }
}"#,
                    notes: vec!["Passphrase penandatangan selalu disensor (redacted) dari integration_logs dan audit_events."],
                },
            ],
        },
    ]
}

/// `GET /developer` dan `GET /dokumen-api` — Developer Portal publik kontrak API `/api/v1`.
pub async fn index() -> Page {
    let domains = build_api_domains();
    inertia::render(
        "Developer/Index",
        props! {
            api_version => "v1",
            base_path => "/api/v1",
            domains => domains,
        },
    )
}
