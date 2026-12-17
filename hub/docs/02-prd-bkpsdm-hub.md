# PRD — BKPSDM HUB

**Central Integration Platform BKPSDM Kabupaten Karawang**

| | |
|---|---|
| Versi | 1.1 |
| Tanggal | 9 Desember 2026 |
| Status | Draft untuk validasi |
| Prasyarat | `00-keputusan-arsitektur.md` (ADR-001…010) |
| Dokumen terkait | `03-prd-karawang-corpu.md`, `04-spesifikasi-teknis-hub.md` |
| Sumber perilaku | HUB v1 PHP di `/home/bacink/DevApps/2026/hub` |

**Revisi 1.0 → 1.1 (9 Des 2026).** Delapan keputusan yang mengubah isi PRD ini:

| # | Keputusan | Dampak |
|---|---|---|
| R-01 | **Storage/CloudBox dipisah dari HUB v2** (ADR-011) | tidak ada tabel, route, atau scope `storage:*` |
| R-02 | **ADR-010 diterima**: kredensial memakai `crypt::Encrypter` AES-256-GCM + key ring, tanpa DEK per baris | §9 ditulis ulang; kolom `nonce` dihapus |
| R-03 | **Kontrak SIM-ASN terverifikasi dari respons nyata** | §7.5 baru; `external_id` UUID, `nip` nullable, dataset campuran |
| R-04 | **Batas SIM-ASN**: `per_page` maksimum 100, tanpa rate limit, scope `*` tersedia | §7.3, §9, risiko |
| R-05 | **Admin portal login lewat SSO SIM-ASN** (ADR-012) | §3, §5.1, §8 (`hub_admins`) |
| R-06 | **Integrasi platform boleh diubah Admin Aplikasi ber-scope** (ADR-013) | §3, acceptance criteria |
| R-07 | **`jenis` sah**: `pns`, `pppk`, `pppk_pw`; `politisi` difilter | §7.5 |
| R-08 | **HUB menjadi OAuth broker login pengguna aplikasi** (ADR-014) | §7.1b, §7.2, §8 (`oauth_*`) |

---

## 1. Ringkasan

BKPSDM HUB adalah platform integrasi terpusat. Ia menjadi satu-satunya pintu keluar-masuk data antara
aplikasi internal BKPSDM dan sistem eksternal (SIM-ASN, SI-ASN BKN, SOTK, TALENTA, SSO, SMTP, TTE).

**Masalah yang diselesaikan.**

1. Setiap aplikasi BKPSDM saat ini berpotensi menyimpan sendiri URL, token, dan API key sistem lain —
   kredensial tersebar, sulit dirotasi, sulit diaudit.
2. Perubahan API eksternal memaksa perubahan di banyak aplikasi.
3. Tidak ada satu tempat untuk melihat kegagalan sinkronisasi lintas aplikasi.

**Yang bukan tujuan HUB.** HUB bukan database aplikasi, bukan mesin ETL analitik, bukan pengganti
SIM-ASN, dan **bukan layanan penyimpanan berkas**. HUB tidak menyimpan HCDP, IDP, nilai asesmen, atau
data domain lain milik aplikasi terhubung.

**Ukuran keberhasilan.**

| Indikator | Target awal |
|-----------|-------------|
| Kredensial integrasi yang tersimpan di luar HUB | 0 |
| Waktu menambah integrasi REST baru (tanpa kode) | < 30 menit |
| Waktu rotasi kredensial | < 5 menit, tanpa downtime |
| Sinkronisasi gagal tanpa jejak | 0 |
| Aplikasi yang dapat memantau integrasinya sendiri | 100% |

---

## 2. Ruang lingkup

### Termasuk

- Registri aplikasi terhubung dan kredensialnya ke HUB.
- Katalog integrasi, adapter, dan konfigurasi endpoint.
- Pengelolaan kredensial eksternal terenkripsi.
- Pemetaan field dan transformasi data.
- Sinkronisasi tarik/dorong, antrean, retry, idempotensi.
- Webhook masuk dan keluar.
- Portal self-service per aplikasi.
- Monitoring, log, audit.
- Developer portal (dokumentasi kontrak API).

### Tidak termasuk — **dengan keputusan eksplisit**

| Kandidat | Keputusan | Alasan |
|---|---|---|
| Logika bisnis Corpu (HCDP, IDP, LMS, KMS) | **tidak** | milik aplikasi bisnis |
| **Storage / CloudBox** (folder, file, share, multipart, presigned URL) | **dipisah** (R-01) | layanan berkas, bukan integrasi; butuh kuota, antivirus, dan kebijakan retensi sendiri |
| Notification (email/SMS/in-app) | **ditunda** | belum ada kode di v1; bukan penghalang Corpu |
| Document (versi, workflow) | **ditunda** | tumpang tindih dengan Storage |
| Single Sign-On sebagai identity provider | **tidak** | HUB hanya klien SSO; tidak menyimpan password ASN |
| Pelaporan analitik lintas aplikasi | **tidak** | domain data warehouse |

**Konsekuensi Storage dipisah.** HUB v2 tidak memiliki tabel `storage_*`, tidak memiliki route
`/api/v1/storage/*`, dan tidak menyimpan kredensial S3/MinIO aplikasi lain. Corpu menyimpan berkasnya
sendiri. Bila keputusan ini berubah, penambahan bersifat aditif sebagai modul keempat (lihat
`04-spesifikasi-teknis-hub.md` Bagian B.1).

