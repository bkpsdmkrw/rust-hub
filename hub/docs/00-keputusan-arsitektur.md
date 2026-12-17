# 00 — Keputusan Arsitektur

Register keputusan yang **sudah dikunci** pada sesi desain 9 Desember 2026, disertai hasil verifikasi
teknis. Dokumen ini menjadi acuan tunggal; PRD, skema data, dan kode tidak boleh menyimpang darinya.

Status: **final** — perubahan hanya melalui ADR baru yang menggantikan (supersede), bukan dengan
mengedit ADR lama.

---

## Bagian A — Fakta terverifikasi

Diverifikasi langsung pada 9 Des 2026, bukan dari ingatan model.

| Objek | Fakta | Sumber |
|-------|-------|--------|
| Framework | crate `laravel-rust` **0.3.0**, rilis 2026-12-08, MIT, MSRV **1.99**, repo `github.com/laravel/rust-framework` | crates.io API |
| Fitur crate | `inertia`, `minijinja` (default), `database-postgres`, `redis`, `queue`, `schedule`, `notifications`, `events`, `workflow`, `search`, `s3`, `reverb`, `opentelemetry` | crates.io feature list |
| Kematangan | 9 rilis dalam 10 hari (0.1.0 → 0.3.0), seluruhnya `0.x` | crates.io |
| Dokumentasi | `laravel.com/rust/docs` mengembalikan **403**; dokumentasi API ada di `docs.rs/laravel-rust` | HTTP check |
| Toolchain lokal | `rustc 1.99.1`, `cargo 1.99.1`, Node 22.22, pnpm, bun 1.4.2, PostgreSQL 18.7 | `--version` |
| UI Kit | repo publik `bkpsdmkrw/bkpsdm-ui-kit`, MIT, v1.1, **373 kelas** `bk-*`, 1.888 baris CSS | clone lokal |
| UI Kit — Svelte | paket **`@bkpsdm/ui-kit-svelte` v1.0.0**, Svelte 5 runes, peer `@inertiajs/svelte ^2 \|\| ^3`, **41 komponen** | `packages/svelte/package.json` |
| UI Kit — Rust | crate `bkpsdm-ui-kit`: ikon SVG, `ThemePref`, `UiKitSharedProps`, `FlashBag`, aset ter-embed | `packages/rust` |
| UI Kit — starter | `templates/laravel-rust-svelte/` sudah berisi `app.html`, `app.ts`, `ssr.ts`, `AdminLayout.svelte`, `handle_inertia_requests.rs`, `vite.config.ts` | repo |
| Brand | `--ina-brand-500: #2E594D` (hijau Karawang), skala 25–900 | `color.text`, CSS |
| SIM-ASN — auth | OAuth app token `POST /oauth/token`, `grant_type=client_credentials`, lalu `Authorization: Bearer` | paket `sim-asn-php-client` v1 |
| SIM-ASN — data | `GET /api/pegawai` → paginator; `id` **UUID**, `nip` **nullable**, `jenis` `pns`/`politisi`, `skpd`/`unit_kerja` nullable; `total` 20.247 | respons nyata 9 Des 2026 |

**Konsekuensi:** tidak ada pekerjaan "membuat adapter Svelte dari Blade" seperti diasumsikan pada
transkrip desain. Yang ada justru sebaliknya — paket Svelte sudah tersedia dan starter Laravel Rust
sudah disiapkan oleh pembuat UI Kit. Pekerjaan frontend yang tersisa adalah **melengkapi komponen yang
belum ada** (lihat `01-design-system.md`), bukan membangun design system baru.

---

## ADR-001 — Dua aplikasi terpisah

**Keputusan.** Karawang Corpu dan BKPSDM HUB adalah dua aplikasi, dua deployment, dua database.

**Alasan.** Integrasi adalah kebutuhan lintas aplikasi BKPSDM (Corpu, Mutasi & Rotasi, Kendaraan Dinas,
Early Warning ASN), bukan kebutuhan internal Corpu. Menyatukannya membuat setiap perubahan API eksternal
memaksa rilis ulang aplikasi bisnis.

**Aturan turunan.**

