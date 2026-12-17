# PRD — Karawang Corpu

**Corporate University Kabupaten Karawang**

| | |
|---|---|
| Versi | 1.1 |
| Tanggal | 9 Desember 2026 |
| Status | Draft untuk validasi |
| Prasyarat | `00-keputusan-arsitektur.md` (ADR-001…014) |
| Dokumen terkait | `02-prd-bkpsdm-hub.md`, `04-spesifikasi-teknis-hub.md` |

**Revisi 1.0 → 1.1 (9 Des 2026).** PRD ini diselaraskan dengan kontrak HUB yang sudah terverifikasi.
Empat koreksi yang mengubah model data dan perilaku:

| # | Koreksi | Dampak |
|---|---|---|
| C-01 | Identitas pegawai memakai `external_id` (UUID SIM-ASN), **bukan NIP** | `employees` berubah; NIP menjadi atribut opsional |
| C-02 | `nip` boleh `null`; `skpd`/`unit_kerja` boleh `null` | relasi organisasi wajib opsional di UI dan query |
| C-03 | Hanya `pns`, `pppk`, `pppk_pw` yang dikonsumsi; `politisi` difilter | filter wajib di setiap tarikan data |
| C-04 | Berkas disimpan di object storage Corpu sendiri, bukan HUB | ADR-011; tidak ada modul Storage di HUB |
| C-05 | Login pengguna memakai **SSO SIM-ASN melalui HUB** (OAuth broker) | ADR-014; Corpu tidak membangun klien OAuth sendiri |

---

## 1. Ringkasan

Karawang Corpu adalah aplikasi manajemen pengembangan kompetensi ASN, bukan sekadar LMS. LMS adalah
salah satu komponennya.

**Prinsip dasar.** Pengembangan kompetensi dimulai dari kebutuhan dan sasaran organisasi, diturunkan
menjadi kebutuhan unit kerja, diterjemahkan menjadi rencana individu, dilaksanakan melalui tiga metode
pembelajaran, lalu dievaluasi dampaknya terhadap kinerja dan pelayanan publik.

**Konsekuensi desain.** Karyawan tidak memilih pelatihan lebih dulu. Organisasi mengidentifikasi
tantangan dan kebutuhan kompetensi; individu menerima rencana pengembangan yang relevan dengan
pekerjaannya.

---

## 2. Legenda sumber ketentuan

Dokumen ini mencampur dua jenis pernyataan. Keduanya **tidak boleh** disamakan.

| Penanda | Arti |
|---------|------|
| **[LAN]** | Bersumber dari Keputusan Kepala LAN 306/2024, 604/2025, atau 605/2025 |
| **[Desain]** | Rekomendasi rancangan aplikasi; belum tentu menjadi keputusan Pemkab |

Implementasi tidak boleh mengklaim nomenklatur **[Desain]** sebagai kewajiban regulasi.

**Rujukan regulasi.**

| Dokumen | Peran dalam sistem |
|---------|--------------------|
| LAN 306/2024 | Tata kelola, struktur Corpu, integrasi pembelajaran, evaluasi program & pascaprogram |
| LAN 604/2025 | Rencana pengembangan kompetensi tingkat instansi (**HCDP**) |
| LAN 605/2025 | Rencana pengembangan kompetensi pegawai / **IDP**, dialog kinerja triwulanan |

Istilah **HCDP** dipakai sebagai nama lokal untuk Rencana Pengembangan Kompetensi Tingkat Instansi.

---

## 3. Ruang lingkup

### Termasuk

- Referensi strategis (sasaran pembangunan, program prioritas, Renstra) sebagai data, bukan proses.
- Diagnosis dan rencana kompetensi tingkat instansi (HCDP).
- Profil kompetensi pegawai, self-assessment, gap analysis, dialog kinerja, IDP.
- Konsolidasi kebutuhan menjadi portofolio program pembelajaran.
- Penyelenggaraan pembelajaran: experiential, social, formal.
- Pencatatan aktivitas pembelajaran di luar LMS (mentoring, penugasan, proyek).
- Evaluasi tiga tingkat dan maturitas Corpu.
- Manajemen pengetahuan dan komunitas keahlian.
- Dashboard dan pelaporan.

### Tidak termasuk

- Penyusunan RPJMD/RKPD/Renstra. **[LAN + ADR-006]** Data ini sudah dipetakan dan hanya diimpor.
- Peran, akun, atau persetujuan Bappeda/Bapperida. **[ADR-006]**
- Pengelolaan data induk ASN dan SOTK — sumbernya SIM-ASN/SOTK melalui HUB. **[ADR-009]**
- Pengelolaan kredensial dan koneksi sistem eksternal — wewenang BKPSDM HUB. **[ADR-001]**
- Penyimpanan berkas di BKPSDM HUB — Corpu memakai object storage sendiri. **[ADR-011]**
- Penggajian, hukuman disiplin, dan administrasi kepegawaian lain.