### 2.1 Warisan HUB v1 — apa yang dipertahankan

HUB v2 bukan aplikasi baru dari nol. HUB v1 (PHP) sudah berjalan dan perilakunya mengikat.

| Kapabilitas v1 | Status di v2 | Catatan |
|---|---|---|
| Registri aplikasi + token app-to-app (`/api/v1/apps/token`) | **dipertahankan** | `token_version` untuk pencabutan cepat |
| OAuth delegation ke SIM-ASN (login ASN) | **dipertahankan** | HUB tetap klien SSO, bukan IdP |
| Gateway `/api/v1/sim-asn/*`, `/api/v1/si-asn/*`, `/api/v1/tte/*` | **dipertahankan sebagai alias** | deprecation ≥ 90 hari |
| CRUD integrasi + uji koneksi | **dipertahankan, diperluas** | kini mapping, sync, webhook |
| Audit log gateway | **dipertahankan, diperluas** | kini juga perubahan konfigurasi + diff |
| Storage / CloudBox | **dipisah** | R-01 |
| Notification, Document | **ditunda** | belum ada kode di v1 |

**Utang v1 yang wajib dibayar di v2:** kredensial plaintext, fallback kredensial ke `.env`, tidak ada
mapping/sinkronisasi/idempotensi, tidak ada isolasi `application_id`, dan tidak ada SSRF guard. Rincian
bukti per temuan ada di `04-spesifikasi-teknis-hub.md` Bagian A.3.

---

## 3. Aktor dan hak akses

| Aktor | Deskripsi | Kewenangan |
|-------|-----------|------------|
| **HUB Admin** | Pengelola platform di BKPSDM; login lewat **SSO SIM-ASN** (ADR-012) | registri aplikasi, adapter, kredensial eksternal, konfigurasi global, audit |
| **HUB Operator** | Staf operasional integrasi | memantau job, menjalankan ulang sinkronisasi, melihat log — tidak boleh mengubah kredensial |
| **HUB Auditor** | Pengawas internal | baca-saja seluruh konfigurasi dan audit; tidak melihat plaintext secret |
| **Admin Aplikasi** | Pengelola aplikasi terhubung (mis. admin Corpu) | melihat status, riwayat sinkronisasi, dan error milik aplikasinya sendiri |
| **Service Account Aplikasi** | Identitas mesin aplikasi terhubung | memanggil API HUB sesuai scope |

**Aturan isolasi (ADR-004).** Setiap query pada entitas milik aplikasi wajib difilter
`application_id`. Admin Aplikasi yang mencoba mengakses ID milik aplikasi lain harus mendapat `404`,
bukan `403` — jangan membocorkan keberadaan data.

**Pengecualian yang diputuskan 9 Des 2026 (O-07).** Integrasi milik platform (`application_id NULL`,
mis. SIM-ASN/SOTK/TTE) **boleh diubah** oleh Admin Aplikasi yang memiliki scope `integration:write`,
dengan syarat: setiap perubahan diaudit atas nama aplikasi pelaku, penghapusan tetap wewenang HUB Admin,
kredensial tetap write-only, perubahan memakai `If-Match` (konflik → `409`), dan webhook
`integration.updated` dikirim ke aplikasi pemakai.

**Autentikasi portal (ADR-012).** Admin HUB tidak memakai akun lokal. Login memakai OAuth delegation
SIM-ASN (`authorization_code` + PKCE); identitas SIM-ASN dipetakan ke `hub_admins.sim_asn_user_id`.
Tidak ada kolom password di `hub_admins`. Satu akun `break-glass` disediakan untuk keadaan darurat dan
setiap pemakaiannya diaudit.

---

## 4. Model domain

```
Application ──< ApplicationCredential
     │
     └──< Integration ──< IntegrationEndpoint ──< FieldMapping
               │                │
               │                └──< SyncJob ──< SyncJobItem
               ├──< Credential (terenkripsi)
               ├──< IntegrationConfig (non-rahasia)
               ├──< ValueLookup (peta enumerasi)
               ├──< ResourceRecord (cache kanonis, ada expires_at)
               ├──< WebhookSubscription ──< WebhookDelivery
               └──< IntegrationLog

Adapter (template perilaku: generic_rest | custom)
AuditEvent (lintas entitas, tanpa FK)
```

| Entitas | Makna |
|---------|-------|
| `Application` | Aplikasi terhubung (Corpu, Mutasi & Rotasi, dst.) |
| `Integration` | Satu koneksi ke satu sistem eksternal; `application_id NULL` = milik platform |
| `Adapter` | Perilaku koneksi: `generic_rest` (dikonfigurasi UI) atau `custom` (kode) |
| `Credential` | Rahasia milik integrasi, terenkripsi AES-256-GCM, write-only |
| `SyncJob` | Satu eksekusi sinkronisasi, idempoten dan dapat dilanjutkan |
| `ResourceRecord` | Bentuk kanonis terakhir dari satu record eksternal; **cache**, bukan sistem pencatatan |
| `IntegrationLog` | Metadata panggilan (tanpa body rahasia) untuk diagnosis dan audit teknis |

---

## 5. Kebutuhan fungsional

Penomoran `HUB-FR-xx` dipakai sebagai ID backlog.