1. Corpu memanggil HUB melalui API; tidak pernah memanggil sistem eksternal secara langsung.
2. HUB tidak menyimpan data domain Corpu (HCDP, IDP, nilai asesmen). HUB hanya menyimpan konfigurasi,
   kredensial, state sinkronisasi, dan salinan transit.
3. Kegagalan HUB tidak boleh merusak database Corpu. Setiap sinkronisasi harus idempoten dan dapat
   diulang.

---

## ADR-002 — Stack seragam

**Keputusan.** Kedua aplikasi memakai fondasi yang sama.

| Lapisan | Pilihan |
|---------|---------|
| Backend | Laravel Rust (`laravel-rust` 0.3.0) |
| Frontend | Inertia.js + Svelte 5 + Vite |
| Database | PostgreSQL 18 |
| UI | BKPSDM UI Kit |
| Arsitektur | Modular monolith |
| Deployment | satu binary Rust per aplikasi |

**Aturan turunan.**

1. Versi crate **dipin** (`laravel-rust = "0.3"` + `Cargo.lock` di-commit). Framework masih `0.x`;
   upgrade minor diperlakukan sebagai perubahan yang perlu pengujian, bukan otomatis.
2. Feature crate dinyatakan eksplisit di `Cargo.toml`, tidak mengandalkan default
   (`default = ["inertia", "minijinja"]`).
3. MSRV 1.99 dicatat di `rust-toolchain.toml` agar build agent dan CI identik.

---

## ADR-003 — Modular monolith dengan batas domain

**Keputusan.** Satu binary, modul terpisah berdasarkan domain bisnis. Bukan microservice.

**Struktur direktori mengikuti konvensi framework** (terverifikasi dari dokumentasi proyek):

```
src/
├── routes/{web,api,channels}.rs
├── http/{handlers,middleware}/
├── models/               # model, policy, factory berdampingan
├── actions/              # logika domain yang dapat dipakai ulang
├── jobs/                 # pekerjaan antrean
├── workflows/            # orkestrasi multi-langkah (mis. alur IDP)
├── events/ · listeners/
└── integrations/drivers/ # hanya di HUB
database/{migrations,seeders}/
```

**Aturan turunan.** Modul tidak mengakses tabel modul lain secara langsung; komunikasi lewat
`actions/` atau domain event. Ini yang menjaga batas tetap nyata meski satu proses.

---

## ADR-004 — HUB Model B: sentralisasi + self-service

**Keputusan.** Kontrol terpusat untuk adapter dan kredensial; setiap aplikasi terhubung mendapat
portal untuk memantau integrasinya sendiri.

| Kapabilitas | HUB Admin | Admin aplikasi |
|-------------|-----------|----------------|
| Registrasi aplikasi | ya | tidak |
| Buat adapter / ubah endpoint | ya | tidak |
| Kelola kredensial eksternal | ya | tidak |
| Lihat kredensial (plaintext) | **tidak** | tidak |
| Lihat status & riwayat sinkronisasi sendiri | ya | ya |
| Lihat error integrasi sendiri | ya | ya |
| Ubah konfigurasi global | ya | tidak |

**Aturan turunan.** Isolasi data berbasis `application_id` harus ditegakkan di query, bukan hanya di UI.
Admin HUB pun tidak dapat membaca secret setelah disimpan (write-only field).

---

## ADR-005 — Tidak ada konfigurasi integrasi yang di-hardcode

**Keputusan.** Endpoint, API key, client secret, token, header, mapping, jadwal, dan retry policy
dikelola melalui UI dan tersimpan di database.

| Elemen | Lokasi |
|--------|--------|
| Base URL, path, header, parameter | tabel konfigurasi integrasi |
| API key, client secret, password, webhook secret | tabel kredensial, terenkripsi |
| Field mapping, transformasi | tabel mapping |
| Jadwal, retry, timeout | tabel konfigurasi |

**Pengecualian yang sah.** Bootstrap infrastruktur tetap di environment/secret manager, bukan DB:
master encryption key (KEK), `DATABASE_URL`, kredensial storage, dan signing key aplikasi. Alasannya
sirkularitas — kredensial DB tidak dapat disimpan di DB yang dibukanya.

**Aturan turunan.**