---

## 4. Aktor dan kewenangan

| Aktor | Kewenangan utama |
|-------|------------------|
| **Dewan Pengarah Pembelajaran** | Menetapkan arah pembelajaran dan HCDP sesuai kewenangan **[LAN]** |
| **CLO / BKPSDM** | Koordinasi, konsolidasi lintas OPD, pengendalian mutu, pelaporan |
| **CGS / Koordinator Kelompok Keahlian** | Verifikasi kebutuhan kompetensi per rumpun keahlian **[LAN]** |
| **Kelompok Keahlian** | Narasumber, mentor, penyusun materi, verifikasi teknis kompetensi |
| **Kepala OPD** | Validasi kebutuhan unit dan dukungan pengembangan pegawai |
| **Pengelola Pembelajaran OPD** | Mengumpulkan usulan, mengelola IDP di unitnya |
| **Atasan Langsung** | Review self-assessment, dialog kinerja, persetujuan IDP **[LAN 605]** |
| **Pegawai ASN** | Self-assessment, penyusunan IDP, pelaksanaan pembelajaran |
| **Pengelola Pembelajaran** | Menyusun program, kelas, jadwal, penilaian, sertifikat |
| **Admin Sistem** | Pengguna, role, master data, konfigurasi |

**Pemisahan tugas yang wajib dijaga.** Satu orang tidak boleh menjadi penyusun **dan** penyetuju HCDP
pada unit yang sama. Atasan langsung tidak boleh menyetujui IDP miliknya sendiri.

**Autentikasi pengguna (ADR-014).** Corpu memakai **SSO SIM-ASN melalui HUB**. Corpu adalah OAuth
client HUB; HUB yang berdelegasi ke SIM-ASN. Pengguna login dengan kredensial SIM-ASN, tetapi password
tidak pernah melewati atau disimpan Corpu.

```
Browser → Corpu /auth/login
        → 302 HUB /api/v1/oauth/authorize (client_id=corpu, PKCE S256, state)
        → HUB 302 SIM-ASN /oauth/authorize → login SIM-ASN
        → HUB /api/v1/auth/callback → HUB 302 Corpu /auth/callback?code=…&state=…
        → Corpu server POST HUB /api/v1/oauth/token → access token identitas (TTL 900 dtk)
        → Corpu GET HUB /api/v1/users/me → buat sesi lokal
```

Aturan: PKCE `S256` dan `state` wajib; token HUB tidak pernah dikirim ke browser; sesi Corpu memakai
cookie `HttpOnly; Secure; SameSite=Lax`; **otorisasi tetap lokal** (role Corpu), bukan dari HUB; login
baru gagal dengan pesan jelas bila HUB/SIM-ASN mati, tetapi sesi berjalan tetap sah sampai kedaluwarsa.

**Pemetaan ke pegawai.** `users/me.id` adalah kunci login. Bila `employee_external_id` dikembalikan,
Corpu langsung menautkan akun ke `employees.external_id`. Bila `null`, akun tetap dapat login tetapi
belum terhubung ke IDP; Admin Corpu menautkannya sekali melalui pencarian NIP. Login tidak boleh gagal
hanya karena relasi pegawai tidak tersedia di SIM-ASN.

---

## 5. Modul dan menu

Empat domain; modul berada dalam satu aplikasi (modular monolith, ADR-003).

### A. Strategic Competency Management

`Referensi Strategis` (impor sasaran/program) · `Kebutuhan Kompetensi` · `Peta Kompetensi OPD` ·
`HCDP` · `Analisis Kebutuhan Pembelajaran` · `Portofolio Pembelajaran` · `Perencanaan Anggaran`

### B. Individual Competency Management

`Profil Kompetensi` · `Standar Kompetensi Jabatan` · `Self-Assessment` · `Gap Analysis` ·
`Dialog Kinerja` · `IDP` · `Penyesuaian Karier`

### C. Integrated Learning Management

`Katalog Program` · `Kurikulum` · `Learning Academy` · `Kalender` · `Kelas & Peserta` ·
`Penilaian` · `Sertifikasi & RPL` · `Experiential Tracking` · `Coaching & Mentoring` ·
`Knowledge Repository` · `Community of Practice`

### D. Shared Platform Services