### 5.1 Registri aplikasi

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-01 | HUB Admin dapat mendaftarkan aplikasi: kode unik, nama, unit pemilik, deskripsi, status |
| HUB-FR-02 | Sistem menerbitkan `client_id` dan `client_secret` sekali tampil; secret disimpan sebagai hash |
| HUB-FR-03 | Admin dapat mencabut (`revoke`) kredensial; pencabutan berlaku ≤ 60 detik |
| HUB-FR-04 | Setiap kredensial memiliki daftar scope eksplisit, default kosong |
| HUB-FR-05 | Sistem mencatat `last_used_at` per kredensial |
| HUB-FR-06 | Admin portal login lewat SSO SIM-ASN; akun tidak memiliki password lokal kecuali `break-glass` |
| HUB-FR-07 | Akun yang tidak terdaftar di `hub_admins` ditolak dengan pesan yang tidak membocorkan data |
| HUB-FR-08 | Pemakaian akun `break-glass` menghasilkan audit event tersendiri |
| HUB-FR-09 | HUB menjadi OAuth broker login pengguna aplikasi (`authorize`, `callback`, `token`, `users/me`); respons identitas tidak memuat role aplikasi |

### 5.2 Katalog dan adapter

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-10 | Katalog menampilkan adapter yang tersedia beserta versi dan schema konfigurasinya |
| HUB-FR-11 | Adapter `generic_rest` mencakup metode auth: none, api_key (header/query), bearer, basic, oauth2 client_credentials |
| HUB-FR-12 | Form konfigurasi dibangkitkan dari `config_schema` (JSON Schema), bukan halaman hardcode |
| HUB-FR-13 | Adapter `custom` didaftarkan lewat kode dengan `key` tetap, lalu dipilih di UI |
| HUB-FR-14 | Menambah integrasi baru tidak boleh menuntut perubahan pada aplikasi pemakai |

### 5.3 Kredensial dan rahasia

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-20 | Rahasia dienkripsi AES-256-GCM sebelum disimpan; tidak pernah dikembalikan ke klien |
| HUB-FR-21 | Field rahasia bersifat write-only: setelah disimpan, UI hanya menampilkan status dan tanggal rotasi |
| HUB-FR-22 | Rotasi kredensial mendukung masa transisi dua nilai aktif (lama + baru) |
| HUB-FR-23 | Rahasia dilarang muncul di response, log, exception, audit payload, dan bundle frontend |
| HUB-FR-24 | Sistem memperingatkan kredensial yang mendekati kedaluwarsa (H-30, H-7, H-1) |
| HUB-FR-25 | Dekripsi memakai kunci aktif; kunci lama tetap dapat dipakai selama terdaftar di key ring |
| HUB-FR-26 | Perintah `credentials:reencrypt` menulis ulang seluruh rahasia dengan kunci aktif dan mencatat `key_version` baru |

### 5.4 Koneksi dan sinkronisasi

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-30 | Uji koneksi menampilkan hasil per tahap: DNS, TLS, autentikasi, panggilan contoh |
| HUB-FR-31 | Sinkronisasi dapat dijalankan manual, terjadwal, atau dipicu aplikasi |
| HUB-FR-32 | Setiap permintaan sinkronisasi menerima `Idempotency-Key`; kunci yang sama tidak membuat job baru |
| HUB-FR-33 | Job mendukung retry dengan backoff eksponensial dan batas percobaan yang dapat dikonfigurasi |
| HUB-FR-34 | Sinkronisasi besar berjalan asinkron; pemanggil menerima `202 Accepted` + `job_id` |
| HUB-FR-35 | Operator dapat menjalankan ulang job yang gagal tanpa menduplikasi data |
| HUB-FR-36 | Job mencatat jumlah dibaca, dibuat, diperbarui, dilewati, dan gagal |
| HUB-FR-37 | Job menyimpan posisi halaman/kursor sehingga dapat dilanjutkan tanpa mengulang dari awal |

### 5.5 Pemetaan data

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-40 | Pemetaan field didefinisikan per endpoint, dengan arah `inbound`/`outbound` |
| HUB-FR-41 | Transformasi minimal: trim, uppercase/lowercase, tanggal ISO-8601, angka desimal, mapping nilai (lookup), default |
| HUB-FR-42 | Field wajib yang tidak terpetakan memblokir aktivasi integrasi |
| HUB-FR-43 | Pratinjau pemetaan menampilkan contoh hasil dari data nyata (maks 5 baris, field sensitif disamarkan) |

### 5.6 Webhook

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-50 | Aplikasi dapat mendaftarkan URL webhook per event |
| HUB-FR-51 | Pengiriman ditandatangani HMAC-SHA256 (`X-Hub-Signature-256`) dengan secret per langganan |
| HUB-FR-52 | Pengiriman ulang otomatis dengan backoff; setelah batas tercapai, masuk daftar gagal |
| HUB-FR-53 | Penerima wajib membalas `2xx`; `4xx` tidak diulang kecuali `408`/`429` |

### 5.7 Portal aplikasi, monitoring, audit

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-60 | Admin Aplikasi melihat dashboard: status integrasi, tingkat keberhasilan 24 jam, job berjalan |
| HUB-FR-61 | Riwayat sinkronisasi dapat difilter per integrasi, status, dan rentang tanggal |
| HUB-FR-62 | Log menyimpan metadata permintaan/respons, bukan body yang memuat rahasia |
| HUB-FR-63 | Setiap perubahan konfigurasi dan kredensial menghasilkan audit event |
| HUB-FR-64 | Audit mencatat aktor, waktu, aksi, entitas, dan diff — tanpa nilai rahasia |
| HUB-FR-65 | Developer portal menampilkan kontrak API per versi beserta contoh request/response |

