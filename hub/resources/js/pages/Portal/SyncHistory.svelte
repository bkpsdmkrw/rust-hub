<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { page, router, useForm } from '@inertiajs/svelte';
  import {
    BkBadge,
    BkButton,
    BkField,
    BkInput,
    BkModal,
    BkSelect,
    BkTextarea,
  } from '@bkpsdm/ui-kit-svelte';
  import {
    BkDataTable,
    BkDatePicker,
    type BkDataTableColumn,
  } from '@hub/ui';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import { formatNumberId as n } from '../../types/hub';
  import {
    canPortalOperate,
    formatDateTimeId,
    type PaginationMeta,
    type PortalAdminUser,
    type PortalSyncJobRow,
  } from '../../types/portal';

  interface Props {
    jobs: PortalSyncJobRow[];
    pagination: PaginationMeta;
    integrations: Array<{ id: string; code: string; name: string }>;
    filters: { integration?: string; status?: string; from?: string; to?: string };
  }

  let { jobs = [], pagination, integrations = [], filters = {} }: Props = $props();

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const admin = $derived((shared['portal_admin'] ?? null) as PortalAdminUser | null);
  const canOperate = $derived(canPortalOperate(admin?.role));

  let integrationFilter = $state('');
  let statusFilter = $state('');
  let dateFrom = $state('');
  let dateTo = $state('');
  let triggerOpen = $state(false);

  $effect(() => {
    integrationFilter = filters?.integration ?? '';
    statusFilter = filters?.status ?? '';
    dateFrom = filters?.from ?? '';
    dateTo = filters?.to ?? '';
  });

  const triggerForm = useForm({
    integration_code: '',
    endpoint_code: 'employees.list',
    idempotency_key: '',
    params_json: '{}',
  });

  $effect(() => {
    if (!$triggerForm.integration_code && integrations.length > 0) {
      $triggerForm.integration_code = integrations[0].code;
    }
  });

  function applyFilters(nextPage = 1) {
    router.get(
      '/portal/sinkronisasi',
      {
        integration: integrationFilter || undefined,
        status: statusFilter || undefined,
        from: dateFrom || undefined,
        to: dateTo || undefined,
        page: nextPage,
      },
      { preserveState: true, replace: true },
    );
  }

  function submitTrigger(e: SubmitEvent) {
    e.preventDefault();
    $triggerForm.post('/portal/sinkronisasi/picu', {
      preserveScroll: true,
      onSuccess: () => {
        triggerOpen = false;
      },
    });
  }

  function retryJob(jobId: string) {
    router.post(`/portal/sinkronisasi/${jobId}/ulang`, {}, { preserveScroll: true });
  }

  const columns: BkDataTableColumn<PortalSyncJobRow>[] = [
    { key: 'id', label: 'Job ID & Waktu', mono: true },
    { key: 'integration_code', label: 'Integrasi & Endpoint' },
    { key: 'counts', label: 'Statistik Baris' },
    { key: 'status', label: 'Status' },
    { key: 'error', label: 'Keterangan' },
    { key: 'actions', label: 'Aksi', align: 'right' },
  ];
</script>

<svelte:head>
  <title>Riwayat Sinkronisasi</title>
</svelte:head>