`Master Data` · `Workflow & Approval` · `Notifikasi` · `Pelaporan` · `Audit Trail` · `Integrasi (via HUB)`

### Struktur menu

| Menu utama | Submenu |
|------------|---------|
| Dashboard | Kabupaten · OPD · Saya |
| Referensi Strategis | Sasaran Pembangunan · Program Prioritas · Renstra OPD · Arah Pembelajaran |
| Competency Planning | Kebutuhan Kompetensi · Peta Kompetensi · HCDP · Target Tahunan |
| Individual Development | Profil · Self-Assessment · Gap · Dialog Kinerja · IDP |
| Learning Portfolio | Program · Kurikulum · Academy · Kalender |
| Learning Management | Kelas · Peserta · Pengajar · Asesmen · Sertifikat |
| Knowledge | Repository · Praktik Baik · Knowledge Sharing |
| Community | Community of Practice · Kelompok Keahlian · Coaching · Mentoring |
| Evaluation | Program · Individu · Pascaprogram · Dampak · Maturitas |
| Reporting | Kompetensi · IDP · Program · Kinerja Corpu |
| Administration | Pengguna · Role · Workflow · Master Data · Audit |

---

## 6. Proses inti

### 6.1 Referensi strategis (menggantikan proses Bappeda)

**Tujuan.** Menyediakan konteks strategis tanpa menduplikasi pekerjaan perencanaan.

```
Impor/terima data sasaran & program → validasi format → tandai sumber & tanggal berlaku
→ tersedia sebagai referensi untuk pemetaan kebutuhan kompetensi
```

Aturan **[ADR-006]**:

1. Tidak ada aktor Bappeda, tidak ada langkah persetujuan.
2. Data bersifat rujukan; perubahan berasal dari hulu.
3. Setiap baris menyimpan `source`, `source_version`, `effective_from`.
4. Menonaktifkan sasaran lama tidak boleh memutus rantai histori HCDP yang sudah ditetapkan.

### 6.2 HCDP — rencana kompetensi tingkat instansi

**Tujuan.** Menetapkan kompetensi yang harus dimiliki organisasi untuk mencapai sasaran strategisnya.

```
1. OPD melengkapi profil unit, tugas fungsi, sasaran kinerja
2. OPD mengidentifikasi kebutuhan kompetensi (Core / Generic / Technical)
3. OPD mengusulkan kebutuhan pembelajaran berdasarkan kondisi pegawai
4. Kelompok Keahlian memverifikasi (teknis & kelayakan)
5. CLO/BKPSDM mengonsolidasikan seluruh OPD
6. CLO menyusun rancangan HCDP
7. Dewan Pengarah menetapkan
8. HCDP berlaku; perubahan melalui amandemen
```

**Keluaran.** Dokumen HCDP, peta kebutuhan per OPD, prioritas pengembangan, daftar kebutuhan strategis,
target per tahun.

**Pemisahan jenis kompetensi.**

| Jenis | Sifat | Contoh |
|-------|-------|--------|
| Core | Wajib seluruh ASN | Integritas, orientasi pelayanan publik |
| Generic | Umum sesuai peran | Kepemimpinan, manajemen perubahan |
| Technical | Sesuai bidang tugas | Manajemen proyek infrastruktur, analisis pendapatan daerah |

Contoh pemetaan bersifat ilustrasi, bukan daftar resmi.

### 6.3 IDP — rencana pengembangan individu

**Tujuan.** Setiap pegawai memiliki rencana yang relevan dengan jabatan, pekerjaan, sasaran kinerja,
dan rencana karier.

```
1. Pegawai: self-assessment terhadap standar kompetensi jabatan
2. Atasan: review hasil, identifikasi gap terhadap target kinerja
3. Pegawai + Atasan: dialog kinerja
4. Sistem: menyusun draf IDP dari kesepakatan
5. CGS + CLO: verifikasi dan rekapitulasi kebutuhan
6. CLO: konsolidasi menjadi kebutuhan unit / lintas OPD / strategis
7. IDP disetujui dan menjadi dasar pelaksanaan
8. Evaluasi triwulanan melalui dialog kinerja **[LAN 605]**
```

**Isi IDP.**

| Elemen | Keterangan |
|--------|------------|
| Identitas | NIP (opsional), nama, jabatan (opsional), OPD (opsional) |
| Standar kompetensi | Kompetensi yang dipersyaratkan jabatan |
| Kompetensi saat ini | Self-assessment dan/atau asesmen |
| Target | Tingkat yang diharapkan |
| Gap | Selisih kondisi dengan target |
| Sasaran kinerja | Kinerja yang didukung |
| Prioritas | Urutan pengembangan |
| Metode | Experiential / Social / Formal |
| Rencana waktu | Periode pelaksanaan |
| Hasil | Capaian kompetensi |
| Evaluasi | Dampak terhadap kinerja |