### 5.8 Resource kanonis

| ID | Kebutuhan |
|----|-----------|
| HUB-FR-70 | Setiap endpoint `inbound` menyatakan `resource` kanonis yang dihasilkannya |
| HUB-FR-71 | Resource disajikan dari `resource_records` dengan paginasi dan `checksum` per halaman |
| HUB-FR-72 | Record yang melewati `expires_at` tetap disajikan dengan `meta.stale: true`, bukan error |
| HUB-FR-73 | Nilai enumerasi diterjemahkan lewat `value_lookups`, tidak di-hardcode di adapter |
| HUB-FR-74 | Field wajib divalidasi per record; record gagal dicatat di `sync_job_items`, bukan membatalkan seluruh job |
| HUB-FR-75 | `counts.read` dilaporkan terhadap `total` sumber sehingga halaman yang terlewat terdeteksi |

---

## 6. Alur utama

### 6.1 Onboarding aplikasi (HUB Admin)

```
Daftar aplikasi → terbitkan client_id/secret (tampil sekali) → tetapkan scope
→ aplikasi uji token → aktif
```

### 6.2 Menambah integrasi REST (tanpa kode)

```
Pilih adapter generic_rest → isi base_url + auth → simpan kredensial
→ uji koneksi (4 tahap) → petakan field → pratinjau → aktifkan → jadwalkan
```

Bila salah satu tahap gagal, integrasi tetap `draft` dan tidak dapat diaktifkan.

### 6.3 Sinkronisasi yang diminta aplikasi

```
Corpu: POST /integrations/sim-asn/sync  (Idempotency-Key: <uuid>)
HUB  : 202 { job_id }
HUB  : worker → adapter → SIM-ASN → validasi → upsert staging
HUB  : webhook sync.completed → Corpu
Corpu: GET /sync-jobs/{job_id}  atau terima webhook
```

### 6.4 Rotasi kredensial

```
Admin input nilai baru → sistem menyimpan sebagai versi N+1 (status: transisi)
→ uji koneksi dengan versi baru → jika berhasil, versi N dinonaktifkan setelah masa transisi
→ jika gagal, versi N tetap aktif dan versi N+1 ditandai gagal
```

---

## 7. Kontrak API HUB ↔ aplikasi

Versi di URL (`/api/v1`). Perubahan breaking wajib versi baru; `deprecation` diumumkan ≥ 90 hari.

### 7.1 Autentikasi

```
POST /api/v1/apps/token
Content-Type: application/json

{ "grant_type": "client_credentials", "client_id": "…", "client_secret": "…" }

200 { "access_token": "…", "token_type": "Bearer", "expires_in": 3600, "scope": "employees:read" }
```

Path `/api/v1/apps/token` dipertahankan dari HUB v1. `/api/v1/auth/token` sudah dipakai untuk token
pengguna (OAuth delegation) dan **tidak boleh** dipakai ulang untuk token aplikasi.

Setiap permintaan berikutnya:

```
Authorization: Bearer <access_token>
X-Request-Id: <uuid>            # untuk korelasi log
```

Opsional untuk endpoint tulis: `X-Hub-Signature-256: sha256=<hmac(body+timestamp)>` dan
`X-Hub-Timestamp`.

### 7.1b OAuth broker untuk login pengguna aplikasi (ADR-014)

HUB juga menjadi **broker identitas**: aplikasi konsumen (mis. Corpu) tidak memanggil SIM-ASN dan tidak
membangun klien OAuth sendiri. Empat endpoint ini dipertahankan dari v1:

| Metode | Path | Keterangan |
|--------|------|------------|
| GET | `/api/v1/oauth/authorize` | mulai alur; `client_id`, `redirect_uri` terdaftar, `response_type=code`, `state`, `scope`, `code_challenge` (opsional) |
| GET | `/api/v1/auth/callback` | callback SIM-ASN; menukar `code`, membuat/mencari `oauth_users`, lalu redirect ke `redirect_uri` aplikasi dengan `code` HUB + `state` |
| POST | `/api/v1/oauth/token` | tukar authorization code HUB (`client_id`, `client_secret`, `code`, `redirect_uri`, `code_verifier`) |
| GET | `/api/v1/users/me` | profil pemegang token (`id`, `sim_asn_user_id`, `email`, `given_name`, `family_name`, `full_name`, `employee_external_id` bila tersedia) |

Aturan:

1. `state` wajib dan diverifikasi saat callback; authorization code sekali pakai, berumur pendek, disimpan
   sebagai hash (`code_hash`), bukan plaintext.
2. PKCE `S256` didukung; bila `code_challenge` dikirim, `code_challenge_method` wajib (ditegakkan
   constraint database).
3. `redirect_uri` harus persis salah satu yang terdaftar pada `applications`; yang tidak terdaftar
   menghasilkan `400`, bukan redirect.
4. Access token identitas berumur **900 detik** (`identity.jwt.ttl`); refresh token disimpan sebagai hash.
5. Login pertama membuat baris `oauth_users` dari profil SIM-ASN; login berikutnya memakai
   `sim_asn_user_id`.
6. HUB **tidak** mengembalikan role atau otorisasi aplikasi. Role Corpu tetap milik Corpu — HUB hanya
   membuktikan siapa penggunanya.