1. `.env` hanya berisi bootstrap. Tidak ada `SIMASN_API_KEY` di `.env`.
2. Tidak ada nilai rahasia di response API, log, stack trace, audit payload, atau bundle frontend.
3. Form konfigurasi dibentuk dari **schema** yang tersimpan, bukan halaman hardcode per sistem.
4. Penambahan integrasi REST sederhana tidak boleh menuntut perubahan kode domain.

---

## ADR-006 — Bappeda/Bapperida bukan aktor

**Keputusan.** Bappeda/Bapperida tidak memiliki akun, role, atau langkah persetujuan dalam alur Corpu.

**Alasan.** RPJMD dan Renstra sudah dipetakan. Pemetaan ulang di dalam aplikasi akan menduplikasi
pekerjaan perencanaan dan menciptakan sumber kebenaran kedua.

**Aturan turunan.**

1. RPJMD/Renstra diperlakukan sebagai **data referensi** (sasaran, indikator, program) yang diimpor
   atau disinkronkan, bukan sebagai proses yang dijalankan di Corpu.
2. Alur Corpu dimulai dari **kebutuhan kompetensi**, bukan dari penyusunan rencana pembangunan.
3. Rantai penelusuran yang harus tetap utuh di sistem:
   `Program → Kompetensi → Kebutuhan OPD/IDP → Sasaran Kinerja → Sasaran Pembangunan`.

---

## ADR-007 — UI Kit adalah satu-satunya sumber kebenaran desain

**Keputusan.** BKPSDM UI Kit menjadi design system tunggal. Tidak dibangun tema Tailwind/shadcn
paralel, tidak ada token kedua.

**Alasan.** Skill `design-system` menawarkan model token 3 lapis di atas Tailwind + shadcn/ui. UI Kit
sudah memiliki model sendiri yang selaras INA Digital Design System dan sudah dipakai lintas aplikasi
BKPSDM. Menambahkan Tailwind di atasnya berarti dua sistem warna, dua skala spacing, dan dua cara
menulis komponen.

**Aturan turunan.** Lihat `01-design-system.md`. Ringkasnya: warna hanya lewat `var(--bk-*)`, tidak ada
hex di komponen, prefix kelas `bk-`, teks UI berbahasa Indonesia.

---

## ADR-008 — HCDP dan IDP adalah dua objek berbeda

**Keputusan.** HCDP (kebutuhan tingkat instansi) dan IDP (rencana individu) adalah entitas terpisah
dengan siklus hidup sendiri.

**Aturan turunan.**

1. HCDP yang sudah ditetapkan tidak diedit langsung; perubahan lewat versi/amandemen baru.
2. Target HCDP per tahun disimpan sebagai baris data, bukan lima kolom tetap (2026–2030).
3. `self-assessment` tidak pernah dianggap sebagai hasil asesmen tervalidasi. Sistem wajib menyimpan
   `sumber`, `metode`, dan `status_validasi` pada setiap nilai kompetensi.

---

## ADR-009 — SIM-ASN dan SOTK adalah sumber data induk

**Keputusan.** Corpu tidak menggantikan sistem kepegawaian.

**Aturan turunan.**

1. Identitas pegawai, unit organisasi, dan jabatan disinkronkan dari SIM-ASN/SOTK melalui HUB.
2. Corpu menyimpan salinan minimum yang diperlukan operasional, dengan `source`, `synced_at`, dan
   `source_version`.
3. Konflik data diselesaikan di hulu; Corpu tidak menyediakan fitur edit data induk ASN.

---

## ADR-010 — Kredensial integrasi memakai `crypt::Encrypter` (AES-256-GCM + key ring)

**Keputusan.** Nilai rahasia integrasi disimpan sebagai ciphertext AES-256-GCM yang dihasilkan
`crypt::Encrypter`. Tidak ada envelope DEK per baris dan tidak ada kripto kustom.

**Konteks.** PRD v1.0 §9 menuliskan KEK → DEK per kredensial. Implementasi itu menuntut kripto kustom
yang harus diuji dan diaudit sendiri, tanpa manfaat keamanan tambahan untuk skala 20 aplikasi / 50
integrasi.

**Aturan turunan.**

