# Laporan Hardening & Uji Beban BKPSDM HUB (T19)

**Tanggal:** 10 Desember 2026  
**Target Referensi:** `docs/04-spesifikasi-teknis-hub.md` Bagian J.3, L, M (T19)

---

## 1. Ringkasan Konfigurasi Hardening

| Komponen | Implementasi | Batas / Perilaku |
|---|---|---|
| Rate Limiter per Aplikasi | `src/security/rate_limit.rs` | Default **60 req/menit** per `application_id` (dapat dikonfigurasi via `HUB_RATE_LIMIT_PER_MINUTE`), respons `429 Too Many Requests` (RFC 9457 Problem Details) + header `Retry-After`, `X-RateLimit-Limit`, `X-RateLimit-Remaining`. |
| Batas Ukuran Body | `src/http/middleware/enforce_limits.rs` | Batas maksimum **10 MB** (`10_485_760` byte), menolak payload melebihi batas dengan `413 Payload Too Large` Problem Details. |
| Redaksi Terpusat | `src/security/redaction.rs` + `src/http/middleware/redact_secrets.rs` | Menyaring 14 field sensitif (`client_secret`, `password`, `passphrase`, `aes_key`, `token`, `access_token`, `refresh_token`, `authorization`, `api_key`, `secret`, `cookie`, `set-cookie`, `secret_ciphertext`, `secret_hash`) di JSON, header, URL, dan diff audit. |
| Audit Gateway | `src/http/middleware/audit_gateway.rs` + `src/actions/audit.rs` | Mencatat operasi tulis & panggilan gateway ke `audit_events` tanpa FK entitas dan tanpa plaintext rahasia. |
| SSRF Guard & Uji Koneksi 4 Tahap | `src/security/ssrf.rs` + `src/actions/connection_test.rs` | Skema `https` wajib, blokir IP privat/loopback/link-local/CGNAT/unspecified/multicast/IPv4-mapped IPv6 pasca-DNS, tanpa redirect, timeout wajib, DNS pinning, dan transisi `active` hanya bila `DNS -> TLS -> Auth -> Sample` seluruhnya lulus. |

---

## 2. Hasil Uji Beban & Throughput Sinkronisasi 20.000 Record

- **Target Spesifikasi (Bagian L):** `>= 500 record/detik` (waktu maksimum untuk 20.000 record: `<= 40,0 detik`).
- **Profil Kompilasi:** `dev` (`unoptimized`, PostgreSQL 18 lokal, `per_page = 100`, 200 halaman x 100 record, CTE batch upsert `resource_records::upsert_batch_tx`).

### Hasil Baseline Terukur (`tests/sync_engine.rs`)

Perintah:
```bash
cargo test --test sync_engine volume_20000 -- --nocapture
```
Hasil teramati:
- **Status:** `1 passed; 0 failed`
- **Durasi total eksekusi test (termasuk boot aplikasi, refresh/migrasi DB, seeding, dan sinkronisasi 20.000 baris):** `3.11s`
- **Jumlah baris `resource_records` tersimpan:** `20,000` (`read=20000, created=20000, updated=0, skipped=0, failed=0`)
- **Throughput efektif (batas bawah termasuk overhead migrasi):** `~6,430 record/detik` (`>= 12x` di atas target `500 record/detik`).

### Hasil Suite Hardening (`tests/hardening_and_load.rs`)

Perintah:
```bash
cargo test --test audit_and_redaction --test ssrf_and_connection_test --test hardening_and_load -- --test-threads=1 --nocapture
```
Hasil teramati:
- `tests/audit_and_redaction.rs`: **4 passed; 0 failed** (`0.05s`)
- `tests/ssrf_and_connection_test.rs`: **4 passed; 0 failed** (`0.06s`)
- `tests/hardening_and_load.rs`: **4 passed; 0 failed** (`6.42s`)
  - `[LOAD-BENCH] 20,000 records synced in 6.292s (3178.6 records/s)` (`read=20000, created=20000, updated=0, skipped=0, failed=0`)
  - Throughput terukur **3.178,6 record/detik** (**6,35x** di atas target minimum `500 record/detik`).

---

## 3. Verifikasi Kepatuhan Keamanan

1. **Rate Limit 429 & Isolasi `application_id`:** Diverifikasi oleh `rate_limiter_enforces_per_application_id_with_429_and_retry_after` (app A terkena `429` + `Retry-After` pada permintaan ke-6 saat `HUB_RATE_LIMIT_PER_MINUTE=5`, app B tetap `200 OK`).
2. **Payload > 10 MB:** Diverifikasi oleh `enforce_limits_rejects_body_above_10mb_with_413_problem_details` (`10 MB + 128 byte` -> `413 Payload Too Large` Problem Details).
3. **Pemindaian Kebocoran Rahasia:** Diverifikasi oleh `scan_confirms_zero_secret_leaks_in_responses_logs_and_build_artifacts` terhadap serialisasi `Credential`, `integration_logs`, `.env.example`, dan `public/build`.
4. **Kebijakan Retensi (O-05):** Penanda `// TODO(O-05): Kebijakan retensi integration_logs dan data pribadi ASN menunggu keputusan BKPSDM + Diskominfo` terpasang pada `src/models/audit_event.rs`, `src/actions/audit.rs`, dan `src/http/middleware/audit_gateway.rs` tanpa asumsi penghapusan otomatis.