7. `client_secret` aplikasi disimpan sebagai hash; HUB tidak pernah menampilkannya kembali.
8. `users/me.id` adalah ID pengguna HUB yang stabil dan menjadi kunci pemetaan di aplikasi konsumen;
   `sim_asn_user_id` hanya untuk rekonsiliasi, bukan kunci.
9. `employee_external_id` diisi hanya bila SIM-ASN mengembalikan relasi pegawai. Aplikasi konsumen wajib
   menangani nilai `null` tanpa menggagalkan login.

### 7.2 Endpoint aplikasi

| Metode | Path | Scope | Keterangan |
|--------|------|-------|------------|
| GET | `/api/v1/integrations` | `integration:read` | integrasi yang terlihat oleh aplikasi |
| GET | `/api/v1/integrations/{code}` | `integration:read` | detail + status + kesehatan |
| POST | `/api/v1/integrations/{code}/test` | `integration:test` | uji koneksi |
| POST | `/api/v1/integrations/{code}/sync` | `integration:sync` | mulai sinkronisasi (202) |
| GET | `/api/v1/sync-jobs` | `sync:read` | daftar job, filter `status`, `integration` |
| GET | `/api/v1/sync-jobs/{id}` | `sync:read` | status + hitungan |
| GET | `/api/v1/resources/{resource}` | `<resource>:read` | pertukaran data kanonis; filter `employee_type` |
| GET | `/api/v1/resources/{resource}/{external_id}` | `<resource>:read` | satu record kanonis |
| GET | `/api/v1/reports/usage` | `usage:read` | pemakaian per periode |
| GET | `/api/v1/users/me` | token identitas | profil pemegang token (login pengguna, ADR-014) |

### 7.3 Format pertukaran data

Amplop standar, sama untuk semua resource:

```json
{
  "data": [
    {
      "employee_number": "198001012005011001",
      "full_name": "Budi Santoso",
      "organization_code": "BKPSDM",
      "employment_status": "PNS",
      "source_updated_at": "2026-12-01T08:00:00Z"
    }
  ],
  "meta": {
    "page": 1,
    "per_page": 100,
    "total": 20184,
    "synced_at": "2026-12-09T03:00:00Z",
    "checksum": "sha256:…"
  }
}
```

Aturan:

1. Nama field kanonis berbahasa Inggris `snake_case`; terjemahan dari format sumber dilakukan adapter.
2. Paginasi wajib; `per_page` maksimum **100** (batas SIM-ASN).
3. `checksum` dihitung atas `data` kanonis, untuk mendeteksi perubahan tanpa menarik ulang seluruh set.
4. Parameter `updated_since` didukung bila sistem sumber menyediakannya; jika tidak, HUB menandai
   `full_sync_required: true`.

### 7.4 Webhook keluar

| Event | Kapan |
|-------|-------|
| `sync.completed` | job selesai tanpa error fatal |
| `sync.failed` | job gagal setelah batas retry |
| `credential.expiring` | H-30/H-7/H-1 kedaluwarsa kredensial |
| `integration.degraded` | tingkat keberhasilan < 90% dalam 15 menit |

Payload selalu memuat `event`, `occurred_at`, `application_code`, `integration_code`, `job_id`.

### 7.5 Resource kanonis `employees` — fakta terverifikasi SIM-ASN

Sampel `GET /api/pegawai?per_page=3` diambil 9 Desember 2026 dari
`https://api.sim-asn.bkpsdm.karawangkab.go.id`. Angka dan bentuk di bawah **bukan asumsi**; ini yang
benar-benar dikembalikan sistem.

| Fakta | Nilai | Konsekuensi desain |
|---|---|---|
| Bentuk respons | Laravel paginator (`data`, `current_page`, `last_page`, `total`, `links`, …) | berhenti saat `current_page == last_page`, bukan saat `data` kosong |
| Jumlah record | `total: 20247`, `last_page: 6749` pada `per_page: 3` | rencanakan sinkronisasi ±20 ribu baris, bukan ratusan |
| Kunci identitas | `id` = **UUID** (`934cf6d8-e244-4e17-9555-f67a4dbd64f7`) | `external_id` = `id`, bukan NIP, bukan integer |
| `nip` | **nullable** — record `jenis: "politisi"` bernilai `null` | NIP tidak boleh menjadi kunci maupun field wajib |
| `jenis` | resmi: `pns`, `pppk`, `pppk_pw`; sampel juga memuat `politisi` | Corpu hanya mengonsumsi tiga nilai ASN; `politisi` difilter |
| `skpd`, `unit_kerja` | **nullable** | relasi organisasi harus opsional |
| `tanggal_pensiun` | `null` atau objek `{bup, tanggal_lahir, tanggal_pensiun}` | mapping harus menangani dua bentuk |
| `custom_fields` | `null` atau array `{id,label,value,description}` | `null` dinormalkan menjadi `[]` |
| `photo`, `video_url`, `skpd.logo` | URL media absolut | tidak dipetakan ke kanonis |

**Aturan resource `employees`.**

1. `external_id` dan `full_name` wajib; `employee_number` **tidak** wajib.
2. Record dengan `nip: null` tetap disimpan dan disajikan — membuangnya akan menghilangkan data sah.
3. Nilai `jenis` dipetakan apa adanya ke `employee_type`. Nilai sah: `pns`, `pppk`, `pppk_pw`.
   `politisi` disimpan di HUB tetapi tidak dikonsumsi Corpu.