**Aturan kritis.** Self-assessment **bukan** hasil asesmen tervalidasi. Setiap nilai kompetensi wajib
menyimpan `sumber` (`self`, `atasan`, `asesmen`, `sertifikat`, `rpl`), `metode`, dan `status_validasi`.
Sistem tidak boleh menampilkan nilai self-assessment seolah setara asesmen.

**IDP adalah dokumen hidup.** Dapat disesuaikan setelah dialog kinerja triwulanan atau perubahan
pekerjaan. Versi lama tetap tersimpan.

### 6.4 Konsolidasi portofolio pembelajaran

Dua sumber kebutuhan digabung, tidak boleh berjalan sendiri-sendiri:

- Kebutuhan strategis organisasi dari HCDP.
- Kebutuhan individu dari IDP.

```
Kumpulkan usulan → kelompokkan per kompetensi/tema → tandai dapat diselenggarakan internal
→ identifikasi kebutuhan lintas OPD → identifikasi kebutuhan pihak eksternal
→ tentukan metode → hitung anggaran & sumber daya → susun kalender → tetapkan portofolio
```

Setiap program wajib menyimpan rantai penelusuran:

```
Program → Kompetensi → Kebutuhan OPD/IDP → Sasaran Kinerja → Sasaran Pembangunan
```

Program tanpa rantai penelusuran yang lengkap tidak dapat diajukan ke penetapan.

### 6.5 Penyelenggaraan pembelajaran

Tiga metode, dengan perlakuan pencatatan berbeda. **[LAN 605]**

| Metode | Bentuk | Pencatatan |
|--------|--------|-----------|
| Experiential | Penugasan, proyek perubahan, praktik kerja, benchmarking | bukti penugasan + validasi atasan |
| Social | Coaching, mentoring, knowledge sharing, community of practice | log sesi + validasi mentor/atasan |
| Formal | Pelatihan klasikal, e-learning, pendidikan, sertifikasi | LMS: kehadiran, penyelesaian, nilai |

**Aturan.** Aktivitas di luar LMS tetap harus tercatat lengkap dengan bukti dan validator. LMS bukan
satu-satunya jalur pencatatan.

### 6.6 Evaluasi

Tiga tingkat:

| Tingkat | Yang diukur | Sumber |
|---------|-------------|--------|
| Pembelajaran | Kehadiran, penyelesaian, nilai, capaian belajar | LMS & catatan aktivitas |
| Individu | Peningkatan kompetensi & penerapan | asesmen, dialog kinerja triwulanan **[LAN 605]** |
| Organisasi | Kontribusi terhadap kinerja OPD dan sasaran pembangunan | SKP, indikator OPD |

Evaluasi penyelenggaraan Corpu **[LAN 306]**: evaluasi program (kematangan penyelenggaraan) dan evaluasi
pascaprogram (dampak), dengan tujuh elemen maturitas:

1. Struktur ASN Corpu
2. Manajemen Pengetahuan
3. Forum Pembelajaran
4. Sistem Pembelajaran
5. Strategi Pembelajaran
6. Teknologi Pembelajaran
7. Integrasi Pembelajaran

Masing-masing dinilai pada skala 1–5 dengan bukti, bukan sekadar angka mandiri.

### 6.7 Manajemen pengetahuan

Kontribusi pegawai → kurasi oleh Kelompok Keahlian → publikasi → penggunaan ulang.
Setiap artikel menyimpan penulis, unit, kompetensi terkait, status kurasi, dan tanggal berlaku.
Pengetahuan yang sudah kedaluwarsa ditandai, tidak dihapus.

---

## 7. State machine

### 7.1 HCDP

```
draft ──ajukan──> diajukan ──verifikasi CGS──> terverifikasi
                      │                            │
                      └──kembalikan──> draft       └──konsolidasi CLO──> final
                                                          │
                                                          └──tetapkan Dewan Pengarah──> berlaku
                                                                                        │
                                                                        amandemen ──────┘
```

Transisi hanya oleh aktor yang berwenang. `berlaku` bersifat **immutable**; perubahan membuat versi baru
dengan `supersedes_id`.

### 7.2 IDP

```
draft ──self-assessment──> dinilai ──review atasan──> direview
   │                                                    │
   └──dialog kinerja──> disepakati ──verifikasi CGS/CLO──> terverifikasi
                              │                              │
                              │                              └──setujui──> berjalan
                              │                                              │
                              └──revisi──> draft              evaluasi triwulan ──> selesai
```

