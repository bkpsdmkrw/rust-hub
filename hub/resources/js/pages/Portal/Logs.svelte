<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { router } from '@inertiajs/svelte';
  import {
    BkAccordion,
    BkAccordionItem,
    BkBadge,
    BkSelect,
  } from '@bkpsdm/ui-kit-svelte';
  import {
    BkDataTable,
    BkDatePicker,
    BkSearchbar,
    type BkDataTableColumn,
  } from '@hub/ui';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import {
    formatDateTimeId,
    type PaginationMeta,
    type PortalIntegrationLogRow,
  } from '../../types/portal';

  interface Props {
    logs: PortalIntegrationLogRow[];
    pagination: PaginationMeta;
    integrations: Array<{ id: string; code: string; name: string }>;
    filters: { q?: string; integration?: string; phase?: string; from?: string; to?: string };
  }

  let { logs = [], pagination, integrations = [], filters = {} }: Props = $props();

  let query = $state('');
  let integrationFilter = $state('');
  let phaseFilter = $state('');
  let dateFrom = $state('');
  let dateTo = $state('');

  $effect(() => {
    query = filters?.q ?? '';
    integrationFilter = filters?.integration ?? '';
    phaseFilter = filters?.phase ?? '';
    dateFrom = filters?.from ?? '';
    dateTo = filters?.to ?? '';
  });

  function applyFilters(nextPage = 1) {
    router.get(
      '/portal/log',
      {
        q: query || undefined,
        integration: integrationFilter || undefined,
        phase: phaseFilter || undefined,
        from: dateFrom || undefined,
        to: dateTo || undefined,
        page: nextPage,
      },
      { preserveState: true, replace: true },
    );
  }

  const columns: BkDataTableColumn<PortalIntegrationLogRow>[] = [
    { key: 'created_at', label: 'Waktu', mono: true },
    { key: 'correlation_id', label: 'Correlation ID', mono: true },
    { key: 'integration_code', label: 'Integrasi', mono: true },
    { key: 'phase', label: 'Tahap' },
    { key: 'status', label: 'Status' },
    { key: 'duration_ms', label: 'Durasi (ms)', align: 'right', mono: true },
    { key: 'meta', label: 'Metadata Teredaksi' },
  ];
</script>

<svelte:head>
  <title>Log Integrasi HUB</title>
</svelte:head>

<PageHeader eyebrow="Observability & redaksi T05" eyebrowIcon="file-text" title="Log Integrasi">
  {#snippet lead()}
    Seluruh field sensitif (<span class="bk-mono">token</span>, <span class="bk-mono">authorization</span>,
    <span class="bk-mono">client_secret</span>, <span class="bk-mono">password</span>) disensor otomatis
    sebelum disimpan ke <span class="bk-mono">integration_logs</span>.
  {/snippet}
</PageHeader>

{#snippet timeCell(row: PortalIntegrationLogRow)}
  <span class="bk-mono bk-fs-xs">{formatDateTimeId(row.created_at)}</span>
{/snippet}
{#snippet phaseCell(row: PortalIntegrationLogRow)}
  <BkBadge type="primary" soft><span class="bk-mono">{row.phase}</span></BkBadge>
{/snippet}
{#snippet statusCell(row: PortalIntegrationLogRow)}
  <BkBadge
    type={row.status === 'ok' || row.status === 'success' || row.status === '200' ? 'success' : 'warning'}
    soft
  >
    <span class="bk-mono">{row.status}</span>
  </BkBadge>
{/snippet}
{#snippet metaCell(row: PortalIntegrationLogRow)}
  <BkAccordion>
    <BkAccordionItem name={`log-${row.id}`} title="Lihat request_meta / response_meta">
      <div class="bk-hub-diff-grid">
        <pre class="bk-hub-code-block">{JSON.stringify(row.request_meta ?? {}, null, 2)}</pre>
        <pre class="bk-hub-code-block">{JSON.stringify(row.response_meta ?? {}, null, 2)}</pre>
      </div>
    </BkAccordionItem>
  </BkAccordion>
{/snippet}

<Panel title="Pencarian & Filter Log">
  <div class="bk-hub-filter-bar">
    <div class="bk-hub-filter-item">
      <BkSearchbar
        bind:value={query}
        placeholder="Cari correlation_id atau status…"
        onsubmit={() => applyFilters(1)}
      />
    </div>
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
        bind:value={phaseFilter}
        options={[
          { value: '', label: 'Semua Tahap' },
          { value: 'request', label: 'request' },
          { value: 'response', label: 'response' },
          { value: 'token', label: 'token' },
          { value: 'mapping', label: 'mapping' },
          { value: 'apply', label: 'apply' },
          { value: 'dns', label: 'dns' },
          { value: 'tls', label: 'tls' },
          { value: 'auth', label: 'auth' },
          { value: 'sample', label: 'sample' },
        ]}
        onchange={() => applyFilters(1)}
      />
    </div>
    <div class="bk-hub-filter-item">
      <BkDatePicker
        mode="range"
        bind:value={dateFrom}
        bind:endValue={dateTo}
        placeholder="Rentang tanggal log…"
        onchange={() => applyFilters(1)}
      />
    </div>
  </div>

  <BkDataTable
    columns={[
      { ...columns[0], cell: timeCell },
      columns[1],
      columns[2],
      { ...columns[3], cell: phaseCell },
      { ...columns[4], cell: statusCell },
      columns[5],
      { ...columns[6], cell: metaCell },
    ]}
    rows={logs}
    pagination={{
      page: pagination.page,
      perPage: pagination.per_page,
      total: pagination.total,
      pages: pagination.pages,
    }}
    onPageChange={(nextPage: number) => applyFilters(nextPage)}
    emptyTitle="Belum ada catatan log"
    emptyText="Log akan muncul saat uji koneksi, sinkronisasi, atau panggilan gateway dijalankan."
  />
</Panel>
