# 04 — Spesifikasi Teknis BKPSDM HUB

**Versi** 1.1 · **Tanggal** 9 Desember 2026 · **Status** Draft untuk validasi

| | |
|---|---|
| Prasyarat | `00-keputusan-arsitektur.md`, `02-prd-bkpsdm-hub.md` |
| Sumber kebenaran perilaku | HUB PHP di `/home/bacink/DevApps/2026/hub` (dibaca langsung, bukan asumsi) |
| Contoh integrasi | SIM-ASN BKPSDM Karawang |
| Target | `laravel-rust` 0.3.0, PostgreSQL 18 |

Dokumen ini menjawab satu pertanyaan: **bagaimana HUB v2 dibangun, dan bagaimana HUB v1 dipindahkan ke sana
tanpa kehilangan perilaku yang sudah berjalan.**

Legenda: **[Terverifikasi]** = dibaca dari source/docs asli pada 9 Des 2026 · **[Perlu konfirmasi]** =
belum dapat dibuktikan dari artefak yang ada · **[Keputusan]** = pilihan desain yang harus disetujui.

**Revisi 1.0 → 1.1 (9 Des 2026).** Tujuh keputusan ditutup, ditambah ADR-014:

| ID | Keputusan | Dampak di dokumen |
|---|---|---|
| O-01 | Storage dipisah (ADR-011) | Bagian B, N.1 |
| O-02 | Kredensial `Encrypter` (ADR-010) | Bagian E |
| O-03 | `per_page` maksimum 100, tanpa rate limit | G.2, G.6, G.8, J.3 |
| O-04 | Fixture SIM-ASN nyata | Bagian G |
| O-06 | Portal SSO SIM-ASN (ADR-012) | D (`hub_admins`), N.3 |
| O-07 | Integrasi platform boleh diubah Admin Aplikasi (ADR-013) | H.3, T16 |
| O-08 | `jenis` = `pns`/`pppk`/`pppk_pw`; `politisi` difilter | G.6b, G.7 |
| ADR-014 | Login pengguna aplikasi lewat OAuth broker HUB | D (`oauth_*`), H.2b, T22 |

Bagian G memakai respons SIM-ASN nyata: `id` UUID, `nip` nullable, dataset campuran, `skpd`/`unit_kerja`
nullable, paginator Laravel.

---

## Bagian A — Inventaris HUB v1 (as-is)

### A.1 Apa yang benar-benar ada

| Kapabilitas | Status nyata | Bukti |
|---|---|---|
| Registri aplikasi + token app-to-app | **jalan** | `app/Application/*`, `tests/Feature/Application/*` |
| OAuth delegation ke SIM-ASN (login user) | **jalan** | `app/Identity/*`, `tests/Feature/Application/OAuthDelegationTest.php` |
| Gateway SIM-ASN (profil pegawai) | **jalan** | `SimAsnGatewayController`, `SimAsnDirectoryClient` |
| Gateway SI-ASN BKN (data utama pegawai) | **jalan** | `SiAsnGatewayController`, `SiAsnClient` |
| Gateway TTE (tanda tangan PDF) | **jalan** | `TteGatewayController`, `TteClient` |
| Registri integrasi + kredensial (CRUD portal) | **jalan** | `app/Integration/*`, `tests/Feature/Portal/IntegrationCrudTest.php` |
| Uji koneksi per integrasi | **jalan** | `ConnectionTesterRegistry` + 4 tester |
| Audit log gateway | **jalan** | `audit_logs`, middleware `audit.gateway` |
| Storage / CloudBox (folder, file, share, multipart) | **jalan di v1, dipisah di v2** | `app/Storage/*` — **keputusan 9 Des 2026: pisah** |
| Notification (email/SMS/in-app) | **dokumen saja** | `capabilities/notification.md`, tanpa kode |
| Document (versi, workflow) | **dokumen saja** | `capabilities/document.md`, tanpa kode |

### A.2 Struktur kode v1

Clean Architecture per kapabilitas: `app/{Capability}/{Application,Domain,Infrastructure,Presentation}`.
Kredensial integrasi dibaca dari tabel `integration_credentials` (kolom `value` **plaintext**), dengan
fallback ke `config()` yang bersumber dari `.env`.

### A.3 Utang teknis yang harus dibayar di v2

| # | Temuan v1 | Bukti | Dampak |
|---|---|---|---|
| 1 | `integration_credentials.value` plaintext | `2026_10_29_105426_create_integrations_tables.php` | rahasia bocor bila DB bocor |
| 2 | Fallback kredensial ke `.env` (`SIM_ASN_CLIENT_SECRET`, `SI_ASN_PASSWORD`, …) | `.env.example`, `SiAsnClient::config()` | melanggar ADR-005; dua sumber kebenaran |
| 3 | Tidak ada mapping field / resource kanonis | tidak ada tabel mapping | tiap konsumen menerima bentuk mentah SIM-ASN |
| 4 | Tidak ada mesin sinkronisasi, antrean, idempotensi | tidak ada `sync_jobs` | integrasi hanya proxy real-time |
| 5 | Tidak ada webhook | tidak ada tabel/route | konsumen harus polling |
| 6 | Tidak ada isolasi `application_id` pada integrasi | `integrations` tanpa `application_id` | semua aplikasi melihat semua integrasi |
| 7 | Tidak ada SSRF guard | `HttpConnectionTester` memanggil URL apa pun | admin dapat memindai jaringan internal |
| 8 | Audit hanya untuk gateway, bukan perubahan konfigurasi | `audit_logs` tanpa `changes` | tidak ada jejak siapa mengubah endpoint |
| 9 | MySQL | `ADR-005-database-mysql.md` | target v2 PostgreSQL 18 |
| 10 | Frontend Vue + custom `Portal/` | `resources/js/Pages/Portal/*` | target v2 Svelte + UI Kit |

**Kesimpulan Bagian A.** HUB v1 bukan prototipe kosong: ia sudah punya registri aplikasi, gateway nyata,
dan audit. Yang belum ada adalah **lapisan integrasi yang dapat dikonfigurasi** (mapping, sinkronisasi,
enkripsi, isolasi, webhook). Itulah inti pekerjaan v2.

---

## Bagian B — Rekonsiliasi lingkup v1 → v2

PRD `02-prd-bkpsdm-hub.md` menuliskan HUB sebagai *platform integrasi*. HUB v1 lebih luas: ia juga
*identity broker* dan *storage service*. Perbedaan ini harus diselesaikan sebelum coding.

### B.1 Keputusan lingkup — **final 9 Des 2026**

| Kapabilitas | Keputusan | Alasan |
|---|---|---|
| Registri aplikasi + token | **masuk inti** | sudah ada, dipakai semua gateway |
| Integrasi + adapter + kredensial + mapping + sync | **masuk inti** | ini yang diminta PRD |
| Gateway SIM-ASN / SI-ASN / TTE | **masuk inti** | TTE butuh kredensial eksternal; tepat di HUB |
| OAuth delegation ke SIM-ASN (login ASN) | **masuk inti** | ADR-001 v1: HUB tidak menyimpan password ASN |
| Audit | **masuk inti** | syarat kepatuhan |
| Storage / CloudBox | **dipisah dari HUB v2** | layanan berkas, bukan integrasi. Dikelola sebagai aplikasi/modul sendiri |
| Notification | **tunda** | belum ada kode; bukan penghalang Corpu |
| Document | **tunda** | tumpang tindih dengan Storage |

**Konsekuensi Storage dipisah.**

1. Skema Bagian D **tidak** memuat tabel `storage_*`. Tidak ada `storage_blobs`, `storage_files`,
   `storage_folders`, `storage_shares`, atau `storage_multipart_uploads` di HUB v2.
2. Endpoint `/api/v1/storage/*` **tidak** dibuat di HUB v2.
3. Corpu menyimpan berkas (bukti pembelajaran, sertifikat, dokumen HCDP) di object storage miliknya
   sendiri; HUB hanya menangani integrasi data, bukan bita berkas.
4. Migrasi v1 (Bagian N) **tidak** memindahkan tabel storage. Bila nanti dibutuhkan, ia menjadi proyek
   terpisah dengan skema dan API sendiri.
5. Kredensial S3/MinIO untuk aplikasi lain tidak pernah disimpan di HUB.

Bila keputusan ini berubah, perubahan bersifat aditif: tabel dan route storage ditambahkan sebagai modul
keempat tanpa menyentuh skema inti.

### B.2 Yang tidak berubah dari v1

1. HUB adalah **klien** SSO, bukan identity provider. Password ASN tidak pernah disimpan.
2. Aplikasi konsumen memakai `client_id`/`client_secret` dan token Bearer ber-scope.
3. Jalur gateway `/api/v1/{service}/...` dipertahankan (kompatibilitas).
4. Setiap panggilan gateway dicatat di audit.