Penolakan wajib menyertakan alasan yang terbaca oleh pemilik IDP. Setiap transisi dicatat di audit.

---

## 8. Aturan bisnis

| ID | Aturan |
|----|--------|
| COR-R01 | IDP bukan fitur tambahan LMS; ia pusat proses bisnis dan tetap ada bila LMS dimatikan |
| COR-R02 | Setiap program pembelajaran harus dapat ditelusuri ke kompetensi, kebutuhan, kinerja, dan sasaran pembangunan |
| COR-R03 | Tidak semua gap harus menjadi pelatihan; sistem merekomendasikan metode, bukan memaksa formal learning |
| COR-R04 | Data kompetensi milik bersama: OPD mengelola kebutuhannya, BKPSDM mengonsolidasi |
| COR-R05 | Keberhasilan tidak diukur dari jumlah peserta/jam/sertifikat saja |
| COR-R06 | Sistem hanya merekomendasikan; validasi dan penetapan tetap oleh pejabat berwenang |
| COR-R07 | HCDP yang berlaku tidak diedit langsung — gunakan amandemen |
| COR-R08 | Self-assessment tidak pernah berstatus tervalidasi tanpa asesmen/verifikasi |
| COR-R09 | Capaian dapat diakui melalui RPL sesuai ketentuan, dengan bukti dan validator |
| COR-R10 | Data ASN dan struktur organisasi tidak diedit di Corpu — sinkron dari HUB |
| COR-R11 | Satu kompetensi dapat dimiliki banyak jabatan; standar kompetensi jabatan berversi |
| COR-R12 | Menonaktifkan master data tidak boleh memutus histori IDP/HCDP yang sudah berjalan |

---

## 9. Model data inti

```
users                  (id, hub_user_id UNIQUE, sim_asn_user_id NULL, employee_id NULL,
                        email, full_name, status, last_login_at)   -- identitas login (ADR-014)
roles                  (id, code, name)                            -- otorisasi lokal Corpu
role_user              (role_id, user_id)
sessions               (id, user_id, ip, user_agent, last_activity_at)

strategic_goals        (id, code, name, description, source, source_version, effective_from, active)
priority_programs      (id, strategic_goal_id, code, name, opd_id, source, effective_from)
organizations          (id, code, name, parent_id, type, synced_at)          -- dari SOTK
positions              (id, code, name, organization_id, synced_at)          -- dari SOTK
employees              (id, external_id UNIQUE, employee_number NULL, employee_type, full_name,
                        position_id NULL, organization_id NULL, employment_status, synced_at)
competencies           (id, code, name, type[core|generic|technical], description, active)
competency_indicators  (id, competency_id, code, description, level)
competency_levels      (id, competency_id, level, descriptor)
job_competency_stds    (id, position_id, competency_id, required_level, version, effective_from)
employee_competencies  (id, employee_id, competency_id, level, source, method,
                        validation_status, assessed_at, evidence_ref)
hcdp                   (id, year, version, status, supersedes_id, approved_by, approved_at)
hcdp_items             (id, hcdp_id, organization_id, competency_id, priority,
                        rationale, strategic_goal_id)
hcdp_targets           (id, hcdp_item_id, year, target_participants, target_level)

idp                    (id, employee_id, period_year, version, status, supervisor_id,
                        approved_at)
idp_items              (id, idp_id, competency_id, current_level, target_level, gap,
                        priority, method, plan_start, plan_end, performance_goal)
performance_dialogs    (id, employee_id, supervisor_id, period, held_at, notes, outcome)

learning_programs      (id, code, name, academy, method, competency_id, owner_org_id, status)
program_needs          (id, program_id, source_type[hcdp|idp], source_id)   -- rantai penelusuran
curricula              (id, program_id, version, objectives, duration_hours)
classes                (id, program_id, code, start_date, end_date, mode, capacity, status)
participants           (id, class_id, employee_id, status, score, completed_at)
learning_activities    (id, employee_id, method, title, provider, started_at, finished_at,
                        evidence_ref, validated_by, validation_status)
certifications         (id, employee_id, competency_id, issuer, number, issued_at, expires_at,
                        recognition_type[training|rpl])
evaluations            (id, subject_type, subject_id, level[learning|individual|organization],
                        instrument, score, evidence, evaluated_at)
maturity_assessments   (id, period, element, score, evidence)   -- 7 elemen
knowledge_items        (id, title, author_id, competency_id, status, published_at)
communities            (id, name, competency_id, coordinator_id, status)
```

Catatan: `hcdp_targets` disimpan sebagai baris per tahun, bukan lima kolom tetap (ADR-008).

