# BKPSDM HUB

Implementasi **BKPSDM HUB v2** — platform integrasi terpusat BKPSDM Kabupaten Karawang.

| | |
|---|---|
| Spesifikasi | [`../docs/04-spesifikasi-teknis-hub.md`](../docs/04-spesifikasi-teknis-hub.md) |
| PRD | [`../docs/02-prd-bkpsdm-hub.md`](../docs/02-prd-bkpsdm-hub.md) |
| Checklist Cutover | [`docs/cutover-checklist-hub-v2.md`](docs/cutover-checklist-hub-v2.md) |
| Laporan Uji Beban | [`docs/load-test-report.md`](docs/load-test-report.md) |
| Stack | Rust 1.99 · `laravel-rust` 0.3.0 · PostgreSQL 18 · Inertia + Svelte 5 |
| Status | **T01–T22 lengkap** — Portal SSO SIM-ASN + Break-Glass, OAuth Broker (ADR-014), Integrasi & Mapping & Webhook HMAC, SSRF Guard & Uji Koneksi 4 Tahap, Hardening, Developer Portal, Migrasi v1 & Cutover |

## Menjalankan

```bash
cp .env.example .env                 # isi APP_KEY dan DATABASE_URL
npm install && npm run build         # kompilasi frontend Svelte 5 + @hub/ui
cargo run -- migrate:fresh --seed    # bangun ulang skema bersih + seed adapters
cargo run -- migrate --seed          # jalankan migrasi & seeder adapters
cargo run -- migrate:status
cargo run                            # http://127.0.0.1:8000
curl http://127.0.0.1:8000/api/v1/health
curl http://127.0.0.1:8000/up
```

## Perintah CLI (`console`)

```bash
cargo run -- credentials:reencrypt --dry-run
cargo run -- credentials:check-expiring
cargo run -- sync:run sim-asn employees.list
cargo run -- admin:create-break-glass --email admin@example.go.id --name "Break-Glass Admin"
cargo run -- migrate:v1 --input /path/aman/v1-export.json --dry-run --report /path/aman/report.json
cargo run -- cutover:verify --samples /path/aman/cutover-samples.json
```

## Portal & Endpoint Utama

- **Portal Admin & Self-Service**: `/masuk` (SSO SIM-ASN & Break-Glass), `/portal`, `/portal/aplikasi`, `/portal/integrasi`, `/portal/sinkronisasi`, `/portal/webhook`, `/portal/log`, `/portal/audit`
- **Developer Portal**: `/developer`, `/dokumen-api`
- **API v1 (`/api/v1`)**: `/apps/token`, `/apps/me`, `/integrations/*`, `/sync-jobs/*`, `/resources/{resource}`, `/webhooks/*`, `/reports/usage`, OAuth Broker (`/oauth/authorize`, `/auth/callback`, `/oauth/token`, `/users/me`), serta alias kompatibilitas v1 (`/sim-asn/pegawai/{id}`, `/si-asn/pegawai/{nip}`, `/tte/sign`) dengan header `Deprecation`, `Sunset`, dan `Link`.

## Pengujian & Audit

```bash
cargo clippy --all-targets
cargo test -- --test-threads=1
npm run check
npm run build
```

## Batas yang tidak boleh dilanggar

1. Tidak ada endpoint/kredensial integrasi di source atau `.env`; hanya bootstrap infra.
2. Kredensial integrasi hanya di database, terenkripsi `crypt::Encrypter` AES-256-GCM (ADR-010).
3. Isolasi `application_id` ditegakkan di query; pelanggaran → 404 (ADR-004).
4. Storage/CloudBox bukan bagian HUB v2 (ADR-011).
5. Portal admin login lewat SSO SIM-ASN, tanpa password lokal kecuali 1 akun `break-glass` (ADR-012).
6. `per_page` SIM-ASN maksimum 100; `politisi` tidak dikonsumsi Corpu (O-03/O-08).
7. Kebijakan retensi `integration_logs` menunggu keputusan BKPSDM + Diskominfo (`TODO(O-05)`).

## Struktur

```
../packages/ui/       # Komponen gap UI Kit (@hub/ui: BkDataTable, BkTree, BkDatePicker, JsonSchemaForm, ...)
src/
├── lib.rs            # Application::configure, config discovery, routing
├── main.rs
├── routes/           # web (portal + OAuth web), api (/api/v1), console
├── http/             # middleware (auth, scope, limits, redaction, audit), handlers/api, handlers/portal
├── actions/          # use case lintas modul (incl. v1_migration, cutover, portal_auth, oauth_broker, webhooks)
├── models/           # satu file per tabel
├── integrations/     # adapter SPI + generic_rest + custom (sim_asn, si_asn, tte)
├── crypto/           # CredentialBox, key ring
├── security/         # SSRF guard, redaksi, rate limiter, JWT app & identity
├── seeders/          # seeder idempoten (adapters)
├── sync/             # mesin sinkronisasi + mapper
└── jobs/             # RunSyncJob, DeliverWebhookJob, RotateCredentialJob
database/migrations/  # migrasi Rust forward-only (000001..000010)
```