### B.3 Yang berubah

| Aspek | v1 | v2 |
|---|---|---|
| Basis data | MySQL | PostgreSQL 18 |
| Bahasa | PHP 8 / Laravel | Rust / `laravel-rust` 0.3.0 |
| Frontend | Vue 3 | Svelte 5 + BKPSDM UI Kit |
| Kredensial | plaintext + fallback `.env` | terenkripsi, write-only, **tanpa** fallback `.env` |
| Integrasi | proxy real-time | adapter + mapping + sinkronisasi + webhook |
| Isolasi | global | per `application_id` |
| Konfigurasi integrasi | halaman khusus per sistem | dibangkitkan dari `config_schema` |

---

## Bagian C — Arsitektur target

### C.1 Permukaan API framework yang dipakai

Semua nama di bawah **[Terverifikasi]** dari `docs.rs/laravel-rust/0.3.0`.

| Kebutuhan | API |
|---|---|
| Bootstrap aplikasi | `Application::configure().with_routing(...).run()` |
| Routing | `Router::{get,post,put,patch,delete,prefix,group}`, `Params<T>` |
| Handler error | `laravel::Result<T>`, `abort`, `abort_unless`, `OrAbort` |
| Validasi input | `#[laravel::input]`, `request.parse::<T>()`, `validation` |
| Model | `#[model]`, typed `Column`, `Model::query().filter(...).get()` |
| Query builder | `db::table`, `db::query!`, `db::transaction` |
| Migrasi | `db::migrations!` (direktori), `db::schema` |
| Enkripsi | `crypt::Encrypter::new(key, Cipher::Aes256Gcm)`, `encrypt_string`/`decrypt_string` |
| HTTP keluar | `http::client::{get,post,request}`, `.token()`, `.json()`, `.retry(n, backoff)`, `.ensure_successful()` |
| Antrean | `#[derive(Queueable)]` + `#[job(tries, backoff, timeout)]` + `.dispatch()` |
| Penjadwalan | `schedule` (cron tunggal) |
| Inertia | `inertia` + `UiKitSharedProps` (pola starter UI Kit) |
| Observability | `opentelemetry`, `context`, `report` |

### C.2 Struktur crate

```
src/
├── main.rs                      # Application::configure()
├── routes/
│   ├── web.rs                   # portal Inertia
│   ├── api.rs                   # /api/v1
│   └── console.rs               # perintah artisan-like
├── http/
│   ├── middleware/
│   │   ├── handle_inertia_requests.rs   # dari starter UI Kit
│   │   ├── authenticate_application.rs
│   │   ├── require_scope.rs
│   │   ├── audit_gateway.rs
│   │   └── redact_secrets.rs
│   └── handlers/
│       ├── portal/              # Inertia: aplikasi, integrasi, kredensial, log
│       └── api/                 # token, oauth, integrations, sync-jobs, resources, webhook
├── models/                      # satu file per tabel + policy
├── actions/                     # use case lintas modul
├── jobs/                        # RunSyncJob, DeliverWebhook, RotateCredential
├── integrations/
│   ├── adapter.rs               # trait IntegrationAdapter + registry
│   ├── generic_rest.rs          # adapter generik berbasis config
│   └── custom/                  # sim_asn.rs, si_asn.rs, tte.rs
├── crypto/
│   ├── credential_box.rs        # enkripsi/dekripsi kredensial
│   └── key_ring.rs
├── security/
│   ├── ssrf.rs                  # validasi URL keluar
│   └── redaction.rs             # daftar field sensitif
└── sync/
    ├── engine.rs                # tarik → staging → map → terapkan
    └── my_number.rs             # Idempotency-Key
database/migrations/
```

### C.3 Batas modul

Modul `application`, `integration`, `sync`, `gateway`, `audit`, `identity` tidak saling membaca tabel
langsung. Semua lewat `actions/` atau domain event. Yang dilarang secara eksplisit: handler gateway
menyusun query ke tabel `credentials`; ia memanggil `crypto::credential_box`.

---

## Bagian D — Skema database

PostgreSQL 18. Nama snake_case, kunci `uuid` (v7) kecuali tabel log memakai `bigserial` untuk volume.