### 9.1 Identitas pegawai — aturan mengikat

Berasal dari respons nyata SIM-ASN 9 Des 2026, bukan asumsi.

| Aturan | Alasan |
|---|---|
| Kunci idempoten = `external_id` (UUID SIM-ASN) | `nip` bisa `null`; `id` selalu ada |
| `employee_number` (NIP) **nullable**, bukan kunci, bukan `NOT NULL` | record non-ASN dan politisi tidak punya NIP |
| `employee_type` wajib diisi dan wajib difilter | hanya `pns`, `pppk`, `pppk_pw` yang masuk Corpu |
| `organization_id` dan `position_id` **nullable** | pegawai dapat belum punya SKPD/jabatan |
| UI menampilkan "Belum terhubung ke OPD" | jangan halaman error atau baris tersembunyi |
| Data induk tidak diedit di Corpu | konflik diselesaikan di SIM-ASN/SOTK (ADR-009) |
| `users.hub_user_id` = `users/me.id`; `employee_id` diisi dari `employee_external_id` bila ada | login (ADR-014) dan data ASN (ADR-009) punya dua jalur identitas yang harus disatukan |
| Bila `employee_external_id` `null`, Admin Corpu menautkan akun ke pegawai sekali | login tidak boleh gagal hanya karena SIM-ASN tidak memberi relasi pegawai |

Konsekuensi: setiap foreign key ke `employees` memakai `id` lokal, bukan NIP. Pencarian berdasarkan NIP
tetap didukung sebagai filter opsional, tidak sebagai jalur identifikasi tunggal.

---

## 10. Dashboard dan indikator

### Dashboard Bupati / Dewan Pengarah
Keselarasan program dengan prioritas pembangunan · % OPD menyusun HCDP · kebutuhan strategis belum
terpenuhi · realisasi program · tingkat penyelesaian pengembangan · dampak terhadap sasaran.

### Dashboard Kepala OPD
Profil kompetensi pegawai · pegawai dengan IDP · gap kompetensi unit · program yang harus dipenuhi ·
realisasi IDP · hasil dialog kinerja.

### Dashboard BKPSDM / CLO
Konsolidasi kebutuhan seluruh OPD · peta kompetensi kabupaten · kebutuhan strategis · IDP belum selesai ·
distribusi metode · realisasi anggaran · maturitas tujuh elemen.

### Dashboard Pegawai
Profil kompetensi · gap pribadi · status IDP · rencana & riwayat pembelajaran · sertifikasi.

### Indikator

| Indikator | Rumus |
|-----------|-------|
| Cakupan IDP | ASN dengan IDP / ASN sasaran |
| Cakupan perencanaan OPD | OPD dengan rencana kompetensi / total OPD |
| Realisasi pembelajaran | Program terlaksana / program direncanakan |
| Penyelesaian IDP | IDP selesai / IDP ditetapkan |
| Peningkatan kompetensi | Kompetensi meningkat / kompetensi dievaluasi |
| Penerapan pembelajaran | Pegawai menerapkan / pegawai dievaluasi |
| Maturitas Corpu | rata-rata skor 7 elemen |

Target angka ditetapkan Pemkab, bukan diasumsikan sistem **[Desain]**.

---

## 11. Ketergantungan pada BKPSDM HUB

Corpu **tidak** memanggil SIM-ASN, SOTK, TALENTA, atau SSO secara langsung. **[ADR-001]**

| Resource HUB | Dipakai untuk | Frekuensi |
|--------------|---------------|-----------|
| `employees` | master ASN, profil, jabatan | harian |
| `organizations` | struktur OPD & unit | harian |
| `positions` | nomenklatur jabatan | harian |
| `performance` | SKP/kinerja untuk dialog & evaluasi | bulanan/triwulanan |
| `references.strategic` | sasaran & program prioritas | tahunan |
| Identitas (`/oauth/*`, `/users/me`) | login pengguna | per sesi |

**Kontrak teknis yang mengikat Corpu.**

```
POST /api/v1/apps/token            { grant_type: client_credentials, client_id, client_secret }
GET  /api/v1/oauth/authorize       (browser, PKCE S256 + state)
POST /api/v1/oauth/token           { client_id, client_secret, code, redirect_uri, code_verifier }
GET  /api/v1/users/me              (Bearer token identitas)
GET  /api/v1/resources/employees?employee_type=pns,pppk,pppk_pw&page=N&per_page=100
GET  /api/v1/resources/employees/{external_id}
GET  /api/v1/sync-jobs/{id}        (pemantauan; webhook sync.completed lebih dulu)
```

