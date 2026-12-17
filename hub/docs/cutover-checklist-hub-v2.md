# Checklist Cutover BKPSDM HUB v1 (PHP/MySQL) → HUB v2 (Rust/PostgreSQL 18)

**Rujukan:** `docs/04-spesifikasi-teknis-hub.md` Bagian G.10 & Bagian N.1–N.4, ADR-010, ADR-011, ADR-012, ADR-014.

---

## 1. Pra-Cutover & Migrasi Data (`T18`)

- [ ] **Ekspor data HUB v1 (PHP/MySQL)** ke berkas JSON terenkripsi di host aman (jangan simpan di repositori atau direktori publik).
- [ ] **Pastikan Storage/CloudBox dipisah (ADR-011):**
  - Verifikasi berkas ekspor atau prosedur terpisah menangani `storage_*` di luar HUB v2.
  - HUB v2 melewati seluruh entri `storage_*` dan hanya mencatat jumlahnya pada `skipped_storage_records`.
- [ ] **Jalankan migrasi skema & seeder adapter HUB v2:**
  ```bash
  cargo run -- migrate
  cargo run -- db:seed
  ```
- [ ] **Dry-run migrasi v1 & pemeriksaan laporan selisih:**
  ```bash
  cargo run -- migrate:v1 --input /path/aman/hub-v1-export.json --dry-run --report /path/aman/v1-migration-report.json
  ```
  - Pastikan `secret_count_verified == true` (`v1_secret_count == migrated_secret_count`).
  - Pastikan tidak ada satu pun nilai rahasia tercetak di stdout, log, maupun berkas laporan JSON.
  - Tinjau daftar `unmatched_admins` — pastikan setiap admin v1 yang belum memiliki `sim_asn_user_id` didaftarkan terlebih dahulu di direktori SIM-ASN sebelum cutover.
- [ ] **Eksekusi migrasi v1 idempoten:**
  ```bash
  cargo run -- migrate:v1 --input /path/aman/hub-v1-export.json --report /path/aman/v1-migration-report.json
  ```
  - Ulangi sekali lagi untuk memverifikasi idempotensi (`applications_created == 0`, `integrations_created == 0`, `audit_logs_migrated == 0`, `secret_count_verified == true`).

---

## 2. Verifikasi Kredensial & Enkripsi (`Bagian N.2`)

- [ ] **Verifikasi jumlah rahasia:** `v1_secret_count == migrated_secret_count` pada laporan `migrate:v1`.
- [ ] **Verifikasi enkripsi aktif:**
  ```bash
  cargo run -- credentials:reencrypt --dry-run
  ```
  - Pastikan `APP_KEY` aktif valid dan seluruh baris `credentials` memakai `Cipher::Aes256Gcm` tanpa kolom `nonce` atau `dek_wrapped`.
- [ ] **Verifikasi tidak ada fallback `.env` untuk kredensial integrasi eksternal:** pastikan `SIM_ASN_CLIENT_SECRET`, `SI_ASN_PASSWORD`, dan secret integrasi lain tidak ada di `.env` maupun `.env.example`.
- [ ] **Uji koneksi 4 tahap tiap integrasi (DNS → TLS → Auth → Sample):**
  - Setiap integrasi hasil migrasi mulai dengan status `draft`.
  - Jalankan `POST /api/v1/integrations/{code}/test` atau dari portal admin (`Portal -> Integrasi -> Uji Koneksi`).
  - Integrasi hanya boleh berstatus `active` apabila keempat tahap lulus; yang gagal tetap `draft`.

---

## 3. Verifikasi Admin Portal SSO SIM-ASN & Break-Glass (`Bagian N.3`)

- [ ] **Pastikan tidak ada password v1 yang dimigrasi** ke `hub_admins` (`password_hash IS NULL` untuk semua akun `is_break_glass = false`).
- [ ] **Buat tepat satu akun darurat `break-glass` (hanya dipakai saat insiden SIM-ASN mati):**
  ```bash
  cargo run -- admin:create-break-glass --email admin-darurat@bkpsdm.karawangkab.go.id --name "Break-Glass Admin"
  ```
  - Simpan kredensial break-glass di secret manager resmi BKPSDM (bukan `.env` atau dokumen wiki).
- [ ] **Uji login Hari Pertama (Day-1 Verification):**
  - Setiap `hub_admin`, `hub_operator`, dan `hub_auditor` wajib mencoba login SSO melalui `GET /masuk/sso` → SIM-ASN → `GET /callback/sim-asn` (path lama `/masuk/callback` tetap didukung).
  - Verifikasi akun yang tidak terdaftar di `hub_admins` ditolak dengan pesan `"Akun belum terdaftar di HUB"`.
  - Catatan PKCE: frontend SIM-ASN tidak meneruskan `code_challenge` ke `/oauth/authorize`, sehingga `oauth_use_pkce` harus `false` (default). Bila SIM-ASN nanti mendukung PKCE, set `oauth_use_pkce = true` pada config integrasi.
  - Endpoint profil resmi adalah `/api/me` (respons `{ "data": { ... } }`), bukan `/me` yang terenkripsi milik frontend. Set `oauth_userinfo_path = /api/me`.
  - `oauth_callback_url` (opsional): paksa URL callback tetap yang terdaftar di SIM-ASN; bila kosong, HUB memakai `{origin}/callback/sim-asn` dari browser.
  - Verifikasi login `POST /masuk/break-glass` berhasil dan tercatat di `audit_events` (baik percobaan berhasil maupun gagal).