```sql
-- ============ Aplikasi & identitas mesin ============
CREATE TABLE applications (
    id              uuid PRIMARY KEY,
    code            text NOT NULL UNIQUE,          -- 'corpu', 'mutasi-rotasi'
    name            text NOT NULL,
    owner_unit      text NOT NULL,
    description     text,
    status          text NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active','suspended','archived')),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE application_credentials (
    id              uuid PRIMARY KEY,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    name            text NOT NULL,
    client_id       text NOT NULL UNIQUE,
    secret_hash     text NOT NULL,                 -- argon2id / bcrypt
    scopes          jsonb NOT NULL DEFAULT '[]',
    token_version   int  NOT NULL DEFAULT 1,
    expires_at      timestamptz,
    revoked_at      timestamptz,
    last_used_at    timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON application_credentials (application_id, revoked_at);

-- ============ Integrasi ============
CREATE TABLE adapters (
    key             text PRIMARY KEY,              -- 'generic_rest', 'sim_asn', 'si_asn', 'tte'
    name            text NOT NULL,
    kind            text NOT NULL CHECK (kind IN ('generic','custom')),
    version         text NOT NULL,
    config_schema   jsonb NOT NULL,                -- JSON Schema untuk form UI
    description     text
);

CREATE TABLE integrations (
    id              uuid PRIMARY KEY,
    application_id  uuid REFERENCES applications(id) ON DELETE RESTRICT, -- NULL = milik platform
    adapter_key     text NOT NULL REFERENCES adapters(key),
    code            text NOT NULL,                 -- 'sim-asn'
    name            text NOT NULL,
    category        text NOT NULL,                 -- 'identity','directory','signature','storage'
    base_url        text,
    auth_type       text NOT NULL
                    CHECK (auth_type IN ('none','api_key','bearer','basic','oauth2_cc')),
    status          text NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','testing','active','disabled')),
    timeout_ms      int NOT NULL DEFAULT 15000,
    retry_policy    jsonb NOT NULL DEFAULT '{"max":3,"backoff_ms":[1000,5000,30000]}',
    config          jsonb NOT NULL DEFAULT '{}',   -- non-rahasia saja
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (application_id, code)
);
CREATE INDEX ON integrations (application_id, status);

-- Rahasia. Tidak ada kolom plaintext.
CREATE TABLE credentials (
    id              uuid PRIMARY KEY,
    integration_id  uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    slot            text NOT NULL,                 -- 'client_secret','password','aes_key'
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

-- ============ Endpoint & mapping ============
CREATE TABLE integration_endpoints (
    id               uuid PRIMARY KEY,
    integration_id   uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    code             text NOT NULL,                -- 'employees.list'
    method           text NOT NULL DEFAULT 'GET',
    path             text NOT NULL,                -- '/api/pegawai'
    direction        text NOT NULL CHECK (direction IN ('inbound','outbound')),
    resource         text,                         -- 'employees'
    pagination       jsonb,                        -- {"style":"page","page_param":"page","per_page_param":"per_page"}
    request_schema   jsonb,
    response_schema  jsonb,
    UNIQUE (integration_id, code)
);

CREATE TABLE field_mappings (
    id               uuid PRIMARY KEY,
    endpoint_id      uuid NOT NULL REFERENCES integration_endpoints(id) ON DELETE CASCADE,
    source_path      text NOT NULL,                -- 'skpd.nama'
    target_path      text NOT NULL,                -- 'organization_name'
    transform        text,                         -- 'trim|upper|iso8601|decimal|lookup:<name>'
    is_required      boolean NOT NULL DEFAULT false,
    default_value    text
);

CREATE TABLE value_lookups (
    id               uuid PRIMARY KEY,
    integration_id   uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    name             text NOT NULL,                -- 'status_pegawai'
    mapping          jsonb NOT NULL,               -- {"PNS":"pns","PPPK":"pppk"}
    UNIQUE (integration_id, name)
);

-- ============ Sinkronisasi ============
CREATE TABLE sync_jobs (
    id              uuid PRIMARY KEY,
    integration_id  uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    endpoint_code   text NOT NULL,
    direction       text NOT NULL,
    status          text NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending','running','succeeded','partial','failed','cancelled')),
    priority        int NOT NULL DEFAULT 0,
    idempotency_key text,
    requested_by    uuid REFERENCES applications(id),
    params          jsonb NOT NULL DEFAULT '{}',
    attempt         int NOT NULL DEFAULT 0,
    counts          jsonb NOT NULL DEFAULT '{}',   -- {"read":0,"created":0,"updated":0,"skipped":0,"failed":0}
    cursor          jsonb,                         -- progres paginasi / updated_since
    started_at      timestamptz,
    finished_at     timestamptz,
    error_code      text,
    error_message   text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON sync_jobs (integration_id, created_at DESC);
CREATE UNIQUE INDEX sync_jobs_idempotency
    ON sync_jobs (integration_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

CREATE TABLE sync_job_items (
    id              bigserial PRIMARY KEY,
    sync_job_id     uuid NOT NULL REFERENCES sync_jobs(id) ON DELETE CASCADE,
    external_id     text NOT NULL,
    status          text NOT NULL CHECK (status IN ('created','updated','skipped','failed')),
    error_message   text
);
CREATE INDEX ON sync_job_items (sync_job_id, status);

-- Cache transit resource kanonis. BUKAN sistem pencatatan.
CREATE TABLE resource_records (
    id               uuid PRIMARY KEY,
    integration_id   uuid NOT NULL REFERENCES integrations(id) ON DELETE CASCADE,
    resource         text NOT NULL,
    external_id      text NOT NULL,
    payload          jsonb NOT NULL,
    checksum         text NOT NULL,
    source_updated_at timestamptz,
    synced_at        timestamptz NOT NULL DEFAULT now(),
    expires_at       timestamptz,
    UNIQUE (integration_id, resource, external_id)
);
CREATE INDEX ON resource_records (resource, external_id);
CREATE INDEX ON resource_records (integration_id, synced_at DESC);

-- ============ Webhook ============
CREATE TABLE webhook_subscriptions (
    id              uuid PRIMARY KEY,
    application_id  uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    event           text NOT NULL,
    target_url      text NOT NULL,
    secret_ciphertext bytea NOT NULL,
    active          boolean NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (application_id, event, target_url)
);

CREATE TABLE webhook_deliveries (
    id               uuid PRIMARY KEY,
    subscription_id  uuid NOT NULL REFERENCES webhook_subscriptions(id) ON DELETE CASCADE,
    event            text NOT NULL,
    payload          jsonb NOT NULL,
    attempts         int NOT NULL DEFAULT 0,
    response_code    int,
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending','delivered','failed')),
    next_attempt_at  timestamptz,
    delivered_at     timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON webhook_deliveries (status, next_attempt_at);

-- ============ Log & audit ============
CREATE TABLE integration_logs (
    id              bigserial PRIMARY KEY,
    application_id  uuid,
    integration_id  uuid,
    correlation_id  text,
    phase           text NOT NULL,                 -- 'request','response','token','mapping','apply'
    request_meta    jsonb,                         -- method, url (tanpa query rahasia), headers teredaksi
    response_meta   jsonb,                         -- status, durasi, ukuran
    duration_ms     int,
    status          text NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON integration_logs (application_id, created_at DESC);
CREATE INDEX ON integration_logs (integration_id, created_at DESC);

CREATE TABLE audit_events (
    id              bigserial PRIMARY KEY,
    actor_type      text NOT NULL,                 -- 'hub_admin','application','system'
    actor_id        text,
    action          text NOT NULL,                 -- 'integration.updated'
    target_type     text NOT NULL,
    target_id       text NOT NULL,
    changes         jsonb,                         -- {"field":{"from":...,"to":...}} teredaksi
    ip              inet,
    correlation_id  text,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON audit_events (target_type, target_id, created_at DESC);
CREATE INDEX ON audit_events (actor_type, actor_id, created_at DESC);

-- ============ Admin portal (ADR-012) ============
-- Identitas datang dari SSO SIM-ASN; hanya akun break-glass yang punya password.
CREATE TABLE hub_admins (
    id              uuid PRIMARY KEY,
    sim_asn_user_id text UNIQUE,                    -- NULL hanya untuk break-glass
    email           text,
    display_name    text NOT NULL,
    role            text NOT NULL
                    CHECK (role IN ('hub_admin','hub_operator','hub_auditor')),
    status          text NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active','suspended')),
    password_hash   text,                           -- NULL untuk akun SSO
    is_break_glass  boolean NOT NULL DEFAULT false,
    last_login_at   timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (
        (is_break_glass AND sim_asn_user_id IS NULL AND password_hash IS NOT NULL)
        OR (NOT is_break_glass AND sim_asn_user_id IS NOT NULL AND password_hash IS NULL)
    )
);
CREATE INDEX ON hub_admins (role, status);

-- ============ Identity broker untuk login pengguna aplikasi (ADR-014) ============
-- HUB hanya membuktikan identitas; role/otorisasi tetap milik aplikasi konsumen.
CREATE TABLE oauth_users (
    id                  uuid PRIMARY KEY,
    sim_asn_user_id     text NOT NULL UNIQUE,
    email               text,
    given_name          text,
    family_name         text,
    display_name        text NOT NULL,
    employee_external_id text,                  -- UUID pegawai; NULL bila tidak ada relasi
    status              text NOT NULL DEFAULT 'active'
                        CHECK (status IN ('active','suspended')),
    last_login_at       timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON oauth_users (employee_external_id);

CREATE TABLE oauth_authorization_codes (
    id                    uuid PRIMARY KEY,
    application_id        uuid NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    user_id               uuid NOT NULL REFERENCES oauth_users(id) ON DELETE CASCADE,
    code_hash             text NOT NULL UNIQUE,
    redirect_uri          text NOT NULL,
    scopes                text[] NOT NULL DEFAULT '{}',
    code_challenge        text,
    code_challenge_method text CHECK (code_challenge_method IN ('S256','plain')),
    expires_at            timestamptz NOT NULL,
    used_at               timestamptz,
    created_at            timestamptz NOT NULL DEFAULT now(),
    CHECK ((code_challenge IS NULL) = (code_challenge_method IS NULL))
);
CREATE INDEX ON oauth_authorization_codes (application_id, expires_at);

CREATE TABLE oauth_refresh_tokens (
    id          bigserial PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES oauth_users(id) ON DELETE CASCADE,
    token_hash  text NOT NULL UNIQUE,
    expires_at  timestamptz NOT NULL,
    revoked_at  timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON oauth_refresh_tokens (user_id, expires_at);
```

### D.1 Catatan skema

1. Tidak ada kolom rahasia di `integrations.config`. Rahasia hanya di `credentials.ciphertext`.
2. `integrations.application_id NULL` berarti milik platform (SIM-ASN, SOTK, TTE dipakai banyak aplikasi).
3. `resource_records` diberi `expires_at`; pembacaan yang lewat masa berlaku mengembalikan `stale: true`,
   bukan error. Ini yang membuat Corpu tetap hidup saat HUB/SIM-ASN mati.
4. `sync_jobs.idempotency_key` unik parsial per integrasi.
5. `audit_events` tanpa FK ke entitas: audit tidak boleh hilang saat entitas dihapus.

---

## Bagian E — Kripto kredensial

### E.1 Rancangan

```
APP_KEY (env, 32 byte)  ──┐
APP_PREVIOUS_KEYS (env) ──┤ key ring
                          ▼
              crypt::Encrypter(Cipher::Aes256Gcm)
                          │
                          ▼
        credentials.ciphertext (bytea) + key_version
```

- Algoritma: **AES-256-GCM** (`Cipher::Aes256Gcm`) **[Terverifikasi]**.
- `key_version` = 8 karakter hex pertama dari `SHA-256(kunci)`. Dipakai untuk audit rotasi, bukan rahasia.
- Rotasi: `APP_PREVIOUS_KEYS` diisi kunci lama; dekripsi mencoba kunci sekarang lalu kunci sebelumnya
  **[Terverifikasi]** dari dokumentasi `crypt`. Perintah `credentials:reencrypt` menulis ulang baris dengan
  kunci aktif, lalu kunci lama boleh dibuang.
- Dekripsi hanya di memori, hanya selama panggilan adapter. Tidak ada cache ke disk.

### E.2 Keputusan: `Encrypter` langsung, tanpa DEK per baris — **final 9 Des 2026**

PRD §9 menuliskan KEK → DEK per kredensial. Implementasi konkretnya akan menjadi kripto kustom yang harus
diuji sendiri. `Encrypter` framework sudah menyediakan AES-256-GCM + key ring, dengan properti keamanan
yang sama (nonce acak per enkripsi, autentikasi tag, rotasi kunci).

**ADR-010 (diterima):** gunakan `crypt::Encrypter` dengan `Cipher::Aes256Gcm` sebagai mekanisme tunggal.
Tidak ada `dek_wrapped`, tidak ada kripto kustom di luar pemanggilan `seal`/`open`.