1. Token aplikasi TTL 3600 detik; Corpu menyegarkan sebelum kedaluwarsa.
2. `per_page` maksimum 100; Corpu tidak boleh meminta lebih.
3. Filter `employee_type` wajib dikirim; penyaringan `politisi` bukan tanggung jawab Corpu.
4. `external_id` adalah kunci; Corpu menyimpan pemetaan `external_id → employees.id` lokal.
5. `meta.stale: true` berarti data boleh dipakai, tetapi UI wajib menampilkan waktu sinkronisasi terakhir.
6. HUB mengirim `sync.completed`, `sync.failed`, `credential.expiring`, `integration.updated`;
   Corpu tidak melakukan polling rapat sebagai pengganti webhook.
7. Token aplikasi (mesin, 3600 dtk) dan token identitas pengguna (900 dtk) adalah dua hal berbeda;
   jangan mencampurnya dalam satu penyimpanan.
8. Role dan hak akses Corpu tidak diambil dari `users/me`; HUB hanya membuktikan identitas.

**Perilaku saat HUB tidak tersedia.** Corpu tetap dapat dibaca dan dioperasikan menggunakan salinan
terakhir; operasi yang memerlukan data baru ditandai `stale` dan diberi keterangan waktu sinkronisasi
terakhir. Tidak ada kegagalan halaman total karena HUB mati.

---

## 12. Kebutuhan non-fungsional

| ID | Aspek | Target |
|----|-------|--------|
| COR-NFR-01 | Akun terdaftar | ±20.000 |
| COR-NFR-02 | Latensi halaman daftar | p95 < 800 ms |
| COR-NFR-03 | Latensi simpan formulir | p95 < 1,2 s |
| COR-NFR-04 | Ketersediaan | 99,5% jam kerja |
| COR-NFR-05 | Ukuran unggahan | ≤ 25 MB per berkas |
| COR-NFR-06 | Audit | seluruh transisi workflow tercatat |
| COR-NFR-07 | Aksesibilitas | kontras & navigasi keyboard sesuai UI Kit |
| COR-NFR-08 | Retensi | histori IDP/HCDP tidak dihapus, hanya dinonaktifkan |

---

## 13. Acceptance criteria

| ID | Kriteria |
|----|----------|
| COR-AC-01 | Rantai `program → kompetensi → kebutuhan → kinerja → sasaran` dapat ditelusuri dua arah dari UI |
| COR-AC-02 | HCDP berstatus `berlaku` tidak dapat diedit; perubahan menghasilkan versi baru |
| COR-AC-03 | IDP dapat disusun tanpa LMS aktif |
| COR-AC-04 | Nilai self-assessment dan asesmen tervalidasi tampil berbeda dan tidak dapat tertukar |
| COR-AC-05 | Aktivitas mentoring di luar LMS dapat dicatat lengkap dengan bukti dan validator |
| COR-AC-06 | Tidak ada menu, role, atau langkah workflow yang melibatkan Bappeda |
| COR-AC-07 | Tidak ada halaman yang meminta URL/token integrasi — semuanya lewat HUB |
| COR-AC-08 | Saat HUB tidak tersedia, halaman baca tetap berfungsi dengan data terakhir |
| COR-AC-09 | Menonaktifkan sasaran/kompetensi tidak merusak tampilan IDP historis |
| COR-AC-10 | Matriks RBAC diuji: atasan tidak dapat menyetujui IDP sendiri, penyusun HCDP tidak menyetujui |
| COR-AC-11 | Seluruh UI memakai token `--bk-*`; tidak ada hex atau kelas Tailwind |
| COR-AC-12 | Record ASN dengan `nip: null` tetap dapat dipakai di IDP, dengan NIP ditampilkan "—" |
| COR-AC-13 | `employee_type` di luar `pns`/`pppk`/`pppk_pw` tidak pernah muncul di daftar pegawai Corpu |
| COR-AC-14 | Pegawai tanpa OPD/jabatan tampil sebagai "Belum terhubung ke OPD", bukan error |
| COR-AC-15 | Menjalankan ulang sinkronisasi tidak menduplikasi pegawai (kunci `external_id`) |
| COR-AC-16 | Berkas unggahan tersimpan di object storage Corpu; tidak ada permintaan ke HUB untuk berkas |
| COR-AC-17 | Login hanya berhasil lewat SSO SIM-ASN via HUB; tidak ada formulir password di Corpu |
| COR-AC-18 | Callback dengan `state` salah atau `code_verifier` salah ditolak, bukan membuat sesi |
| COR-AC-19 | Access token HUB tidak pernah ada di cookie, localStorage, atau respons ke browser |
| COR-AC-20 | Pengguna yang belum punya role Corpu dapat login tetapi tidak dapat membuka menu apa pun |
| COR-AC-21 | `users/me` tanpa `employee_external_id` tetap menghasilkan sesi; akun ditandai "belum tertaut" dan dapat ditautkan Admin |