1. Kunci aktif: `APP_KEY` (32 byte). Kunci lama: `APP_PREVIOUS_KEYS`. Keduanya hanya di env/secret manager.
2. `credentials.ciphertext` (BYTEA) + `credentials.key_version` (TEXT, 8 hex pertama `SHA-256(kunci)`).
3. Nonce dan tag berada di dalam ciphertext `Encrypter`; **tidak ada kolom `nonce`**.
4. Rotasi: `credentials:reencrypt` menulis ulang baris dengan kunci aktif; kunci lama dibuang setelah semua
   baris memakai versi baru.
5. Dekripsi hanya di memori, hanya di dalam adapter. Tidak ada endpoint yang mengembalikan plaintext.

**Konsekuensi.** Bila kelak ada tuntutan audit yang mensyaratkan DEK per baris, perubahan bersifat aditif:
tambah `dek_wrapped BYTEA` dan bungkus DEK dengan `Encrypter`. Skema inti tidak berubah.

---

## ADR-011 — Storage/CloudBox bukan bagian HUB v2

**Keputusan.** HUB v2 tidak menyediakan penyimpanan berkas. Modul CloudBox v1 (folder, file, share,
multipart, presigned URL) dipisahkan dari HUB.

**Alasan.**

1. Penyimpanan berkas adalah layanan berbeda dengan siklus hidup, kuota, antivirus, dan retensi berbeda.
2. PRD HUB mendefinisikan HUB sebagai platform integrasi data, bukan object storage.
3. Corpu menyimpan bukti pembelajaran dan sertifikat di object storage miliknya sendiri.

**Konsekuensi.** Skema HUB v2 tidak memuat `storage_*`; tidak ada route `/api/v1/storage/*`; migrasi v1
tidak memindahkan tabel storage. Bila dibutuhkan kembali, ia menjadi aplikasi/modul terpisah dengan API
sendiri.

---

## ADR-012 — Portal HUB memakai SSO SIM-ASN, bukan akun lokal

**Keputusan.** Admin HUB, HUB Operator, dan HUB Auditor login ke portal HUB melalui OAuth delegation
SIM-ASN (`authorization_code` + PKCE). HUB tidak menyimpan password pengguna portal.

**Alasan.** SIM-ASN sudah menjadi sumber identitas ASN dan v1 sudah memiliki alur delegasi yang berjalan.
Menambah akun lokal berarti menambah satu lagi kredensial yang harus dirotasi dan diaudit.

**Aturan turunan.**

1. `hub_admins.sim_asn_user_id` unik dan wajib untuk akun SSO; `password_hash` hanya boleh terisi pada baris `is_break_glass`.
2. Role (`hub_admin`/`hub_operator`/`hub_auditor`) tetap lokal; SSO hanya membuktikan identitas.
3. MFA mengikuti kebijakan SIM-ASN.
4. Satu akun `break-glass` berpassword disimpan di secret manager, hanya untuk keadaan darurat, dan setiap
   pemakaiannya menghasilkan audit event.
5. Bila SIM-ASN tidak tersedia, portal hanya dapat dimasuki lewat `break-glass`.

---

## ADR-013 — Integrasi milik platform boleh diubah Admin Aplikasi ber-scope

**Keputusan.** Integrasi dengan `application_id NULL` (SIM-ASN, SOTK, TTE) boleh diubah oleh Admin
Aplikasi yang memiliki scope `integration:write`. Ini pengecualian terbatas terhadap ADR-004.

**Alasan.** Integrasi platform dipakai bersama; menutupnya total membuat setiap perubahan kecil harus
melewati HUB Admin dan menjadi hambatan operasional.

**Aturan turunan.**

1. Perubahan dicatat di `audit_events` dengan `actor_type='application'` dan `actor_id` aplikasi pelaku.
2. Penghapusan integrasi platform hanya boleh oleh HUB Admin.
3. Kredensial tetap write-only dan memerlukan scope `credential:write`.
4. Perubahan memakai optimistic concurrency (`If-Match: <updated_at>`); konflik → `409`.
5. Webhook `integration.updated` dikirim ke seluruh aplikasi pemakai.
6. Isolasi ADR-004 tetap berlaku untuk entitas yang benar-benar dimiliki satu aplikasi.

---

## ADR-014 — Login pengguna Corpu memakai SSO SIM-ASN melalui HUB