Yang tetap wajib dibuktikan dengan uji:

1. Dua enkripsi nilai yang sama menghasilkan ciphertext berbeda (nonce acak).
2. Ciphertext yang diubah satu bit gagal didekripsi (tag GCM).
3. Dekripsi memakai kunci lama berhasil selama kunci itu masih ada di `APP_PREVIOUS_KEYS`.
4. `key_version` berubah setelah `credentials:reencrypt`.

### E.3 Kontrak API kripto (Rust)

```rust
pub struct CredentialBox { enc: crypt::Encrypter }

impl CredentialBox {
    /// Enkripsi nilai rahasia. Tidak pernah menulis plaintext ke log.
    pub fn seal(&self, plaintext: &str) -> Result<Sealed, CryptError>;

    /// Dekripsi. Hanya dipanggil di dalam adapter, tidak pernah dari handler HTTP.
    pub fn open(&self, sealed: &Sealed) -> Result<String, CryptError>;
}

pub struct Sealed { pub ciphertext: Vec<u8>, pub key_version: String }
```

### E.4 Aturan yang diuji otomatis

1. Tidak ada route yang mengembalikan `open()` hasil.
2. Serialisasi `Credential` ke JSON hanya memuat `slot`, `status`, `key_version`, `rotated_at`, `last_used_at`.
3. Logger menolak field dengan nama pada daftar merah: `client_secret`, `password`, `passphrase`,
   `aes_key`, `token`, `access_token`, `refresh_token`, `authorization`, `api_key`, `secret`.
4. Pemindaian CI: `grep` pola rahasia pada respons snapshot dan bundle `public/build`.

---

## Bagian F — Adapter SPI dan adapter generik

### F.1 Trait

```rust
pub struct AdapterContext {
    pub integration: Integration,      // config non-rahasia
    pub secrets: SecretBag,            // hasil open(), hanya di memori
    pub endpoint: IntegrationEndpoint,
    pub params: serde_json::Value,
    pub pagination: Option<Cursor>,
    pub http: http::client::Client,
}

pub struct AdapterOutput {
    pub records: Vec<RawRecord>,       // bentuk sumber, belum dipetakan
    pub next_cursor: Option<Cursor>,
    pub exhausted: bool,
}

#[async_trait]
pub trait IntegrationAdapter: Send + Sync {
    fn key(&self) -> &'static str;
    async fn test(&self, ctx: &AdapterContext) -> ConnectionTest;
    async fn fetch(&self, ctx: AdapterContext) -> Result<AdapterOutput, AdapterError>;
    async fn push(&self, ctx: AdapterContext, records: Vec<CanonicalRecord>) -> Result<PushResult, AdapterError>;
}
```

Registry memetakan `adapters.key` → implementasi. Adapter `custom` didaftarkan saat boot; adapter
`generic_rest` satu implementasi yang membaca `config` + `auth_type`.

> Catatan dependensi: `async_trait` dipakai agar `IntegrationAdapter` aman sebagai `dyn` di registry.
> Alternatifnya `enum Dispatch`, tetapi menambah varian setiap kali ada adapter baru — bertentangan dengan
> tujuan "integrasi baru tanpa perubahan kode domain".

### F.2 `generic_rest`

| `auth_type` | Perilaku |
|---|---|
| `none` | tanpa header auth |
| `api_key` | secret dikirim ke header atau query, posisi dari `config.api_key_in` |
| `bearer` | `Authorization: Bearer <secret>` |
| `basic` | `Authorization: Basic base64(user:pass)` |
| `oauth2_cc` | `POST {token_url}` `grant_type=client_credentials`; cache token sampai `expires_in - 60s` |

Paginasi didukung untuk tiga gaya: `page`, `offset`, `cursor`. Gaya dinyatakan di
`integration_endpoints.pagination`, bukan di kode.

### F.3 Anti-pola yang dilarang

- `if integration.code == "sim-asn"` di dalam handler. Perbedaan perilaku harus lewat adapter.
- Halaman form khusus per sistem. Form dibangkitkan dari `adapters.config_schema`.
- Menambah integrasi REST baru dengan mengubah kode domain.

---

## Bagian G — Contoh integrasi SIM-ASN (end-to-end)

Ini contoh kerja lengkap. Semua fakta berasal dari paket `sim-asn-php-client` di HUB v1 dan respons nyata
9 Des 2026 **[Terverifikasi]**. Tidak ada lagi item **[Perlu konfirmasi]** di bagian ini; batas teknis yang
tersisa sudah diputuskan (O-03).

### G.1 Fakta koneksi

| Item | Nilai | Sumber |
|---|---|---|
| Base URL default | `https://api.sim-asn.bkpsdm.karawangkab.go.id` | `src/config.php` |
| Token endpoint | `POST /oauth/token` | `Request/Oauth/AppToken.php` |
| Grant type | `client_credentials` | idem |
| Body token | `{grant_type, client_id, client_secret, scope}` JSON | idem |
| Scope app | config `app_scope`, default `*` | `src/config.php` |
| Header API | `Authorization: Bearer <token>` | `Request/Base.php` |
| Daftar pegawai | `GET /api/pegawai` | `Request/Pegawai/Listing.php` |
| Detail pegawai | `GET /api/pegawai/{id}` | `Request/Pegawai/Detail.php` |
| SKPD | `GET /api/skpd/{id}` | `Request/Skpd/Detail.php` |
| Unit kerja | `GET /api/skpd/{id}/unit_kerja/{unitId}` | `Request/UnitKerja/Detail.php` |
| User | `GET /api/user`, `GET /api/user/{id}` | `Request/User/*.php` |
| Riwayat (diklat, jabatan, golongan, SKP, sertifikasi, …) | `GET /api/pegawai/{id}/riwayat_*` | `Request/Pegawai/Riwayat*.php` |
| Bentuk ID pegawai | UUID string, bukan integer dan bukan NIP | respons nyata 9 Des 2026 |
| Paginasi `/api/pegawai` | Laravel paginator: `?page=N&per_page=M` | respons nyata 9 Des 2026 |
| Bentuk respons | objek paginator (`data`, `current_page`, `last_page`, `total`, …) | idem |
| Jumlah record | `total: 20247` pada saat pengambilan sampel | idem |
| `per_page` maksimum | **100** (keputusan 9 Des 2026) | sampel memakai 3; jangan melebihi 100 |
| Rate limit | **tidak ada** (keputusan 9 Des 2026) | tetap pasang backoff defensif di adapter |

### G.2 Langkah A — daftarkan adapter

```
adapters
  key            = 'sim_asn'
  kind           = 'custom'
  version        = '1.0'
  config_schema  = lihat G.3
```

### G.3 `config_schema` (JSON Schema, disimpan di DB)

```json
{
  "type": "object",
  "required": ["base_url", "token_path", "scope"],
  "properties": {
    "base_url":    { "type": "string", "format": "uri", "title": "Base URL" },
    "token_path":  { "type": "string", "default": "/oauth/token" },
    "scope":       { "type": "string", "default": "*" },
    "timeout_ms":  { "type": "integer", "default": 15000, "minimum": 1000 },
    "page_size":   { "type": "integer", "default": 100, "maximum": 100 },
    "detail_enrichment": { "type": "boolean", "default": false }
  }
}
```

Rahasia **tidak** ada di schema ini. `client_id` disimpan di `integrations.config` (bukan rahasia);
`client_secret` disimpan di `credentials` (rahasia).

### G.4 Langkah B — isi konfigurasi integrasi

```json
// integrations
{
  "code": "sim-asn",
  "name": "SIM-ASN BKPSDM Karawang",
  "category": "directory",
  "adapter_key": "sim_asn",
  "base_url": "https://api.sim-asn.bkpsdm.karawangkab.go.id",
  "auth_type": "oauth2_cc",
  "status": "draft",
  "timeout_ms": 15000,
  "config": {
    "client_id": "hub-<generated>",
    "token_path": "/oauth/token",
    "scope": "*",
    "page_size": 100
  }
}
```

```json
// credentials (write-only, terenkripsi)
{ "slot": "client_secret", "status": "active" }
```

Tidak ada `SIM_ASN_CLIENT_SECRET` di `.env`. Tidak ada fallback ke `config()`. Bila kredensial tidak ada,
integrasi berstatus `draft` dan tidak dapat diaktifkan.

### G.5 Langkah C — uji koneksi 4 tahap

| Tahap | Yang dilakukan | Gagal bila |
|---|---|---|
| 1 DNS | resolve `base_url` | host tidak ditemukan |
| 2 TLS | handshake + validasi sertifikat | sertifikat tidak valid |
| 3 Auth | `POST /oauth/token` dengan secret terdekripsi | non-2xx / tanpa `access_token` |
| 4 Sample | `GET /api/pegawai` `per_page=1` | non-2xx |