---

## 14. Fase implementasi

| Fase | Isi | Bergantung pada |
|------|-----|-----------------|
| 1 | Fondasi: master data via HUB, kompetensi, standar jabatan, referensi strategis, RBAC, audit | HUB Fase 3 (termasuk adapter SIM-ASN 3b) |
| 2 | HCDP: workflow penyusunan → verifikasi → konsolidasi → penetapan → target tahunan | Fase 1 |
| 3 | IDP: self-assessment, gap, dialog kinerja, IDP, verifikasi, dashboard OPD | Fase 2 |
| 4 | Portofolio program + LMS + pencatatan aktivitas non-LMS | Fase 3 |
| 5 | KMS, community of practice, coaching/mentoring | Fase 4 |
| 6 | Evaluasi tiga tingkat, maturitas 7 elemen, dashboard strategis | Fase 5 |

Urutan ini sengaja: fondasi data lebih dulu, LMS paling akhir. Membangun LMS sebelum HCDP dan IDP
matang menghasilkan aplikasi yang sulit dipakai OPD.

---

## 15. Risiko

| Risiko | Dampak | Mitigasi |
|--------|--------|----------|
| Master kompetensi belum standar | gap analysis tidak bermakna | validasi standar kompetensi sebelum Fase 3 |
| OPD tidak mengisi rencana tepat waktu | HCDP terlambat | tenggat bertahap, pengingat, dashboard kepatuhan |
| IDP menjadi formalitas tahunan | data tidak dipakai | evaluasi triwulanan wajib, kaitkan dengan dialog kinerja |
| Data ASN dari SIM-ASN tidak lengkap | profil kompetensi kosong | tandai `stale`/`incomplete`, jangan sembunyikan |
| `nip` null dan dataset campuran | pegawai salah terhubung atau hilang | kunci `external_id` UUID, filter `employee_type`, uji dengan fixture nyata |
| 20.247 record ditarik dengan `per_page` 100 | sinkronisasi awal ±203 halaman | sinkronisasi bertahap + cursor, ukur throughput |
| HUB/SIM-ASN mati saat jam kerja | pengguna baru tidak bisa login | sesi berjalan tetap sah; tampilkan pesan status, jangan fallback ke akun lokal |
| Ekspektasi "Corpu = LMS" | ruang lingkup menyempit | legenda sumber ketentuan dipakai di setiap komunikasi |

---

## 16. Aturan wajib untuk AI coding agent

1. Jangan membuat aktor, role, atau langkah workflow untuk Bappeda/Bapperida.
2. Jangan memanggil sistem eksternal; gunakan API BKPSDM HUB.
3. Jangan menyimpan URL, token, atau kredensial integrasi di Corpu.
4. HCDP `berlaku` immutable; perubahan lewat amandemen berversi.
5. Setiap nilai kompetensi wajib menyimpan `sumber`, `metode`, `status_validasi`.
6. Setiap program pembelajaran wajib memiliki rantai penelusuran lengkap.
7. IDP harus berfungsi tanpa modul LMS.
8. Jangan mengedit data induk ASN/OPD/jabatan di Corpu.
9. Semua transisi state harus melalui service/action, bukan update kolom langsung dari handler.
10. UI memakai BKPSDM UI Kit sesuai `01-design-system.md`.
11. Keputusan pada `00-keputusan-arsitektur.md` bagian "terbuka" tidak boleh diisi asumsi.
12. Nomenklatur **[Desain]** tidak boleh ditampilkan sebagai kewajiban regulasi.
13. Jangan memakai NIP sebagai kunci identitas; gunakan `external_id` UUID dari HUB.
14. Jangan menandai `employee_number`, `organization_id`, atau `position_id` sebagai wajib.
15. Jangan mengonsumsi `employee_type = 'politisi'`; filter `pns`, `pppk`, `pppk_pw`.
16. Jangan membuat modul penyimpanan berkas yang memanggil HUB; gunakan object storage Corpu (ADR-011).
17. Login pengguna wajib lewat HUB (ADR-014); jangan membuat form password atau klien OAuth SIM-ASN sendiri.
18. Jangan menyimpan access/refresh token HUB di browser; sesi memakai cookie `HttpOnly`.
19. Jangan mengambil role dari HUB; otorisasi Corpu tetap lokal.