4. `skpd.id` bertipe integer sementara `skpd.nama`/`singkatan` bertipe teks; keduanya disimpan terpisah,
   tidak digabung menjadi satu kode.
5. `total` dipakai sebagai pembanding hasil akhir (`counts.read` harus mendekati `total`); selisih besar
   menandakan filter atau halaman terlewat.
6. HUB menyediakan filter `?employee_type=pns,pppk,pppk_pw` pada resource `employees`. Corpu wajib
   memakai filter ini; bukan menarik semua jenis lalu membuang `politisi` di sisi Corpu.

Bentuk kanonis lengkap, contoh payload, dan fixture pengujian ada di
`04-spesifikasi-teknis-hub.md` Bagian G.6–G.7b. PRD ini hanya menetapkan **kontrak**, bukan detail
implementasi.

---

## 8. Model data (PostgreSQL)

Ringkasan di bawah adalah kontrak tingkat tabel. **DDL lengkap dan tervalidasi ada di
`04-spesifikasi-teknis-hub.md` Bagian D** (19 tabel, dieksekusi nyata di PostgreSQL 18.7). Bila ada
perbedaan, dokumen 04 yang mengikat.

```sql
-- identitas mesin
applications             (id, code UNIQUE, name, owner_unit, description, status, created_at, updated_at)
application_credentials  (id, application_id FK, name, client_id UNIQUE, secret_hash,
                          scopes JSONB, token_version, expires_at, revoked_at, last_used_at)

-- katalog & integrasi
adapters                 (key PK, name, kind, version, config_schema JSONB, description)
integrations             (id, application_id FK NULL, adapter_key FK, code, name, category,
                          base_url, auth_type, status, timeout_ms, retry_policy JSONB, config JSONB,
                          UNIQUE (application_id, code))
integration_endpoints    (id, integration_id FK, code, method, path, direction, resource,
                          pagination JSONB, request_schema JSONB, response_schema JSONB)
field_mappings           (id, endpoint_id FK, source_path, target_path, transform,
                          is_required, default_value)
value_lookups            (id, integration_id FK, name, mapping JSONB)

-- rahasia (tanpa kolom plaintext, tanpa kolom nonce terpisah)
credentials              (id, integration_id FK, slot, ciphertext BYTEA, key_version TEXT,
                          status, not_before, expires_at, rotated_at, last_used_at,
                          UNIQUE (integration_id, slot, status))

-- sinkronisasi
sync_jobs                (id, integration_id FK, endpoint_code, direction, status, priority,
                          idempotency_key, requested_by, params JSONB, attempt, counts JSONB,
                          cursor JSONB, started_at, finished_at, error_code, error_message)
sync_job_items           (id BIGSERIAL, sync_job_id FK, external_id, status, error_message)
resource_records         (id, integration_id FK, resource, external_id, payload JSONB, checksum,
                          source_updated_at, synced_at, expires_at,
                          UNIQUE (integration_id, resource, external_id))

-- webhook
webhook_subscriptions    (id, application_id FK, event, target_url, secret_ciphertext BYTEA, active)
webhook_deliveries       (id, subscription_id FK, event, payload JSONB, attempts,
                          response_code, status, next_attempt_at, delivered_at)

-- observability
integration_logs         (id BIGSERIAL, application_id, integration_id, correlation_id, phase,
                          request_meta JSONB, response_meta JSONB, duration_ms, status, created_at)
audit_events             (id BIGSERIAL, actor_type, actor_id, action, target_type, target_id,
                          changes JSONB, ip INET, correlation_id, created_at)

-- admin portal (ADR-012): identitas dari SSO SIM-ASN, password hanya untuk break-glass
hub_admins               (id, sim_asn_user_id UNIQUE NULL, email, display_name, role, status,
                          password_hash NULL, is_break_glass, last_login_at, created_at, updated_at,
                          CHECK (break-glass XOR SSO))

-- identity broker untuk login pengguna aplikasi (ADR-014)
oauth_users              (id, sim_asn_user_id UNIQUE NOT NULL, email, given_name, family_name,
                          display_name, employee_external_id NULL, status, last_login_at,
                          created_at, updated_at)
oauth_authorization_codes (id, application_id FK, user_id FK, code_hash UNIQUE, redirect_uri,
                          scopes TEXT[], code_challenge NULL, code_challenge_method NULL,
                          expires_at, used_at, created_at, CHECK (PKCE berpasangan))
oauth_refresh_tokens     (id BIGSERIAL, user_id FK, token_hash UNIQUE, expires_at, revoked_at,
                          created_at)
```

Indeks minimum: `sync_jobs(integration_id, created_at DESC)`,
`integration_logs(application_id, created_at DESC)`, `audit_events(target_type, target_id)`, dan
`sync_jobs(integration_id, idempotency_key)` unik parsial.

**Tiga aturan skema yang tidak boleh dilanggar.**

1. Tidak ada kolom rahasia di `integrations.config`. Nilai rahasia hanya di `credentials.ciphertext`.
2. `integrations.application_id NULL` berarti milik platform (SIM-ASN, SOTK, TTE); hanya dapat dibaca
   aplikasi lain, tidak dapat diubah.
3. `audit_events` tidak memiliki foreign key ke entitas — audit tidak boleh hilang saat entitas dihapus.

---

## 9. Keamanan kredensial

**ADR-010 — enkripsi langsung dengan `crypt::Encrypter` (diterima 9 Des 2026).**