Hasil disimpan sebagai `integrations.status` dan log terpisah per tahap. Status hanya menjadi `active`
bila keempat tahap lulus.

Contoh hasil di UI:

```
✓ DNS        api.sim-asn.bkpsdm.karawangkab.go.id → 103.x.x.x     12 ms
✓ TLS        TLS 1.3, sertifikat valid s.d. 2027-03-01           48 ms
✓ Autentikasi token diterima, berlaku 3600 detik                 310 ms
✓ Contoh     200 OK, 1 record                                    220 ms
```

### G.6 Langkah D — endpoint dan mapping (dari respons nyata)

Sampel respons diambil 9 Des 2026 (`GET /api/pegawai`, `per_page=3`). Bentuknya **Laravel paginator**,
bukan array telanjang:

```json
{
  "current_page": 1,
  "data": [ { "id": "934cf6d8-…", "nama": "…", "nip": null, "skpd": null, "unit_kerja": null } ],
  "first_page_url": "/?page=1",
  "from": 1,
  "last_page": 6749,
  "last_page_url": "/?page=6749",
  "links": [ … ],
  "next_page_url": "/?page=2",
  "path": "/",
  "per_page": 3,
  "prev_page_url": null,
  "to": 3,
  "total": 20247
}
```

Konsekuensi untuk adapter: pembacaan berhenti ketika `current_page >= last_page`, bukan ketika `data`
kosong. `total` dipakai untuk laporan progres, `last_page` untuk batas loop.

```json
// integration_endpoints
{
  "code": "employees.list",
  "method": "GET",
  "path": "/api/pegawai",
  "direction": "inbound",
  "resource": "employees",
  "pagination": {
    "style": "page",
    "page_param": "page",
    "per_page_param": "per_page",
    "size": 100,
    "last_page_path": "last_page",
    "total_path": "total",
    "data_path": "data"
  }
}
```

```json
// field_mappings — semuanya terverifikasi dari sampel
[
  { "source_path": "id",                 "target_path": "external_id",              "is_required": true },
  { "source_path": "jenis",              "target_path": "employee_type",            "is_required": true },
  { "source_path": "nip",                "target_path": "employee_number" },
  { "source_path": "nip_lama",           "target_path": "legacy_employee_number" },
  { "source_path": "pns_id",             "target_path": "national_employee_id" },
  { "source_path": "nama",               "target_path": "full_name",                "is_required": true },
  { "source_path": "nama_lengkap",       "target_path": "full_name_with_titles" },
  { "source_path": "gelar_depan",        "target_path": "title_prefix" },
  { "source_path": "gelar_belakang",     "target_path": "title_suffix" },
  { "source_path": "jenis_kelamin",      "target_path": "gender" },
  { "source_path": "tempat_lahir",       "target_path": "birth_place" },
  { "source_path": "tanggal_lahir",      "target_path": "birth_date",               "transform": "iso8601_date" },
  { "source_path": "agama",              "target_path": "religion" },
  { "source_path": "status",             "target_path": "employment_status" },
  { "source_path": "tanggal_mulai_bekerja", "target_path": "started_at",            "transform": "iso8601_date" },
  { "source_path": "tanggal_selesai_bekerja", "target_path": "ended_at",            "transform": "iso8601_date" },
  { "source_path": "tanggal_pensiun.tanggal_pensiun", "target_path": "retirement_date", "transform": "iso8601_date" },
  { "source_path": "masa_kerja",         "target_path": "years_of_service" },
  { "source_path": "skpd.id",            "target_path": "organization_external_id" },
  { "source_path": "skpd.nama",          "target_path": "organization_name" },
  { "source_path": "skpd.singkatan",     "target_path": "organization_short_name" },
  { "source_path": "skpd.jenis",         "target_path": "organization_type" },
  { "source_path": "unit_kerja.id",      "target_path": "unit_external_id" },
  { "source_path": "unit_kerja.nama",    "target_path": "unit_name" },
  { "source_path": "custom_fields",      "target_path": "custom_fields" }
]
```

Field yang **tidak** dipetakan ke kanonis danalasannya:

| Field sumber | Alasan |
|---|---|
| `photo`, `video_url` | URL media pribadi; Corpu mengambil sendiri bila perlu, bukan lewat cache HUB |
| `links`, `*_page_url`, `path` | bagian paginator, bukan data |
| `skpd.logo` | URL media, bukan atribut organisasi |
| `skpd.bkn_unor.*` | snapshot BKN; hanya `id`/`nama`/`singkatan` yang stabil |
| `usia`, `jumlah_pasangan`, `jumlah_anak` | turunan; dihitung di sisi konsumen bila perlu |
| `panggilan` | bukan atribut resmi |
| `agama`, `status_pernikahan` | data pribadi; hanya disimpan bila ada dasar kebutuhan |

### G.6b Tiga temuan yang mengubah desain

Sampel nyata membantah tiga asumsi yang ada di PRD dan ADR.

**1. `nip` nullable.** Record `jenis: "politisi"` memiliki `nip: null`. Karena itu **NIP tidak boleh
menjadi kunci identitas**. Kunci kanonis adalah `external_id` (`id` UUID dari SIM-ASN).
`employee_number` hanya atribut opsional.

**2. Dataset bercampur ASN dan non-ASN.** Nilai `jenis` yang sah — **keputusan 9 Des 2026** — adalah
`pns`, `pppk`, dan `pppk_pw`. Sampel nyata juga memuat `politisi` (anggota dewan, bukan ASN); nilai itu
**disimpan di HUB tetapi difilter keluar dari Corpu**. Aturan konsumsi:

```
employees WHERE employee_type IN ('pns','pppk','pppk_pw') AND employment_status = 'active'
```

HUB menyediakan filter `?employee_type=` pada `/api/v1/resources/employees`; Corpu wajib mengirim
filter tersebut, bukan menyaring sendiri di memori.

**3. `skpd` dan `unit_kerja` nullable.** Pegawai politisi tidak punya SKPD. Corpu tidak boleh
mengasumsikan setiap pegawai punya organisasi. Relasi `organization_external_id` harus opsional, dan UI
menampilkan "Belum terhubung ke OPD", bukan halaman error.

**Dampak ke ADR-009 dan PRD Corpu:** identitas pegawai di Corpu memakai `external_id` sebagai kunci
idempoten, `employee_number` sebagai atribut yang dapat kosong, dan `employee_type` sebagai filter wajib.
Ini perlu ditambahkan ke PRD Corpu sebelum Fase 1 dimulai.

### G.7 Langkah E — bentuk data kanonis

```json
{
  "resource": "employees",
  "external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13",
  "checksum": "sha256:…",
  "payload": {
    "employee_type": "pns",
    "employee_number": "197805211997111001",
    "legacy_employee_number": "010260857",
    "national_employee_id": "A8ACA7830FA43912E040640A040269BB",
    "full_name": "Asep Aang Rahmatullah",
    "full_name_with_titles": "H. Asep Aang Rahmatullah, S.ST.P., M.P.",
    "title_prefix": "H.",
    "title_suffix": "S.ST.P., M.P.",
    "gender": "laki_laki",
    "birth_place": "Karawang",
    "birth_date": "1978-05-21",
    "religion": "islam",
    "employment_status": "active",
    "started_at": "1997-11-01",
    "ended_at": null,
    "retirement_date": "2038-06-01",
    "years_of_service": 29,
    "organization_external_id": 1,
    "organization_name": "Sekretariat Daerah",
    "organization_short_name": "SETDA",
    "organization_type": "sekretariat",
    "unit_external_id": null,
    "unit_name": null,
    "custom_fields": [
      { "id": "wajib_lhk", "label": "Wajib LHK", "value": "lhkpn" }
    ]
  }
}
```

Contoh record tanpa NIP dan tanpa OPD (harus tetap valid):

```json
{
  "resource": "employees",
  "external_id": "934cf6d8-e244-4e17-9555-f67a4dbd64f7",
  "payload": {
    "employee_type": "politisi",
    "employee_number": null,
    "full_name": "Aep Syaepuloh",
    "employment_status": "active",
    "organization_external_id": null,
    "organization_name": null,
    "unit_external_id": null
  }
}
```

**Validasi wajib:** `external_id` dan `full_name` tidak boleh kosong. `employee_number` **boleh** kosong.
Kesalahan umum yang harus dicegah: menandai `employee_number` sebagai `is_required: true` — itu akan
membuat seluruh halaman gagal karena satu record politisi.

### G.7b Fixture pengujian

Simpan sampel di atas (NIP dan `pns_id` disamarkan) sebagai:

