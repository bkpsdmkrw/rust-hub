# 01 — Design System

Bagaimana skill `design-system` diterapkan pada proyek ini **tanpa** membangun design system kedua.

---

## 1. Keputusan: UI Kit menang

Skill `design-system` mengusulkan model token 3 lapis di atas **Tailwind CSS + shadcn/ui**, dengan
variabel HSL (`--primary`, `--background`, `--radius`) dan kelas utilitas Tailwind.

BKPSDM UI Kit sudah memiliki model sendiri yang selaras **INA Digital Design System (IDDS)** dan sudah
dipakai lintas aplikasi BKPSDM. Karena itu:

| Aspek | Skill `design-system` | Yang dipakai di proyek ini |
|-------|----------------------|----------------------------|
| Framework CSS | Tailwind + shadcn/ui | CSS murni UI Kit, tanpa Tailwind |
| Nama token | `--color-primary`, `--primary` | `--ina-brand-primary`, `--bk-primary` |
| Format warna | HSL tanpa fungsi | HEX pada primitif, alias pada semantik |
| Kelas komponen | `.btn`, `.card` | `.bk-btn`, `.bk-card` |
| Prefix | tidak ada | `bk-` (aman dari bentrok) |

**Jangan** menambahkan Tailwind, shadcn/ui, atau file token kedua. Yang diambil dari skill hanyalah
**disiplin arsitekturnya**: tiga peran token (primitif → semantik → komponen), larangan nilai hardcode,
dan spesifikasi state komponen.

---

## 2. Pemetaan tiga lapis token

Model skill dipetakan ke token yang benar-benar ada di `assets/css/ui-kit.css`.

| Lapis (skill) | Padanan di UI Kit | Contoh |
|---------------|-------------------|--------|
| **Primitif** | `--ina-*` skala 25–900 | `--ina-brand-500: #2E594D`, `--ina-neutral-200: #E5E5E5` |
| **Semantik** | `--ina-content-*`, `--ina-background-*`, `--ina-border-*`, `--ina-feedback-*` | `--ina-content-secondary`, `--ina-feedback-eror` |
| **Komponen** | alias `--bk-*` dan token per komponen | `--bk-primary`, `--bk-surface`, `--bk-border`, `--btn-bg` |

Aturan penulisan:

```css
/* BENAR — komponen memakai alias komponen/semantik */
.stat-card { background: var(--bk-surface); border: 1px solid var(--bk-border); }
.stat-card__value { color: var(--bk-text); font-family: var(--bk-mono); }
.stat-card--danger { background: var(--bk-danger-soft); color: var(--bk-danger); }

/* SALAH — nilai mentah */
.stat-card { background: #FFFFFF; border: 1px solid #E5E5E5; }
.stat-card__value { color: #041225; }
```

---

## 3. Token yang boleh dipakai

### Warna

| Kelompok | Token |
|----------|-------|
| Brand | `--ina-brand-25 … 900`, alias `--bk-primary`, `--bk-primary-hover`, `--bk-primary-active`, `--bk-primary-ring`, `--bk-primary-soft` |
| Netral | `--ina-neutral-25 … 900` |
| Permukaan | `--bk-bg`, `--bk-bg-soft`, `--bk-surface`, `--bk-surface-2`, `--bk-surface-3` |
| Teks | `--bk-text`, `--bk-text-2`, `--bk-muted` |
| Garis | `--bk-border`, `--bk-border-strong` |
| Feedback | `--bk-success`, `--bk-warning`, `--bk-danger`, `--bk-info` (+ `-soft` untuk latar) |

Warna brand Karawang adalah `#2E594D`. Mode merek (`KARAWANG`) diganti dengan mengubah `--ina-brand-*`;
komponen tidak perlu disentuh.

### Tipografi

`--bk-font` (Inter), `--bk-mono` (JetBrains Mono, untuk NIP, angka, kode).
Skala: `--bk-fs-display-lg/sm`, `--bk-fs-h1…h5`, `--bk-fs-body`, `--bk-fs-caption`, ditambah alias
`xs/sm/md/lg/xl/2xl/3xl/4xl`. Line height `--bk-lh-tight`.

