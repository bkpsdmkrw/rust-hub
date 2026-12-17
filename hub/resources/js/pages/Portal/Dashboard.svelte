<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { router } from '@inertiajs/svelte';
  import {
    BkAlert,
    BkBadge,
    BkButton,
    BkEmpty,
    BkIcon,
    BkSelect,
    BkStatCard,
  } from '@bkpsdm/ui-kit-svelte';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import { formatNumberId as n } from '../../types/hub';
  import { formatDateTimeId, type PortalDashboardData } from '../../types/portal';

  interface Props {
    dashboard: PortalDashboardData;
  }

  let { dashboard }: Props = $props();
  let refreshing = $state(false);
  let selectedApplication = $state('');

  $effect(() => {
    selectedApplication = dashboard.selected_application ?? '';
  });

  function applyApplicationFilter() {
    router.get(
      '/portal',
      selectedApplication ? { application: selectedApplication } : {},
      { preserveState: true, preserveScroll: true },
    );
  }

  function refresh() {
    refreshing = true;
    router.reload({
      only: ['dashboard'],
      onFinish: () => (refreshing = false),
    });
  }
</script>

<svelte:head>
  <title>Dasbor Portal Admin</title>
</svelte:head>

<PageHeader eyebrow="Operasional BKPSDM HUB" eyebrowIcon="home" title="Dasbor Portal Admin">
  {#snippet lead()}
    Ringkasan kesehatan integrasi, tingkat keberhasilan sinkronisasi 24 jam terakhir, antrean job
    berjalan, dan peringatan kedaluwarsa kredensial. Pembaruan:
    <span class="bk-mono">{formatDateTimeId(dashboard.generated_at)}</span>.
  {/snippet}
  {#snippet actions()}
    {#if (dashboard.application_options?.length ?? 0) > 0}
      <div class="bk-hub-filter-item">
        <BkSelect
          bind:value={selectedApplication}
          options={[
            { value: '', label: 'Semua Aplikasi' },
            ...(dashboard.application_options ?? []).map((a) => ({
              value: a.code,
              label: `${a.name} (${a.code})`,
            })),
          ]}
          onchange={applyApplicationFilter}
        />
      </div>
    {/if}
    <BkButton type="outline" size="sm" icon="refresh" loading={refreshing} onclick={refresh}>
      Segarkan
    </BkButton>
    <LinkButton href="/portal/integrasi" size="sm" icon="activity">Kelola Integrasi</LinkButton>
  {/snippet}
</PageHeader>

<div class="bk-hub-kpi-grid">
  <BkStatCard
    label="Integrasi Aktif"
    value={`${n(dashboard.integrations.active)} / ${n(dashboard.integrations.total)}`}
    icon="activity"
    color="primary"
    foot={`${n(dashboard.integrations.testing)} uji coba · ${n(dashboard.integrations.draft)} draf`}
  />
  <BkStatCard
    label="Keberhasilan Sync 24 Jam"
    value={`${dashboard.sync_24h.success_rate_pct}%`}
    icon="check-circle"
    color="success"
    foot={`${n(dashboard.sync_24h.succeeded)} sukses dari ${n(dashboard.sync_24h.total)} job`}
  />
  <BkStatCard
    label="Job Berjalan / Antre"
    value={n(dashboard.sync_24h.running + dashboard.sync_24h.pending)}
    icon="clock"
    color="info"
    foot={`${n(dashboard.sync_24h.running)} running · ${n(dashboard.sync_24h.pending)} pending`}
  />
  <BkStatCard
    label="Kredensial Segera Kedaluwarsa"
    value={n(dashboard.expiring_credentials.length)}
    icon="alert"
    color={dashboard.expiring_credentials.length > 0 ? 'warning' : 'success'}
    foot={`${n(dashboard.applications.active)} aplikasi konsumen aktif`}
  />
</div>

{#if dashboard.expiring_credentials.length > 0}
  <BkAlert type="warning" title="Peringatan rotasi kredensial">
    Terdapat <span class="bk-mono bk-fw-700">{dashboard.expiring_credentials.length}</span> slot
    kredensial aktif yang akan kedaluwarsa dalam 30 hari ke depan. Segera lakukan rotasi write-only di
    halaman detail integrasi.
  </BkAlert>
{/if}

<div class="bk-hub-two-col">
  <Panel
    title="Peringatan Kredensial Kedaluwarsa"
    subtitle="Slot rahasia aktif dengan sisa masa berlaku <= 30 hari."
  >
    {#if dashboard.expiring_credentials.length === 0}
      <BkEmpty
        icon="shield"
        title="Semua kredensial dalam kondisi aman"
        text="Tidak ada kredensial aktif yang mendekati tanggal kedaluwarsa."
      />
    {:else}
      <div class="bk-hub-stack">
        {#each dashboard.expiring_credentials as item (item.id)}
          <div class="bk-hub-stage-item is-fail">
            <div>
              <div class="bk-fw-700">
                {item.integration_name}
                <span class="bk-hub-code-chip bk-mono">{item.integration_code}</span>
              </div>
              <div class="bk-fs-xs bk-muted">
                Slot <span class="bk-mono">{item.slot}</span> · Versi kunci
                <span class="bk-mono">{item.key_version}</span> · Kedaluwarsa
                <span class="bk-mono">{formatDateTimeId(item.expires_at)}</span>
              </div>
            </div>
            <div class="bk-hub-actions">
              <BkBadge type={item.days_remaining <= 7 ? 'danger' : 'warning'} soft>
                <span class="bk-mono">{item.days_remaining} hari lagi</span>
              </BkBadge>
              <LinkButton href={`/portal/integrasi/${item.integration_code}`} size="sm" variant="outline">
                Rotasi
              </LinkButton>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </Panel>

  <Panel
    title="Job Sinkronisasi Berjalan & Antre"
    subtitle="Pantauan langsung antrean pekerjaan sync aktif."
  >
    {#snippet actions()}
      <LinkButton href="/portal/sinkronisasi" size="sm" variant="outline" icon="refresh">
        Semua Riwayat
      </LinkButton>
    {/snippet}

    {#if dashboard.running_jobs.length === 0}
      <BkEmpty
        icon="check-circle"
        title="Tidak ada job sedang berjalan"
        text="Antrean sinkronisasi saat ini kosong."
      />
    {:else}
      <div class="bk-hub-stack">
        {#each dashboard.running_jobs as job (job.id)}
          <div class="bk-hub-stage-item">
            <div>
              <div class="bk-fw-700">
                {job.integration_name}
                <span class="bk-hub-code-chip bk-mono">{job.endpoint_code}</span>
              </div>
              <div class="bk-fs-xs bk-muted bk-mono">
                ID: {job.id} · Dibaca: {n(job.counts.read)} · Dibuat: {n(job.counts.created)} · Diperbarui: {n(job.counts.updated)}
              </div>
            </div>
            <StatusBadge status={job.status} />
          </div>
        {/each}
      </div>
    {/if}
  </Panel>
</div>

<Panel
  title="Status Integrasi Terbaru"
  subtitle="Ringkasan integrasi platform dan aplikasi beserta jumlah endpoint & kredensial."
>
  {#snippet actions()}
    <LinkButton href="/portal/integrasi" size="sm" variant="outline" icon="activity">
      Buka Daftar Lengkap
    </LinkButton>
  {/snippet}

  {#if dashboard.recent_integrations.length === 0}
    <BkEmpty
      icon="activity"
      title="Belum ada integrasi"
      text="Tambahkan integrasi baru melalui menu Integrasi Layanan."
    />
  {:else}
    <div class="bk-table-wrap">
      <table class="bk-table bk-table-hover">
        <caption class="bk-visually-hidden">Ringkasan status integrasi terbaru</caption>
        <thead>
          <tr>
            <th scope="col">Kode &amp; Nama</th>
            <th scope="col">Adapter</th>
            <th scope="col">Kepemilikan</th>
            <th scope="col">Status</th>
            <th scope="col">Pembaruan</th>
            <th scope="col">Aksi</th>
          </tr>
        </thead>
        <tbody>
          {#each dashboard.recent_integrations as item (item.id)}
            <tr>
              <td>
                <div class="bk-fw-700">{item.name}</div>
                <div class="bk-fs-xs bk-muted bk-mono">{item.code}</div>
              </td>
              <td><span class="bk-mono bk-fs-xs">{item.adapter_key}</span></td>
              <td>
                {#if item.application_code}
                  <BkBadge type="info" soft><span class="bk-mono">{item.application_code}</span></BkBadge>
                {:else}
                  <BkBadge type="primary" soft>Platform</BkBadge>
                {/if}
              </td>
              <td><StatusBadge status={item.status} /></td>
              <td class="bk-mono bk-fs-xs">{formatDateTimeId(item.updated_at)}</td>
              <td>
                <LinkButton href={`/portal/integrasi/${item.code}`} size="sm" variant="outline">
                  <BkIcon name="settings" />
                  Detail
                </LinkButton>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</Panel>