```
tests/fixtures/sim_asn/pegawai_page_1.json     # 3 record: politisi, politisi, pns
tests/fixtures/sim_asn/pegawai_page_last.json  # current_page == last_page
tests/fixtures/sim_asn/token_ok.json
tests/fixtures/sim_asn/token_invalid.json
```

Uji wajib yang diturunkan dari fixture:

1. Record `nip: null` tetap masuk, tidak dibuang.
2. `tanggal_pensiun: null` dan `tanggal_pensiun: {…}` sama-sama valid.
3. `skpd: null` tidak menyebabkan panic atau error mapping.
4. `custom_fields: null` menjadi `[]`, bukan error.
5. Paginasi berhenti di `current_page == last_page`, bukan di `data` kosong.
6. `total` 20247 dilaporkan di `counts.read` setelah seluruh halaman selesai.

Aturan: nama field kanonis Inggris `snake_case`; nilai enumerasi dipetakan lewat `value_lookups`, tidak
diterjemahkan di kode.

### G.8 Langkah F — sinkronisasi

Pemicu:

```
Corpu  → POST /api/v1/integrations/sim-asn/sync
         Idempotency-Key: 7f3c…
         { "endpoint": "employees.list", "params": { "updated_since": "2026-12-01T00:00:00Z" } }

HUB    → 202 { "job_id": "…", "status": "pending" }
```

Alur worker:

```
1. ambil job, tandai running
2. buka kredensial (client_secret)
3. POST /oauth/token → access_token (cache per integrasi, TTL dari expires_in)
4. loop halaman:
     GET /api/pegawai?page=n&per_page=100
     → mapping → validasi wajib → hitung checksum
     → upsert resource_records (integration_id, resource, external_id)
     → catat counts.read / created / updated / skipped
     → simpan cursor (nomor halaman) agar job dapat dilanjutkan
5. bila semua halaman selesai: status succeeded
6. bila ada baris gagal validasi: status partial + daftar di sync_job_items
7. kirim webhook sync.completed / sync.failed
```

Sifat yang wajib:

| Sifat | Cara |
|---|---|
| Idempoten | kunci `(integration_id, resource, external_id)`; upsert, bukan insert |
| Dapat dilanjutkan | `sync_jobs.cursor` disimpan tiap halaman |
| Aman diulang | menjalankan ulang job `failed` tidak menduplikasi baris |
| Terbatas | `per_page` maksimum **100** (batas SIM-ASN); batas waktu job dari `timeout_ms` |
| Terlihat | setiap transisi menulis `integration_logs` dengan `correlation_id` |

### G.9 Langkah G — konsumsi oleh Corpu

```
GET /api/v1/resources/employees?updated_since=2026-12-01T00:00:00Z&page=1&per_page=100
Authorization: Bearer <token Corpu>
```

```json
{
  "data": [
    {
      "external_id": "1987654321",
      "employee_number": "198001012005011001",
      "full_name": "Budi Santoso",
      "organization_external_id": "1.01.02",
      "organization_name": "BKPSDM",
      "unit_external_id": "1.01.02.03",
      "position_name": "Analis SDM Aparatur",
      "employment_status": "pns",
      "synced_at": "2026-12-09T03:00:00Z"
    }
  ],
  "meta": {
    "page": 1,
    "per_page": 100,
    "total": 20184,
    "synced_at": "2026-12-09T03:00:00Z",
    "stale": false,
    "checksum": "sha256:…"
  }
}
```

Bila `resource_records.expires_at` terlewati, `stale: true` dan `synced_at` berisi waktu terakhir.
Corpu **tidak** gagal karena ini.

### G.10 Kompatibilitas jalur v1

Jalur lama tetap hidup minimal satu siklus rilis:

| Lama | Baru | Status |
|---|---|---|
| `GET /api/v1/sim-asn/pegawai/{id}` | `GET /api/v1/resources/employees/{external_id}` | alias, `Deprecation` header |
| `GET /api/v1/si-asn/pegawai/{nip}` | integrasi `si_asn` + resource `employees` | alias |
| `POST /api/v1/tte/sign` | `POST /api/v1/integrations/tte/sign` | alias |

Alias memakai adapter yang sama; tidak ada jalur kode kedua.

---

## Bagian H — Kontrak API konsumen

### H.1 Autentikasi

```
POST /api/v1/apps/token
{ "grant_type": "client_credentials", "client_id": "…", "client_secret": "…" }

200 {
  "data": {
    "access_token": "<jwt>",
    "token_type": "Bearer",
    "expires_in": 3600,
    "scope": "sim-asn:read integration:sync"
  }
}
```

JWT memuat `typ=app`, `sub=client_id`, `scope`, `token_version`. Pencabutan menaikkan `token_version`
sehingga token lama langsung tidak valid (target < 60 detik).

### H.2 Endpoint

| Metode | Path | Scope | Keterangan |
|---|---|---|---|
| POST | `/api/v1/apps/token` | – | tukar kredensial → token |
| GET | `/api/v1/apps/me` | – | identitas + scope |
| GET | `/api/v1/integrations` | `integration:read` | hanya milik aplikasi pemanggil |
| GET | `/api/v1/integrations/{code}` | `integration:read` | detail + kesehatan |
| POST | `/api/v1/integrations/{code}/test` | `integration:test` | uji 4 tahap |
| POST | `/api/v1/integrations/{code}/sync` | `integration:sync` | 202 + `job_id` |
| GET | `/api/v1/sync-jobs` | `sync:read` | filter status/integrasi |
| GET | `/api/v1/sync-jobs/{id}` | `sync:read` | status + counts |
| GET | `/api/v1/resources/{resource}` | `<resource>:read` | data kanonis (paginasi + `employee_type` filter) |
| GET | `/api/v1/resources/{resource}/{external_id}` | `<resource>:read` | satu record kanonis |
| GET | `/api/v1/health` | – | liveness |

### H.2b Login pengguna aplikasi (OAuth broker, ADR-014)

Empat endpoint identitas dipertahankan dari v1 dengan perilaku yang sama:

| Metode | Path | Middleware | Keterangan |
|---|---|---|---|
| GET | `/api/v1/oauth/authorize` | `web` | `client_id`, `redirect_uri` terdaftar, `response_type=code`, `state` wajib |
| GET | `/api/v1/auth/callback` | `web` | callback SIM-ASN → `oauth_users` → redirect ke aplikasi dengan `code` + `state` |
| POST | `/api/v1/oauth/token` | throttle aplikasi | tukar `code` + `client_secret` (+ `code_verifier`) → token identitas |
| GET | `/api/v1/users/me` | `identity.jwt` | profil pemegang token |

```
Corpu browser → GET /api/v1/oauth/authorize?client_id=corpu&response_type=code
                &redirect_uri=https://corpu…/auth/callback&state=…&scope=…&code_challenge=…
HUB          → 302 SIM-ASN /oauth/authorize
SIM-ASN      → login → HUB /api/v1/auth/callback
HUB          → 302 https://corpu…/auth/callback?code=<code HUB>&state=…
Corpu server → POST /api/v1/oauth/token {client_id, client_secret, code, redirect_uri, code_verifier}
HUB          → { data: { access_token, token_type: "Bearer", expires_in: 900, scope } }
Corpu server → GET /api/v1/users/me (Bearer) → buat sesi lokal
```

Aturan implementasi:

1. `code_hash` = `sha256(code)`; kode sekali pakai (`used_at`) dan berumur pendek (≤ 5 menit).
2. Constraint `oauth_authorization_codes` menolak `code_challenge_method` tanpa `code_challenge`; PKCE
   diverifikasi `S256` (fallback `plain` hanya untuk kompatibilitas v1, jangan dipakai klien baru).
3. `redirect_uri` pada exchange harus identik dengan yang dipakai saat authorize; bila tidak → tolak.
4. Token identitas TTL **900 detik**; jangan menyamakan dengan token aplikasi 3600 detik.
5. `oauth_users` dibuat otomatis pada login pertama dari profil SIM-ASN (`sim_asn_user_id` unik).
6. `users/me` hanya mengembalikan identitas: `id`, `sim_asn_user_id`, `email`, `given_name`,
   `family_name`, `full_name`, `employee_external_id` (boleh `null`). **Tidak** ada role atau scope
   aplikasi di respons.
7. `id` adalah kunci pemetaan yang stabil bagi aplikasi konsumen; jangan memakai email sebagai kunci.
8. Semua kegagalan authorize dikembalikan ke `redirect_uri` bila terdaftar, selain itu `400` JSON.

### H.3 Isolasi dan kepemilikan integrasi

Setiap query pada entitas milik aplikasi difilter `application_id`. ID milik aplikasi lain → **404**,
bukan 403.