```
APP_KEY            (env / secret manager, 32 byte)  ──┐
APP_PREVIOUS_KEYS  (env, daftar kunci lama)         ──┤ key ring
                                                       ▼
                            crypt::Encrypter(Cipher::Aes256Gcm)
                                                       │
                                                       ▼
                     credentials.ciphertext (BYTEA) + key_version (TEXT)
```

Tidak ada DEK per baris dan tidak ada kripto kustom di luar `seal`/`open`. Framework sudah menyediakan
nonce acak per enkripsi, tag autentikasi GCM, dan key ring untuk rotasi.

| Aspek | Ketentuan |
|-------|-----------|
| Algoritma | AES-256-GCM (`Cipher::Aes256Gcm`), nonce acak per enkripsi, tag terverifikasi saat dekripsi |
| Penyimpanan kunci | `APP_KEY` + `APP_PREVIOUS_KEYS` di env/secret manager, bukan database |
| Versi kunci | `key_version` = 8 hex pertama `SHA-256(kunci)`; dipakai untuk audit rotasi, bukan rahasia |
| Rotasi | isi `APP_PREVIOUS_KEYS` → jalankan `credentials:reencrypt` → buang kunci lama setelah semua baris memakai versi baru |
| Dekripsi | hanya di memori, hanya di dalam adapter; tidak pernah di-cache ke disk |
| Tampilan | write-only; tidak ada endpoint baca plaintext, termasuk untuk HUB Admin |
| Log | metadata saja; body yang memuat rahasia tidak disimpan |

**Properti yang wajib dibuktikan dengan uji.**

1. Dua enkripsi nilai identik menghasilkan ciphertext berbeda.
2. Ciphertext yang diubah satu bit gagal didekripsi.
3. Dekripsi dengan kunci lama berhasil selama kunci itu masih ada di `APP_PREVIOUS_KEYS`.
4. `key_version` berubah setelah `credentials:reencrypt`.
5. Tidak ada respons API, log, atau bundle frontend yang memuat plaintext rahasia.

**Perlindungan SSRF.** Endpoint yang diisi admin adalah input tidak tepercaya:

1. Hanya `https` (kecuali `localhost` di lingkungan development).
2. Tolak alamat privat/loopback/link-local (`10/8`, `172.16/12`, `192.168/16`, `127/8`, `169.254/16`,
   `100.64/10`, `::1`, `fc00::/7`, `fe80::/10`).
3. Resolusi DNS diperiksa ulang **setelah** resolve, bukan hanya string host; koneksi dipin ke IP hasil
   validasi untuk mencegah DNS rebinding.
4. Redirect tidak diikuti.
5. Timeout koneksi dan total wajib ada.

**Batas lain.** Rate limit per aplikasi (default 60 req/menit), ukuran body maksimum 10 MB, dan
`per_page` maksimum 100 (mengikuti batas SIM-ASN).

---

## 10. Kebutuhan non-fungsional

| ID | Aspek | Target |
|----|-------|--------|
| HUB-NFR-01 | Ketersediaan | 99,5% per bulan |
| HUB-NFR-02 | Latensi baca konfigurasi | p95 < 300 ms |
| HUB-NFR-03 | Throughput sinkronisasi | ≥ 500 record/detik per worker |
| HUB-NFR-04 | Job sukses menerima webhook | < 5 detik setelah selesai |
| HUB-NFR-05 | Retensi log | 90 hari (dapat dikonfigurasi) |
| HUB-NFR-06 | Retensi audit | ≥ 5 tahun |
| HUB-NFR-07 | RPO / RTO | 15 menit / 2 jam |
| HUB-NFR-08 | Skala | 20 aplikasi, 50 integrasi, 10 juta baris log/tahun |

---

## 11. Acceptance criteria

| ID | Kriteria |
|----|----------|
| HUB-AC-01 | Menambah integrasi REST baru selesai tanpa mengubah kode dan tanpa build ulang |
| HUB-AC-02 | Tidak ada string kredensial yang dapat ditemukan pada response API, log, atau bundle frontend |
| HUB-AC-03 | Admin Aplikasi A tidak dapat membaca/mengubah entitas milik Aplikasi B (diuji pada setiap endpoint) |
| HUB-AC-04 | Rotasi kredensial tidak menghasilkan downtime; versi lama tetap dipakai sampai versi baru terbukti |
| HUB-AC-05 | Permintaan sinkronisasi dengan `Idempotency-Key` sama tidak membuat job kedua |
| HUB-AC-06 | Job gagal dapat dijalankan ulang tanpa duplikasi baris |
| HUB-AC-07 | Endpoint privat/loopback ditolak pada uji koneksi |
| HUB-AC-08 | Mengubah konfigurasi menghasilkan tepat satu audit event dengan diff |
| HUB-AC-09 | Webhook yang gagal dikirim ulang sesuai kebijakan dan tercatat |
| HUB-AC-10 | Pencabutan kredensial berlaku < 60 detik |
| HUB-AC-11 | Tidak ada tabel, route, atau scope `storage:*` di HUB v2 |
| HUB-AC-12 | Record SIM-ASN dengan `nip: null` dan `skpd: null` tetap masuk resource `employees` |
| HUB-AC-13 | Sinkronisasi `employees` berhenti tepat di `current_page == last_page`, dan `counts.read` dilaporkan terhadap `total` |
| HUB-AC-14 | `credentials:reencrypt` mengganti `key_version` seluruh baris tanpa downtime |
| HUB-AC-15 | Admin HUB login lewat SSO SIM-ASN; tidak ada akun berpassword lokal selain `break-glass` |
| HUB-AC-16 | Admin Aplikasi ber-scope dapat mengubah integrasi platform, dan perubahannya tercatat di audit atas nama aplikasi |
| HUB-AC-17 | Perubahan bersamaan pada integrasi platform menghasilkan `409`, bukan saling menimpa |
| HUB-AC-18 | `GET /resources/employees?employee_type=pns,pppk,pppk_pw` tidak mengembalikan record `politisi` |
| HUB-AC-19 | Tidak ada permintaan SIM-ASN dengan `per_page` > 100 |
| HUB-AC-20 | Login pengguna aplikasi berhasil lewat `authorize → callback → token → users/me`; `state` salah ditolak |
| HUB-AC-21 | `users/me` tidak pernah memuat role atau scope aplikasi; `id` stabil antar-login |
| HUB-AC-22 | `employee_external_id` boleh `null` dan aplikasi konsumen tetap mendapat respons `200` |

