<script lang="ts">
  import { BkButton } from '@bkpsdm/ui-kit-svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import ListSkeleton from '../ui/ListSkeleton.svelte';
  import StatusBadge from '../ui/StatusBadge.svelte';
  import { formatNumberId, type ServiceCoverageRow } from '../../types/hub';

  interface Props {
    rows: ServiceCoverageRow[];
    /** Adapter yang sedang menjadi filter katalog (untuk penanda baris). */
    selectedAdapter?: string;
    loading?: boolean;
    /** Bila diisi, setiap baris punya tombol untuk memfilter katalog. */
    onSelectAdapter?: (adapterKey: string) => void;
  }

  let { rows, selectedAdapter = '', loading = false, onSelectAdapter }: Props = $props();

  const totalIntegrations = $derived(rows.reduce((sum, r) => sum + r.integration_count, 0));
  const kindLabel = (kind: string) => (kind === 'custom' ? 'Kustom' : 'Generik');
  const toggleTarget = (key: string) => (selectedAdapter === key ? '' : key);
</script>

{#snippet filterButton(row: ServiceCoverageRow, block: boolean)}
  {#if onSelectAdapter}
    {@const active = selectedAdapter === row.adapter_key}
    <BkButton
      type={active ? 'primary' : 'outline'}
      size="xs"
      {block}
      aria-pressed={active}
      onclick={() => onSelectAdapter?.(toggleTarget(row.adapter_key))}
    >
      {active ? 'Hapus filter' : 'Filter'}
    </BkButton>
  {/if}
{/snippet}

<div class="bk-hub-matrix-wrap">
  {#if loading}
    <div class="bk-hub-pad"><ListSkeleton rows={3} /></div>
  {:else if rows.length === 0}
    <div class="bk-hub-pad">
      <EmptyState
        icon="database"
        title="Belum ada adapter layanan terdaftar"
        text="Jalankan seeder adapters agar layanan resmi seperti SIM-ASN, SI-ASN, dan TTE tampil di sini."
      />
    </div>
  {:else}
    <div class="bk-hub-matrix-desktop">
      <table class="bk-hub-matrix-table">
        <caption class="bk-visually-hidden">Cakupan integrasi HUB per adapter layanan</caption>
        <thead>
          <tr>
            <th scope="col">Layanan &amp; adapter</th>
            <th scope="col">Kode</th>
            <th scope="col">Jenis</th>
            <th scope="col" class="is-num">Integrasi</th>
            <th scope="col" class="is-num">Aktif / Uji / Draf</th>
            <th scope="col" class="is-num">Endpoint</th>
            <th scope="col">Kesiapan</th>
            {#if onSelectAdapter}<th scope="col" class="is-num">Aksi</th>{/if}
          </tr>
        </thead>
        <tbody>
          {#each rows as row (row.adapter_key)}
            <tr class={selectedAdapter === row.adapter_key ? 'is-selected' : ''}>
              <th scope="row" class="bk-hub-matrix-name">
                <div class="bk-truncate" title={row.adapter_name}>{row.adapter_name}</div>
                {#if row.description}
                  <div class="bk-hub-entry-desc bk-hub-clamp-2">{row.description}</div>
                {/if}
              </th>
              <td><span class="bk-hub-code-chip">{row.adapter_key}</span></td>
              <td class="bk-hub-nowrap">
                <span class="bk-hub-mono bk-fs-xs">{kindLabel(row.adapter_kind)} · v{row.adapter_version}</span>
              </td>
              <td class="is-num bk-hub-mono bk-fw-700">{formatNumberId(row.integration_count)}</td>
              <td class="is-num bk-hub-mono">
                {formatNumberId(row.active_count)} / {formatNumberId(row.testing_count)} / {formatNumberId(row.draft_count)}
              </td>
              <td class="is-num bk-hub-mono">{formatNumberId(row.endpoint_count)}</td>
              <td><StatusBadge status={row.readiness} /></td>
              {#if onSelectAdapter}<td class="is-num">{@render filterButton(row, false)}</td>{/if}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>

    <ul class="bk-hub-matrix-mobile">
      {#each rows as row (row.adapter_key)}
        <li class={['bk-hub-matrix-card', selectedAdapter === row.adapter_key ? 'is-selected' : '']}>
          <div class="bk-hub-entry-top">
            <div class="bk-hub-entry-title-wrap">
              <div class="bk-hub-entry-title bk-truncate" title={row.adapter_name}>{row.adapter_name}</div>
              <div class="bk-hub-entry-meta">
                <span class="bk-hub-code-chip">{row.adapter_key}</span>
                <span class="bk-hub-mono">v{row.adapter_version}</span>
              </div>
            </div>
            <StatusBadge status={row.readiness} />
          </div>
          {#if row.description}
            <p class="bk-hub-entry-desc bk-hub-clamp-2">{row.description}</p>
          {/if}
          <dl class="bk-hub-matrix-stats">
            <div class="bk-hub-matrix-stat-cell">
              <dt class="bk-hub-telemetry-row-label">Integrasi</dt>
              <dd class="bk-hub-telemetry-row-val">{formatNumberId(row.integration_count)}</dd>
            </div>
            <div class="bk-hub-matrix-stat-cell">
              <dt class="bk-hub-telemetry-row-label">Aktif</dt>
              <dd class="bk-hub-telemetry-row-val">{formatNumberId(row.active_count)}</dd>
            </div>
            <div class="bk-hub-matrix-stat-cell">
              <dt class="bk-hub-telemetry-row-label">Endpoint</dt>
              <dd class="bk-hub-telemetry-row-val">{formatNumberId(row.endpoint_count)}</dd>
            </div>
          </dl>
          {@render filterButton(row, true)}
        </li>
      {/each}
    </ul>

    <div class="bk-hub-matrix-foot">
      <span>
        Total <span class="bk-hub-mono bk-fw-700">{formatNumberId(totalIntegrations)}</span> integrasi di
        <span class="bk-hub-mono bk-fw-700">{formatNumberId(rows.length)}</span> adapter.
      </span>
      <span>Kredensial upstream terenkripsi AES-256-GCM dan tidak ditampilkan ke publik.</span>
    </div>
  {/if}
</div>