**Keputusan 9 Des 2026 (O-07).** Integrasi milik platform (`application_id IS NULL`, mis. SIM-ASN, SOTK,
TTE) **boleh diubah** oleh Admin Aplikasi yang memiliki scope `integration:write`. Syaratnya:

1. Setiap perubahan tetap dicatat di `audit_events` dengan `actor_type='application'` dan `actor_id`
   aplikasi pemanggil — perubahan oleh satu aplikasi terlihat oleh aplikasi lain.
2. Penghapusan integrasi platform **tidak diizinkan** lewat API aplikasi; hanya HUB Admin.
3. Perubahan kredensial tetap write-only dan memerlukan `credential:write`; nilai lama tidak pernah
   dikembalikan.
4. Perubahan memakai optimistic concurrency (`If-Match: <updated_at>`); konflik → `409`, bukan
   menimpa diam-diam.
5. Webhook `integration.updated` dikirim ke seluruh aplikasi yang memakai integrasi tersebut.

### H.4 Format error

```json
{
  "type": "https://hub.bkpsdm.karawangkab.go.id/errors/scope-denied",
  "title": "Forbidden",
  "status": 403,
  "detail": "Token tidak memiliki scope integration:sync.",
  "correlation_id": "01J…"
}
```

`correlation_id` selalu ada dan sama dengan yang tercatat di `integration_logs`.

---

## Bagian I — Mesin sinkronisasi

### I.1 Status job

```
pending → running → succeeded
                  → partial     (sebagian baris gagal validasi)
                  → failed      (gagal setelah retry habis)
        → cancelled
```

### I.2 Retry

`retry_policy` default `{"max":3,"backoff_ms":[1000,5000,30000]}`. Retry hanya untuk kesalahan yang
memang dapat diulang: timeout, 5xx, 429, koneksi putus. **Tidak** retry untuk 400/401/403/404/422 —
konfigurasi salah, bukan gangguan sementara.

### I.3 Antrean

`queue` driver: `database` untuk instalasi kecil, `redis` untuk produksi. Job worker berjalan sebagai
proses terpisah (`queue:work`). Penjadwalan memakai `schedule` dengan satu cron.

### I.4 Idempotensi terpisah dari retry

`Idempotency-Key` mencegah **dua job** untuk permintaan yang sama. Retry memakai `sync_jobs.id` yang sama.
Dua mekanisme berbeda; keduanya wajib.

---

## Bagian J — Keamanan

### J.1 SSRF guard

URL yang diisi admin adalah input tidak tepercaya. Urutan validasi:

1. Skema harus `https` (kecuali `development` dan host `localhost`).
2. Tolak host bila resolve menghasilkan alamat di: `10/8`, `172.16/12`, `192.168/16`, `127/8`,
   `169.254/16`, `100.64/10`, `::1`, `fc00::/7`, `fe80::/10`.
3. Periksa **setelah** resolusi DNS, bukan hanya string host.
4. Redirect tidak diikuti (`reqwest::redirect::Policy::none()`).
5. `connect_timeout` dan `timeout` wajib.
6. Resolusi di-pin: koneksi diarahkan ke IP hasil validasi untuk mencegah DNS rebinding.

Kegagalan pada uji koneksi mengembalikan alasan per tahap, tanpa membocorkan isi jaringan internal.

### J.2 Redaksi

Redaksi terjadi di satu tempat (`security::redaction`), dipanggil oleh logger, audit, dan serializer.
Bukan di setiap handler. Daftar field sensitif adalah konstanta yang diuji.

### J.3 Batas

| Aspek | Nilai |
|---|---|
| Rate limit per aplikasi | 60 req/menit (dapat dikonfigurasi) |
| Ukuran body maksimum | 10 MB |
| `per_page` maksimum | 100 (mengikuti batas SIM-ASN) |
| Token app TTL | 3600 detik |
| Masa transisi rotasi kredensial | 24 jam (dapat dikonfigurasi) |

---

## Bagian K — Layar UI dan komponen UI Kit

| Layar | Komponen `@bkpsdm/ui-kit-svelte` | Gap yang harus dibangun |
|---|---|---|
| Login portal (SSO SIM-ASN) | `BkButton`, `BkAlert`, `BkCard` | state callback & error SSO |
| Daftar aplikasi | `BkCard`, `BkBadge`, `BkPagination` | **`BkDataTable`** |
| Form aplikasi + scope | `BkField`, `BkInput`, `BkSelect`, `BkSwitch` | – |
| Daftar integrasi | `BkCard`, `BkBadge` | **`BkDataTable`** |
| Form integrasi (dari schema) | `BkField`, `BkInput`, `BkSelect`, `BkTextarea` | renderer JSON Schema |
| Kredensial (write-only) | `BkField`, `BkInput`, `BkAlert` | – |
| Uji koneksi 4 tahap | `BkSteps`, `BkAlert`, `BkSpinner` | – |
| Mapping field | `BkList`, `BkDropdown` | **`BkTree`** untuk mapping bersarang |
| Riwayat sinkronisasi | `BkBadge`, `BkPagination` | **`BkDataTable`**, **`BkDatePicker`** (filter rentang) |
| Log integrasi | `BkAccordion`, `BkBadge` | **`BkDataTable`** |
| Audit | `BkTimeline` | **`BkDataTable`** |

Aturan dari `01-design-system.md` berlaku: tanpa hex, prefix `bk-`, ikon lewat `BkIcon`, teks Indonesia.

---

## Bagian L — Strategi pengujian

| Tingkat | Yang diuji | Alat |
|---|---|---|
| Unit | mapping + transformasi + lookup | `#[laravel::test]`, fixture JSON |
| Unit | redaksi menolak semua field sensitif | tabel kasus |
| Unit | SSRF: 12 alamat terlarang + 6 URL valid | tabel kasus |
| Integrasi | `generic_rest` terhadap server palsu | `http::client::fake` |
| Integrasi | SIM-ASN: token → list → map → upsert | `fake` + fixture `pegawai_list.json` |
| Integrasi | idempotensi: dua permintaan kunci sama → satu job | uji DB |
| Integrasi | retry: 3 kegagalan lalu sukses | `http::client::sequence` |
| Keamanan | isolasi: aplikasi A akses ID B → 404 | uji setiap endpoint |
| Keamanan | tidak ada plaintext rahasia di respons/log/bundle | snapshot + grep |
| Kontrak | bentuk respons sesuai `docs/api-reference` | uji skema JSON |
| Beban | 20.000 record sinkronisasi | 500 record/detik target |

Fixture wajib: satu respons nyata SIM-ASN (disamarkan NIP-nya) disimpan di repo agar pengujian tidak
bergantung pada sistem eksternal.

---

## Bagian M — Rencana kerja

Urutan ini sengaja: fondasi keamanan sebelum fitur, registri sebelum adapter, adapter sebelum sync.

| # | Pekerjaan | Prasyarat | Definisi selesai |
|---|---|---|---|
| T01 | Scaffold crate: `main.rs`, routing, config, migrasi | – | `cargo run` menyajikan `/api/v1/health` |
| T02 | Skema DB Bagian D + seeder `adapters` | T01 | migrasi naik/turun bersih |
| T03 | Registri aplikasi + token JWT + scope | T02 | uji: terbit, pakai, cabut < 60 s |
| T04 | `CredentialBox` + key ring + rotasi | T02 | uji: seal/open, rotasi, tanpa plaintext di log |
| T05 | Middleware audit + redaksi | T02 | uji: setiap tulis → satu audit event |
| T06 | SSRF guard + uji koneksi 4 tahap | T04 | uji: 12 alamat terlarang ditolak |
| T07 | Adapter SPI + registry | T02 | uji: dua adapter terdaftar, dipilih per `key` |
| T08 | `generic_rest` (5 auth, 3 paginasi) | T07 | uji: fake server untuk tiap kombinasi |
| T09 | Form integrasi dari `config_schema` | T08, UI Kit | integrasi REST baru tanpa kode |
| T10 | Endpoint + field mapping + lookup + pratinjau | T09 | uji: mapping wajib memblokir aktivasi |
| T11 | Mesin sync: staging → terapkan, cursor, counts | T10, antrean | uji: 20.000 baris, dapat dilanjutkan |
| T12 | Idempotensi + retry + status job | T11 | uji: kunci sama → satu job; retry sesuai kebijakan |
| T13 | Adapter `sim_asn` + fixture nyata | T08 | uji: token → list → mapping → upsert |
| T14 | API resources + alias v1 | T11 | uji kontrak + `stale` |
| T15 | Webhook + HMAC + retry | T11 | uji: tanda tangan valid, gagal dikirim ulang |
| T16 | Portal self-service per aplikasi + edit integrasi platform (`If-Match`, audit) | T03, T14 | uji isolasi 404; konflik 409 |
| T21 | Login portal lewat SSO SIM-ASN + `break-glass` | T01, T03 | uji: akun tak terdaftar ditolak; break-glass diaudit |
| T22 | OAuth broker pengguna aplikasi (`/oauth/authorize`, `/auth/callback`, `/oauth/token`, `/users/me`) + `oauth_*` | T03, T21 | uji PKCE, state, code sekali pakai, `redirect_uri` |
| T17 | Developer portal (kontrak API per versi) | T14 | halaman + contoh request/response |
| T18 | Migrasi data dari HUB PHP | T02 | skrip idempoten + laporan selisih |
| T19 | Hardening: rate limit, batas body, uji beban | T12 | laporan beban |
| T20 | Cutover + alias + dekomisioning v1 | T18, T19 | checklist cutover |

