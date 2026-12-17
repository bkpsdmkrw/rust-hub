# Karawang Corpu & BKPSDM HUB

Rancangan dua aplikasi untuk BKPSDM Kabupaten Karawang.

| # | Aplikasi | Peran | Sifat |
|---|----------|-------|-------|
| 1 | **Karawang Corpu** | Corporate University: HCDP, IDP, LMS, KMS, evaluasi kompetensi ASN | Business application |
| 2 | **BKPSDM HUB** | Central Integration Platform: adapter, credential, mapping, sinkronisasi | Infrastructure platform |

Prinsip pemisah: Corpu tidak pernah menyentuh endpoint, token, atau API key sistem eksternal.
Semua lalu lintas ke SIM-ASN, SOTK, TALENTA, SSO, dan sistem lain melewati BKPSDM HUB.

## Status dokumen

| Dokumen | Isi | Status |
|---------|-----|--------|
| [docs/00-keputusan-arsitektur.md](docs/00-keputusan-arsitektur.md) | ADR-001…014 + fakta teknis terverifikasi | final |
| [docs/01-design-system.md](docs/01-design-system.md) | Pemetaan design token & komponen ke BKPSDM UI Kit | final |
| [docs/02-prd-bkpsdm-hub.md](docs/02-prd-bkpsdm-hub.md) | PRD BKPSDM HUB — integration platform | draft v1.1 |
| [docs/03-prd-karawang-corpu.md](docs/03-prd-karawang-corpu.md) | PRD Karawang Corpu — business application | draft v1.1 |
| [docs/04-spesifikasi-teknis-hub.md](docs/04-spesifikasi-teknis-hub.md) | Spesifikasi teknis HUB + contoh integrasi SIM-ASN + migrasi dari HUB PHP | draft v1.1 |
| [docs/05-spesifikasi-teknis-corpu.md](docs/05-spesifikasi-teknis-corpu.md) | Spesifikasi teknis Corpu: skema 42 tabel terverifikasi, OAuth HUB, RBAC, storage, rencana kerja | draft v1.0 |
| [Analisis Bisnis Proses Karawang Corpu.md](Analisis%20Bisnis%20Proses%20Karawang%20Corpu.md) | Sumber: analisis proses bisnis Corpu | referensi |

Belum dibuat: BPD/BPMN v1.1, Data Architecture v1.1, FRS v1.1.

HUB v1 (PHP) di `/home/bacink/DevApps/2026/hub` menjadi sumber kebenaran perilaku untuk migrasi.
Spesifikasi v2 memetakan tabel, kredensial, dan endpoint lamanya satu per satu.

Keputusan 9 Des 2026: **Storage/CloudBox dipisah** dari HUB v2 (ADR-011), **kredensial memakai
`crypt::Encrypter` AES-256-GCM + key ring** (ADR-010), **portal HUB login lewat SSO SIM-ASN**
(ADR-012), dan **login pengguna Corpu memakai SSO SIM-ASN melalui HUB sebagai OAuth broker**
(ADR-014). Kontrak SIM-ASN terverifikasi dari respons nyata (`id` UUID, `nip` nullable, `per_page`
maksimum 100); jenis yang dikonsumsi Corpu: `pns`, `pppk`, `pppk_pw`.

### Batas dua PRD

```
02-prd-bkpsdm-hub.md       03-prd-karawang-corpu.md
├── registri aplikasi       ├── referensi strategis
├── adapter & kredensial    ├── HCDP (tingkat instansi)
├── pemetaan & sinkronisasi ├── IDP (tingkat individu)
├── webhook & monitoring    ├── portofolio & LMS
└── keamanan rahasia        └── evaluasi & pengetahuan

Tidak ada tumpang tindih. Corpu memakai HUB lewat API (bagian 11 PRD Corpu).
```

## Stack (dikunci)

```
Rust 1.99 · crate laravel-rust 0.3.0 · feature database-postgres, inertia, queue, schedule
Inertia.js 2 · Svelte 5 (runes) · Vite 6
PostgreSQL 18
BKPSDM UI Kit 1.1 (@bkpsdm/ui-kit, @bkpsdm/ui-kit-svelte, crate bkpsdm-ui-kit)
Modular monolith · 2 deployment terpisah · 2 database terpisah
```

## Struktur repositori yang dituju

```
braintstrom/
├── hub/                # BKPSDM HUB — Rust + PostgreSQL
├── corpu/              # Karawang Corpu — menyusul
├── packages/
│   └── ui/             # adapter komponen yang belum ada di UI Kit
└── docs/
```