- [ ] **Uji OAuth Broker pengguna aplikasi (`ADR-014`):**
  - Verifikasi `redirect_uri` aplikasi konsumen (seperti Corpu) terdaftar di `applications.redirect_uris`.
  - Uji alur `/api/v1/oauth/authorize` → `/api/v1/auth/callback` → `/api/v1/oauth/token` (PKCE S256) → `/api/v1/users/me`.

---

## 4. Uji Paritas 10 Sampel UUID (`Bagian N.4` & `T20`)

- [ ] **Ambil minimal 10 record sampel** pegawai dari gateway HUB v1 dan resource kanonis HUB v2 (`GET /api/v1/resources/employees/{external_id}`):
  - Wajib menggunakan kunci **UUID `id` (`external_id`)**, bukan NIP.
  - Wajib menyertakan kasus `nip: null` (mis. `jenis: "politisi"`), `skpd: null`, `unit_kerja: null`, dan `custom_fields: null`.
- [ ] **Jalankan verifikasi paritas otomatis:**
  ```bash
  cargo run -- cutover:verify --samples /path/aman/cutover-samples.json
  ```
  - Kriteria lulus: `total_samples >= 10`, `matched_count == total_samples`, `mismatch_count == 0`, `missing_in_v1` kosong, `missing_in_v2` kosong.

---

## 5. Masa Paralel 14 Hari & Monitoring Alias v1 (`Bagian G.10` & `N.4`)

- [ ] **Arahkan DNS / reverse proxy konsumen ke HUB v2; ubah HUB v1 menjadi `read-only`.**
- [ ] **Verifikasi header depresiasi pada seluruh alias v1:**
  - `GET /api/v1/sim-asn/pegawai/{id}` → memancarkan `Deprecation: true`, `Sunset`, `Link: </api/v1/resources/employees/{id}>; rel="successor-version"`, serta tercatat di `audit_events` / `integration_logs`.
  - `GET /api/v1/si-asn/pegawai/{nip}` → memancarkan `Deprecation: true`, `Sunset`, `Link: </api/v1/resources/employees>; rel="successor-version"`, serta tercatat di middleware audit.
  - `POST /api/v1/tte/sign` → memancarkan `Deprecation: true`, `Sunset`, `Link: </api/v1/integrations/tte/sign>; rel="successor-version"`, serta tercatat di middleware audit.
- [ ] **Jalankan masa paralel selama minimal 14 hari kalender:**
  - Pantau `integration_logs` dan `audit_events` untuk memastikan 0 selisih paritas dan 0 error regresi.
  - Pantau `sync_jobs` dan `webhook_deliveries` untuk memastikan sinkronisasi ke Corpu dan pengiriman webhook HMAC berjalan stabil.
  - Bila ditemukan selisih kritis selama masa paralel: rollback DNS/route ke HUB v1 (sementara masih read-only dapat diaktifkan kembali) sambil mempertahankan snapshot database.

---

## 6. Retensi Tabel v1 (30 Hari) & Dekomisioning v1 (`Bagian N.2` & `N.4`)

- [ ] **Setelah 14 hari masa paralel tanpa selisih:**
  - Matikan layanan HTTP/worker aplikasi PHP HUB v1 (dekomisioning runtime v1).
  - Nonaktifkan route alias v1 setelah seluruh konsumen (Corpu & aplikasi terkait) bermigrasi ke endpoint kanonis `/api/v1/resources/*` dan `/api/v1/integrations/tte/sign` serta melewati tanggal `Sunset`.
- [ ] **Masa tenggang retensi tabel v1 selama 30 hari:**
  - Pertahankan tabel/backup database MySQL HUB v1 dalam status arsip `read-only` selama **30 hari** sejak tanggal cutover.
  - Catat tanggal arsip dan penanggung jawab di log audit operasional BKPSDM.
- [ ] **Penghapusan tabel v1 setelah hari ke-30:**
  - Setelah hari ke-30 terlampaui tanpa temuan audit, lakukan backup akhir terenkripsi sesuai kebijakan Diskominfo/BKPSDM, lalu hapus tabel lama HUB v1 (`applications`, `integrations`, `integration_credentials`, `audit_logs`, `users`, `super_admins`).
  - Perhatikan `TODO(O-05)`: kebijakan retensi `integration_logs` dan data pribadi ASN di HUB v2 menunggu keputusan formal BKPSDM + Diskominfo sebelum penghapusan otomatis apa pun diaktifkan.