**Keputusan.** Corpu tidak memanggil SIM-ASN dan tidak membangun klien OAuth sendiri. Corpu adalah
**OAuth client** dari HUB; HUB yang berdelegasi ke SIM-ASN. Pengguna Corpu login dengan kredensial
SIM-ASN, tetapi password tidak pernah melewati Corpu.

**Alur.**

```
Browser → Corpu /auth/login
        → 302 ke HUB /api/v1/oauth/authorize?client_id=corpu&redirect_uri=…&scope=…&state=…&code_challenge=…
        → HUB 302 ke SIM-ASN /oauth/authorize
        → SIM-ASN login → HUB /api/v1/auth/callback?code=…
        → HUB 302 ke Corpu /auth/callback?code=<code HUB>&state=…
        → Corpu server POST HUB /api/v1/oauth/token (client_id, client_secret, code, redirect_uri, code_verifier)
        → HUB mengembalikan access token identitas
        → Corpu GET HUB /api/v1/users/me → buat sesi lokal
```

**Aturan turunan.**

1. Corpu hanya menyimpan tiga nilai bootstrap di env/secret manager: `HUB_BASE_URL`,
   `HUB_CLIENT_ID`, `HUB_CLIENT_SECRET`. Ketiganya identitas mesin Corpu sendiri, bukan kredensial
   sistem eksternal; ADR-005 tetap berlaku untuk semua integrasi lain, yang seluruhnya lewat HUB.
2. PKCE `S256` wajib; `state` wajib dan diverifikasi saat callback.
3. Access token HUB dan refresh token **tidak** dikirim ke browser. Sesi Corpu memakai cookie
   `HttpOnly; Secure; SameSite=Lax`.
4. Password SIM-ASN tidak pernah disimpan atau dilihat Corpu.
5. Kunci identitas login di Corpu adalah `users/me.id` (ID pengguna HUB), bukan NIP dan bukan email.
   `sim_asn_user_id` disimpan untuk rekonsiliasi. `employee_external_id` dipakai bila HUB
   menyediakannya; bila `null`, Admin Corpu menautkan akun ke pegawai sekali lewat pencarian NIP.
   **Otorisasi tetap lokal** (role Corpu), bukan berasal dari HUB.
6. Bila HUB atau SIM-ASN tidak tersedia, login baru gagal dengan pesan yang jelas; sesi yang sudah ada
   tetap berlaku sampai kedaluwarsa.
7. HUB tidak boleh dipakai sebagai sumber role Corpu. HUB hanya membuktikan identitas.

---

## Keputusan yang masih terbuka

Tidak boleh diisi asumsi oleh coding agent.

| ID | Pertanyaan | Pemilik |
|----|-----------|---------|
| O-01 | Pejabat/forum yang menetapkan HCDP dan struktur resmi CLO/CGS | BKPSDM |
| O-02 | Standar & level kompetensi yang dipakai (Kamuskep/standar sektoral) | BKPSDM |
| O-03 | Batas akses IDP: apakah atasan melihat seluruh IDP bawahan? | BKPSDM + Kepegawaian |
| O-05 | Definisi resmi "realisasi" dan target indikator Corpu | BKPSDM |
| O-06 | Kebijakan retensi log integrasi & data pribadi ASN | BKPSDM + Diskominfo |

**Sudah tertutup 9 Des 2026.**

| ID lama | Keputusan |
|---|---|
| O-04 | SIM-ASN: `client_credentials` + Bearer, `/api/pegawai` paginator, `per_page` maksimum **100**, tanpa rate limit, scope `*` tersedia, `jenis` = `pns`/`pppk`/`pppk_pw` (`politisi` difilter dari Corpu) |
| O-06 (portal HUB) | SSO SIM-ASN — lihat ADR-012 |
| O-07 (integrasi platform) | Boleh diubah Admin Aplikasi ber-scope — lihat ADR-013 |
| O-07 (autentikasi Corpu) | SSO SIM-ASN **melalui HUB** sebagai OAuth broker — lihat ADR-014 |

**Catatan penomoran.** Daftar di atas adalah register terbuka lintas proyek. Dokumen `04` memakai
penomoran `O-xx` sendiri untuk item teknis HUB; keduanya tidak selalu sama nomor.