### Spasial & bentuk

`--bk-sp-1|4|8|12|24`, `--bk-r-xs`, `--bk-r-lg`, `--bk-shadow-xs/sm/md/lg`,
`--bk-sidebar-w`, `--bk-topbar-h`, `--bk-transition`.

> **Catatan penting.** Skala 4px penuh (4→128) pada README UI Kit diterapkan lewat **kelas komponen**,
> bukan sebagai variabel spacing lengkap. Variabel `--bk-sp-*` hanya menyediakan 1, 4, 8, 12, 24.
> Utilitas yang tersedia juga sengaja sedikit: `bk-gap-1/3/6`, `bk-mb-2/6`, `bk-mt-2/6`, `bk-flex`,
> `bk-flex-col`, `bk-grid`, `bk-fs-xs/lg`, `bk-fw-500/700`, `bk-mono`, `bk-muted`, `bk-text-2`,
> `bk-text-center`, `bk-truncate`, `bk-wrap`.
> Jangan menulis `bk-p-17` atau kelas Tailwind — kelas itu tidak ada dan akan diam-diam tidak berefek.
> Jarak di dalam komponen diatur oleh CSS komponen.

---

## 4. Aturan wajib

1. Warna hanya lewat `var(--bk-*)` atau `var(--ina-*)`. Tidak ada hex di file komponen.
2. Semua kelas baru memakai prefix `bk-`.
3. Ikon selalu lewat `<BkIcon name="…" />` (Svelte) — 67 ikon tersedia, satu sumber dengan Blade/Vue/Rust.
   Jangan menempelkan SVG inline baru.
4. Teks antarmuka berbahasa Indonesia. Istilah teknis (NIP, OPD, HCDP, IDP) tetap apa adanya.
5. Angka, NIP, tanggal, dan kode memakai `bk-mono` agar rata kolom.
6. Tema terang/gelap otomatis; jangan menulis warna khusus tema di komponen. Gunakan token.
7. Jangan menimpa CSS UI Kit dari dalam halaman. Jika perlu varian, buat komponen wrapper dengan kelas
   tambahan sendiri.

---

## 5. Inventaris komponen Svelte

`@bkpsdm/ui-kit-svelte` v1.0.0 — 41 komponen, Svelte 5 runes.

| Kategori | Komponen |
|----------|----------|
| Dasar | `BkButton`, `BkBadge`, `BkAlert`, `BkCard`, `BkIcon` |
| Formulir | `BkField`, `BkInput`, `BkTextarea`, `BkSelect`, `BkSelectSearch`, `BkCheckbox`, `BkRadio`, `BkSwitch`, `BkOtp` |
| Display | `BkAvatar`, `BkChip`, `BkProgress`, `BkSpinner`, `BkSkeleton`, `BkEmpty`, `BkList`, `BkListItem`, `BkTimeline`, `BkTimelineItem`, `BkStatCard`, `BkSteps`, `BkChart` |
| Navigasi | `BkTabs`, `BkBreadcrumb`, `BkPagination`, `BkLink` |
| Overlay | `BkModal`, `BkDrawer`, `BkDropdown`, `BkDropdownItem`, `BkTooltip`, `BkAccordion`, `BkAccordionItem` |
| Shell | `BkAppShell`, `BkThemeToggle`, `BkToastHost` |

Helper: `setupBkInertia`, `extractFlash`, `toast`, `themeState`, `inertiaProgressConfig`.

### Komponen yang belum ada (gap yang harus ditutup)

CSS-nya sudah ada di `ui-kit.css`, komponen Sveltenya belum. Ini pekerjaan nyata untuk fase fondasi.