**Jalur kritis ke Corpu:** T01 → T02 → T03 → T04 → T07 → T08 → T13 → T11 → T14. Corpu Fase 1 dapat
mulai setelah T14.

---

## Bagian N — Migrasi dari HUB PHP

### N.1 Pemetaan tabel

| v1 (MySQL) | v2 (PostgreSQL) | Catatan |
|---|---|---|
| `applications` | `applications` + `application_credentials` | `client_secret_hash` pindah ke credentials; `token_version` dipertahankan |
| `integrations` | `integrations` | `slug` → `code`; `base_url` dipertahankan |
| `integration_credentials` | `credentials` | **nilai dienkripsi saat migrasi**, bukan disalin mentah |
| `audit_logs` | `audit_events` | `service`+`operation` → `action`; `changes` diisi `null` untuk data lama |
| `storage_*` | **tidak dimigrasi** | Storage dipisah dari HUB v2 (keputusan R-01). Diekspor ke aplikasi penyimpanan terpisah |
| `users` (admin portal) | `hub_admins` | lihat N.3 |

### N.2 Prosedur migrasi kredensial

```
1. ekspor integration_credentials (integration_id, key, value, is_secret)
2. untuk setiap baris dengan is_secret = true:
     ciphertext = CredentialBox::seal(value)
     tulis ke credentials (slot = key, key_version = aktif)
3. untuk is_secret = false: tulis ke integrations.config (JSON)
4. verifikasi: jumlah baris rahasia v1 == jumlah baris credentials v2
5. jalankan uji koneksi tiap integrasi; integrasi yang gagal tetap 'draft'
6. hapus tabel v1 setelah 30 hari masa tenggang
```

Skrip migrasi **tidak** mencetak nilai rahasia ke stdout. Laporan hanya berisi jumlah dan status.

### N.3 Admin portal

v1 memakai `auth:admin` dengan `super_admins`. v2 memakai tabel `hub_admins` dengan role
`hub_admin` / `hub_operator` / `hub_auditor` (PRD §3).

**Keputusan 9 Des 2026 (O-06): autentikasi admin portal memakai SSO SIM-ASN**, bukan akun lokal dan
bukan SSO Pemkab. Alurnya memakai OAuth delegation `authorization_code` + PKCE yang sudah berjalan di v1:

```
/hub/login → redirect ke SIM-ASN /oauth/authorize (client_id HUB, scope minimal)
          → callback → tukar code → profil ASN
          → cari hub_admins.sim_asn_user_id
              ada   → buat sesi portal, perbarui last_login_at
              tidak → tolak dengan pesan "Akun belum terdaftar di HUB"
```

Aturan turunan:

1. `hub_admins.sim_asn_user_id` unik dan wajib untuk akun SSO; tidak ada kolom password pada akun itu.
2. HUB **tidak** menyimpan password ASN dan tidak menerbitkan password lokal.
3. Role tetap lokal (`hub_admin`/`hub_operator`/`hub_auditor`); SSO hanya membuktikan identitas.
4. MFA mengikuti kebijakan SIM-ASN; HUB tidak menambahkan lapisan kedua sendiri.
5. Bila SIM-ASN mati, admin tidak dapat login — sediakan satu akun darurat `break-glass` dengan
   password di secret manager, aktif hanya saat insiden, dan setiap pemakaiannya diaudit.

**Migrasi akun v1.** Password v1 **tidak** dibawa. Prosedurnya:

```
1. ekspor users (name, email, role)
2. cocokkan email ke profil SIM-ASN; ambil sim_asn_user_id
3. cocok      → buat hub_admins (sim_asn_user_id, role, status='active')
   tidak cocok → laporkan; akun tidak dibuat sampai pemiliknya terdaftar di SIM-ASN
4. buat satu akun break-glass; simpan password di secret manager
5. hari pertama: verifikasi setiap admin dapat login lewat SSO SIM-ASN
```

`password_hash` di `hub_admins` hanya terisi untuk baris `is_break_glass = true`; constraint database
menolak kombinasi lain.

### N.4 Cutover

1. v2 berjalan paralel, membaca konfigurasi hasil migrasi.
2. Konsumen diarahkan ke v2 lewat DNS/route; v1 read-only.
3. Bandingkan hasil gateway v1 vs v2 untuk 10 record sampel — kunci `id` UUID, bukan NIP (NIP bisa
   `null`) — byte-level pada `data`.
4. Setelah 14 hari tanpa selisih, v1 dimatikan.

---

## Bagian O — Item terbuka yang memblokir

### O.1 Sudah diputuskan

| ID | Keputusan | Tanggal |
|---|---|---|
| O-01 | **Storage/CloudBox dipisah** dari HUB v2. Tidak ada tabel, route, atau scope storage | 9 Des 2026 |
| O-02 | **ADR-010 diterima**: `crypt::Encrypter` AES-256-GCM + key ring, tanpa DEK per baris | 9 Des 2026 |
| O-03 | **Batas SIM-ASN**: `per_page` maksimum 100, tanpa rate limit, scope `*` tersedia | 9 Des 2026 |
| O-04 | **Fixture nyata diterima**: UUID `id`, `nip` nullable, `jenis` campuran, `skpd` nullable, paginator | 9 Des 2026 |
| O-06 | **Admin portal memakai SSO SIM-ASN** (OAuth delegation), tanpa password lokal | 9 Des 2026 |
| O-07 | **Integrasi platform boleh diubah** Admin Aplikasi ber-scope, dengan audit + optimistic concurrency | 9 Des 2026 |
| O-08 | **Nilai `jenis` sah**: `pns`, `pppk`, `pppk_pw`. `politisi` difilter keluar dari Corpu | 9 Des 2026 |

### O.2 Masih terbuka

| ID | Pertanyaan | Memblokir | Pemilik |
|---|---|---|---|
| O-05 | Kebijakan retensi `integration_logs` dan data pribadi ASN | T05, T19 | BKPSDM + Diskominfo |

Coding agent **tidak boleh** mengisi item O.2 dengan asumsi. Bila terpaksa, buat `TODO(O-xx)` di kode
dan hentikan pekerjaan terkait.

---

## Lampiran — Ringkasan keputusan dokumen ini

| ID | Keputusan | Status |
|---|---|---|
| D-01 | HUB v2 = registri aplikasi + integrasi + gateway + audit; **Storage dipisah** | final (R-01) |
| D-02 | Kredensial memakai `crypt::Encrypter` AES-256-GCM + key ring | final (ADR-010) |
| D-03 | Tanpa fallback `.env` untuk kredensial integrasi | final (ADR-005) |
| D-04 | Isolasi `application_id` ditegakkan di query; pelanggaran → 404 | final (ADR-004) |
| D-05 | SIM-ASN memakai `client_credentials` + Bearer, adapter `custom` | final (fakta v1) |
| D-06 | Resource kanonis `employees` disajikan dari `resource_records` dengan `stale` | usul |
| D-07 | Jalur `/api/v1/{service}/...` v1 dipertahankan sebagai alias | usul |
| D-08 | MySQL → PostgreSQL 18 | final (ADR-002) |
| D-09 | `external_id` = UUID SIM-ASN; `employee_number` opsional; `employee_type` filter wajib | final (fixture) |
| D-10 | Storage/CloudBox dipisah dari HUB v2 | final (ADR-011) |
| D-11 | Admin portal HUB login lewat SSO SIM-ASN, tanpa password lokal | final (ADR-012) |
| D-12 | Integrasi platform boleh diubah Admin Aplikasi ber-scope, dengan audit dan `If-Match` | final (O-07) |
| D-13 | `per_page` SIM-ASN maksimum 100; tanpa rate limit | final (O-03) |
| D-14 | `employee_type` sah: `pns`, `pppk`, `pppk_pw`; `politisi` tidak dikonsumsi Corpu | final (O-08) |