<PageHeader eyebrow="Mesin sinkronisasi T11–T12" eyebrowIcon="refresh" title="Riwayat Sinkronisasi">
  {#snippet lead()}
    Pantau eksekusi job sinkronisasi, saring rentang tanggal, picu sinkronisasi manual, atau jalankan
    ulang job yang gagal dari cursor terakhir.
  {/snippet}
  {#snippet actions()}
    {#if canOperate}
      <BkButton icon="refresh" onclick={() => (triggerOpen = true)}>Picu Sync Manual</BkButton>
    {:else}
      <BkBadge type="info" soft>Mode Baca Saja ({admin?.role ?? 'auditor'})</BkBadge>
    {/if}
  {/snippet}
</PageHeader>

{#snippet idCell(row: PortalSyncJobRow)}
  <div class="bk-mono bk-fs-xs bk-fw-700">{row.id}</div>
  <div class="bk-mono bk-fs-xs bk-muted">{formatDateTimeId(row.created_at)}</div>
{/snippet}
{#snippet intCell(row: PortalSyncJobRow)}
  <div class="bk-fw-700">{row.integration_name}</div>
  <div class="bk-mono bk-fs-xs bk-muted">
    {row.integration_code} · {row.endpoint_code} (percobaan #{row.attempt})
  </div>
{/snippet}
{#snippet countCell(row: PortalSyncJobRow)}
  <div class="bk-hub-stack">
    <span class="bk-mono bk-fs-xs">
      R:{n(row.counts.read)} · C:{n(row.counts.created)} · U:{n(row.counts.updated)} · S:{n(row.counts.skipped)} · F:{n(row.counts.failed)}
    </span>
    {#if row.counts.source_total != null}
      <span class="bk-mono bk-fs-xs bk-muted">
        Total sumber: {n(row.counts.source_total)}
      </span>
    {/if}
    {#if row.counts.pages_skipped_detected}
      <BkBadge type="warning" soft>
        Indikasi halaman terlewat ({n(row.counts.read)}/{n(row.counts.source_total ?? 0)})
      </BkBadge>
    {/if}
  </div>
{/snippet}
{#snippet statusCell(row: PortalSyncJobRow)}
  <StatusBadge status={row.status} />
{/snippet}
{#snippet errorCell(row: PortalSyncJobRow)}
  {#if row.error_message}
    <span class="bk-fs-xs">{row.error_message}</span>
  {:else}
    <span class="bk-fs-xs bk-muted">Selesai: {formatDateTimeId(row.finished_at)}</span>
  {/if}
{/snippet}
{#snippet actionCell(row: PortalSyncJobRow)}
  {#if canOperate && (row.status === 'failed' || row.status === 'pending')}
    <BkButton size="xs" type="outline" icon="refresh" onclick={() => retryJob(row.id)}>
      Jalankan Ulang
    </BkButton>
  {:else}
    <span class="bk-fs-xs bk-muted">—</span>
  {/if}
{/snippet}

<Panel title="Filter & Daftar Pekerjaan Sinkronisasi">
  <div class="bk-hub-filter-bar">
    <div class="bk-hub-filter-item">
      <BkSelect
        bind:value={integrationFilter}
        options={[
          { value: '', label: 'Semua Integrasi' },
          ...integrations.map((i) => ({ value: i.code, label: `${i.name} (${i.code})` })),
        ]}
        onchange={() => applyFilters(1)}
      />
    </div>
    <div class="bk-hub-filter-item">
      <BkSelect
        bind:value={statusFilter}
        options={[
          { value: '', label: 'Semua Status' },
          { value: 'pending', label: 'Menunggu (Pending)' },
          { value: 'running', label: 'Berjalan (Running)' },
          { value: 'succeeded', label: 'Sukses (Succeeded)' },
          { value: 'partial', label: 'Sebagian (Partial)' },
          { value: 'failed', label: 'Gagal (Failed)' },
        ]}
        onchange={() => applyFilters(1)}
      />
    </div>
    <div class="bk-hub-filter-item">
      <BkDatePicker
        mode="range"
        bind:value={dateFrom}
        bind:endValue={dateTo}
        placeholder="Rentang tanggal sync…"
        onchange={() => applyFilters(1)}
      />
    </div>
  </div>

  <BkDataTable
    columns={[
      { ...columns[0], cell: idCell },
      { ...columns[1], cell: intCell },
      { ...columns[2], cell: countCell },
      { ...columns[3], cell: statusCell },
      { ...columns[4], cell: errorCell },
      { ...columns[5], cell: actionCell },
    ]}
    rows={jobs}
    pagination={{
      page: pagination.page,
      perPage: pagination.per_page,
      total: pagination.total,
      pages: pagination.pages,
    }}
    onPageChange={(nextPage: number) => applyFilters(nextPage)}
    emptyTitle="Belum ada pekerjaan sinkronisasi"
    emptyText="Picu sinkronisasi manual atau tunggu jadwal cron berjalan."
  />
</Panel>

<BkModal bind:open={triggerOpen} title="Picu Sinkronisasi Manual">
  <form id="trigger-sync-form" class="bk-hub-stack" onsubmit={submitTrigger}>
    <BkField label="Integrasi" required>
      <BkSelect
        bind:value={$triggerForm.integration_code}
        options={integrations.map((i) => ({ value: i.code, label: `${i.name} (${i.code})` }))}
      />
    </BkField>
    <BkField label="Kode Endpoint Inbound" required>
      <BkInput bind:value={$triggerForm.endpoint_code} class="bk-mono" />
    </BkField>
    <BkField label="Idempotency-Key (opsional)" hint="Kosongkan untuk membuat eksekusi baru.">
      <BkInput bind:value={$triggerForm.idempotency_key} class="bk-mono" />
    </BkField>
    <BkField label="Parameter Tambahan (JSON)">
      <BkTextarea bind:value={$triggerForm.params_json} rows={3} class="bk-mono" />
    </BkField>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (triggerOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="trigger-sync-form" loading={$triggerForm.processing}>
      Antrekan Sync
    </BkButton>
  {/snippet}
</BkModal>
