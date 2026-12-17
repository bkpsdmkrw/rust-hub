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
    BkTimeline,
    BkTimelineItem,
  } from '@bkpsdm/ui-kit-svelte';
  import {
    BkDataTable,
    BkSearchbar,
    type BkDataTableColumn,
  } from '@hub/ui';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import {
    formatDateTimeId,
    type PaginationMeta,
    type PortalAuditEventRow,
  } from '../../types/portal';

  interface Props {
    events: PortalAuditEventRow[];
    pagination: PaginationMeta;
    filters: { q?: string; actor_type?: string; target_type?: string };
  }

  let { events = [], pagination, filters = {} }: Props = $props();

  let query = $state('');
  let actorType = $state('');
  let targetType = $state('');

  $effect(() => {
    query = filters?.q ?? '';
    actorType = filters?.actor_type ?? '';
    targetType = filters?.target_type ?? '';
  });

  function applyFilters(nextPage = 1) {
    router.get(
      '/portal/audit',
      {
        q: query || undefined,
        actor_type: actorType || undefined,
        target_type: targetType || undefined,
        page: nextPage,
      },
      { preserveState: true, replace: true },
    );
  }

  const columns: BkDataTableColumn<PortalAuditEventRow>[] = [
    { key: 'created_at', label: 'Waktu', mono: true },
    { key: 'actor', label: 'Aktor' },
    { key: 'action', label: 'Aksi', mono: true },
    { key: 'target', label: 'Target' },
    { key: 'ip', label: 'IP & Correlation ID', mono: true },
    { key: 'changes', label: 'Diff Perubahan (Teredaksi)' },
  ];
</script>

<svelte:head>
  <title>Jejak Audit Keamanan</title>
</svelte:head>

<PageHeader eyebrow="Kepatuhan & jejak perubahan T05" eyebrowIcon="shield" title="Jejak Audit (Audit Events)">
  {#snippet lead()}
    Catatan permanen tanpa foreign-key hapus untuk setiap aksi tulis portal, perubahan konfigurasi
    integrasi, rotasi kredensial, dan login break-glass.
  {/snippet}
</PageHeader>

<div class="bk-hub-two-col">
  <Panel title="Linimasa Aktivitas Terbaru" subtitle="5 peristiwa audit paling baru.">
    {#if events.length === 0}
      <p class="bk-fs-sm bk-muted">Belum ada peristiwa audit.</p>
    {:else}
      <BkTimeline>
        {#each events.slice(0, 5) as ev (ev.id)}
          <BkTimelineItem
            title={`${ev.action} (${ev.target_type})`}
            text={`Aktor ${ev.actor_type}:${ev.actor_id ?? 'sistem'} -> ${ev.target_id}`}
            time={formatDateTimeId(ev.created_at)}
            color={ev.action.includes('fail') || ev.action.includes('revoke') ? 'warning' : 'primary'}
          />
        {/each}
      </BkTimeline>
    {/if}
  </Panel>

  <Panel title="Saring Peristiwa Audit" subtitle="Cari menurut aksi, ID target, atau correlation_id.">
    <div class="bk-hub-stack">
      <BkSearchbar
        bind:value={query}
        placeholder="Cari aksi atau target_id…"
        onsubmit={() => applyFilters(1)}
      />
      <div class="bk-hub-form-grid">
        <BkSelect
          bind:value={actorType}
          options={[
            { value: '', label: 'Semua Tipe Aktor' },
            { value: 'hub_admin', label: 'hub_admin' },
            { value: 'application', label: 'application' },
            { value: 'system', label: 'system' },
          ]}
          onchange={() => applyFilters(1)}
        />
        <BkSelect
          bind:value={targetType}
          options={[
            { value: '', label: 'Semua Target' },
            { value: 'integration', label: 'integration' },
            { value: 'credential', label: 'credential' },
            { value: 'application', label: 'application' },
            { value: 'hub_admin', label: 'hub_admin' },
            { value: 'sync_job', label: 'sync_job' },
            { value: 'webhook_subscription', label: 'webhook_subscription' },
          ]}
          onchange={() => applyFilters(1)}
        />
      </div>
    </div>
  </Panel>
</div>

{#snippet timeCell(row: PortalAuditEventRow)}
  <span class="bk-mono bk-fs-xs">{formatDateTimeId(row.created_at)}</span>
{/snippet}
{#snippet actorCell(row: PortalAuditEventRow)}
  <BkBadge type={row.actor_type === 'hub_admin' ? 'primary' : 'info'} soft>
    <span class="bk-mono">{row.actor_type}</span>
  </BkBadge>
  <div class="bk-mono bk-fs-xs bk-muted">{row.actor_id ?? '—'}</div>
{/snippet}
{#snippet targetCell(row: PortalAuditEventRow)}
  <div class="bk-fw-700 bk-mono bk-fs-xs">{row.target_type}</div>
  <div class="bk-mono bk-fs-xs bk-muted">{row.target_id}</div>
{/snippet}
{#snippet ipCell(row: PortalAuditEventRow)}
  <div class="bk-mono bk-fs-xs">{row.ip ?? '—'}</div>
  <div class="bk-mono bk-fs-xs bk-muted">{row.correlation_id ?? '—'}</div>
{/snippet}
{#snippet diffCell(row: PortalAuditEventRow)}
  {#if row.changes}
    <BkAccordion>
      <BkAccordionItem name={`audit-${row.id}`} title="Lihat diff teredaksi">
        <pre class="bk-hub-code-block">{JSON.stringify(row.changes, null, 2)}</pre>
      </BkAccordionItem>
    </BkAccordion>
  {:else}
    <span class="bk-fs-xs bk-muted">Tanpa diff</span>
  {/if}
{/snippet}

<Panel title="Tabel Lengkap Audit Events">
  <BkDataTable
    columns={[
      { ...columns[0], cell: timeCell },
      { ...columns[1], cell: actorCell },
      columns[2],
      { ...columns[3], cell: targetCell },
      { ...columns[4], cell: ipCell },
      { ...columns[5], cell: diffCell },
    ]}
    rows={events}
    pagination={{
      page: pagination.page,
      perPage: pagination.per_page,
      total: pagination.total,
      pages: pagination.pages,
    }}
    onPageChange={(nextPage: number) => applyFilters(nextPage)}
    emptyTitle="Belum ada jejak audit"
    emptyText="Setiap operasi tulis di HUB otomatis menghasilkan entri audit."
  />
</Panel>