---

## 12. Fase implementasi

| Fase | Isi | Prasyarat |
|------|-----|-----------|
| 1 | Registri aplikasi, autentikasi `client_credentials`, RBAC, audit dasar | – |
| 2 | Adapter `generic_rest`, konfigurasi berbasis schema, enkripsi kredensial, uji koneksi 4 tahap | Fase 1 |
| 3 | Endpoint, pemetaan field, sinkronisasi + antrean + idempotensi, resource `employees` | Fase 2 |
| 4 | Webhook, portal self-service, monitoring, developer portal | Fase 3 |
| 5 | Adapter `custom` SIM-ASN/SI-ASN/TTE dengan fixture nyata, hardening, uji beban | Fase 4 |

**Tidak ada fase Storage.** Modul CloudBox tidak masuk roadmap HUB v2 (R-01).

Integrasi SIM-ASN untuk Corpu baru dapat berjalan setelah Fase 3 selesai. Adapter `sim_asn` boleh
dikerjakan lebih awal sebagai Fase 3b bila fixture nyata sudah tersedia — fixture itu kini ada.

---

## 13. Risiko

| Risiko | Dampak | Mitigasi |
|--------|--------|----------|
| `laravel-rust` masih `0.x` | breaking change antar rilis | pin versi, `Cargo.lock`, uji upgrade terpisah |
| Dataset SIM-ASN campuran ASN/non-ASN dan `nip` nullable | data kotor masuk Corpu | `external_id` UUID sebagai kunci, filter `jenis`, `employee_number` opsional |
| 20.247 record dengan `per_page` maksimum 100 | sinkronisasi ±203 halaman per siklus penuh | jadwalkan inkremental, ukur throughput, gunakan resume cursor |
| Kebijakan retensi data pribadi ASN belum ada | risiko kepatuhan | tetapkan sebelum Fase 3 selesai (O-05 dokumen 04) |
| Secret bocor lewat log debug | insiden keamanan | redaksi otomatis di layer log, uji otomatis pemindaian secret |
| Admin salah konfigurasi endpoint | SSRF / data salah | allowlist SSRF, uji koneksi wajib, status `draft` |
| HUB menjadi titik tunggal kegagalan | aplikasi terhenti | cache konfigurasi, retry, mode degradasi baca-saja (`stale: true`) |

**Risiko yang sudah turun.** "API SIM-ASN belum tersedia/terdokumentasi" tidak lagi berlaku: kontrak
`/oauth/token` (`client_credentials`) dan `/api/pegawai` sudah terverifikasi dari kode v1 dan respons
nyata 9 Des 2026.

---

## 14. Aturan wajib untuk AI coding agent

1. Tidak ada URL, token, API key, password, atau secret integrasi di source code atau `.env`.
2. `.env` hanya untuk bootstrap: `DATABASE_URL`, `APP_KEY`, `APP_PREVIOUS_KEYS`, signing key.
3. Semua integrasi eksternal melalui adapter dengan kontrak seragam.
4. Tidak ada endpoint yang mengembalikan plaintext rahasia.
5. Setiap query entitas milik aplikasi difilter `application_id`.
6. Setiap operasi tulis menghasilkan audit event.
7. Sinkronisasi wajib idempoten.
8. Form konfigurasi dibangkitkan dari schema, bukan hardcode per sistem.
9. Modul tidak mengakses tabel modul lain secara langsung.
10. Setiap endpoint baru wajib punya acceptance test, termasuk kasus isolasi antar aplikasi.
11. UI memakai BKPSDM UI Kit sesuai `01-design-system.md`; tidak ada hex atau Tailwind.
12. Keputusan pada `00-keputusan-arsitektur.md` bagian "terbuka" tidak boleh diisi asumsi.
13. Jangan membuat modul Storage/CloudBox di HUB v2 (R-01).
14. Jangan menandai field `employee_number` sebagai wajib; `nip` boleh `null`.
15. Jangan menambah kolom `nonce` atau `dek_wrapped`; nonce sudah di dalam ciphertext `Encrypter`.
16. Autentikasi portal HUB memakai SSO SIM-ASN; jangan menambah login password lokal. Hanya akun
    `break-glass` yang diizinkan, dan pemakaiannya wajib diaudit.
17. Jangan mengirim `per_page` > 100 ke SIM-ASN.
18. Jangan mengonsumsi `employee_type = 'politisi'` di Corpu.