| Komponen | Bukti gap | Dipakai untuk |
|----------|-----------|---------------|
| **`BkDataTable`** | `bk-table` ada (16 aturan CSS), tidak ada komponen Svelte | seluruh daftar: pegawai, HCDP, IDP, log integrasi |
| **`BkTree`** | `bk-tree` ada (15 aturan), tanpa komponen | struktur OPD/SOTK, kelompok keahlian, kategori kompetensi |
| **`BkDatePicker`** | `data-datepicker` ada di `ui-kit.js`, tanpa komponen | periode IDP, jadwal pelatihan, rentang laporan |
| **`BkSearchbar`** | `data-searchbar` ada, tanpa komponen | pencarian global di topbar |
| **`BkFileUpload`** | tidak ada sama sekali | bukti pembelajaran, dokumen HCDP, lampiran sertifikat |
| **`BkStepper` / wizard** | `bk-steps` ada, wizard multi-tahap belum | alur IDP, wizard integrasi HUB |
| **Editor teks kaya** | tidak ada | materi KMS, catatan dialog kinerja |

**Kebijakan:** komponen gap dibangun di `packages/ui/` sebagai wrapper resmi, mengikuti CSS UI Kit, dan
diusulkan upstream ke repo `bkpsdm-ui-kit`. Jangan memodifikasi `node_modules`.

### Spesifikasi `BkDataTable`

Ini komponen paling sering dipakai, jadi spesifikasinya dikunci sejak awal.

| Properti | Tipe | Default | Keterangan |
|----------|------|---------|------------|
| `columns` | `Column[]` | wajib | `key`, `label`, `align`, `sortable`, `width`, `render?` |
| `rows` | `T[]` | wajib | data halaman aktif |
| `loading` | boolean | `false` | skeleton baris |
| `empty` | snippet | `BkEmpty` | keadaan kosong |
| `selectable` | boolean | `false` | checkbox massal + bulk bar |
| `sort` | `{ key, dir }` | – | dikirim ke server, bukan sortir di klien |
| `pagination` | `{ page, perPage, total }` | – | server-side |

Aturan: sortir, filter, dan paginasi **selalu di server**. Dataset ASN ±20.000 baris; tidak boleh
dimuat ke browser.

---

## 6. Pola shell aplikasi

Starter resmi sudah menyediakan `AdminLayout.svelte`. Pola yang dipakai:

```svelte
<!-- resources/js/layouts/AppLayout.svelte -->
<script lang="ts">
  import { page } from '@inertiajs/svelte';
  import { BkAppShell, BkToastHost, extractFlash } from '@bkpsdm/ui-kit-svelte';
  const flash = $derived(extractFlash($page.props as Record<string, unknown>));
</script>

<BkAppShell title={title} brandTitle="Karawang Corpu" brandSub="BKPSDM Kabupaten Karawang">
  {#snippet sidebar()}…{/snippet}
  {@render children?.()}
</BkAppShell>

<BkToastHost {flash} />
```

Shared props `ui_kit` (`theme`, `flash`, `brand`) dibangkitkan oleh middleware `HandleInertiaRequests`
di sisi Rust memakai `UiKitSharedProps` dari crate `bkpsdm-ui-kit`. Tema disimpan sebagai cookie agar
render pertama bebas kedip.

---

## 7. Status & warna

Status workflow harus konsisten di seluruh aplikasi — jangan membuat badge warna ad-hoc per modul.

| Status | Badge | Token |
|--------|-------|-------|
| Draf | `secondary` | `--bk-muted` / `--bk-surface-3` |
| Diajukan | `info` | `--bk-info-soft` / `--bk-info` |
| Diverifikasi | `primary` | `--bk-primary-soft` / `--bk-primary` |
| Disetujui / Selesai | `success` | `--bk-success-soft` / `--bk-success` |
| Ditolak / Gagal | `danger` | `--bk-danger-soft` / `--bk-danger` |
| Perlu perhatian | `warning` | `--bk-warning-soft` / `--bk-warning` |

Didaftarkan sekali sebagai konstanta TypeScript bersama, bukan string lepas di tiap halaman.
