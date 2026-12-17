<script lang="ts">
  import { BkButton } from '@bkpsdm/ui-kit-svelte';
  import AsyncList from './AsyncList.svelte';
  import CatalogFilterBar from './CatalogFilterBar.svelte';
  import IntegrationEntry from './IntegrationEntry.svelte';
  import LinkButton from '../ui/LinkButton.svelte';
  import { createCatalogFilters } from '../../lib/catalogFilters.svelte';
  import {
    INTEGRATION_STATUS_OPTIONS,
    type CatalogFilters,
    type PublicIntegrationSummary,
    type ServiceCoverageRow,
  } from '../../types/hub';

  interface Props {
    integrations: PublicIntegrationSummary[];
    serviceMatrix: ServiceCoverageRow[];
    serverFilters: CatalogFilters;
    /** Path halaman pemilik katalog (`/` atau `/integrasi`). */
    path: string;
    /** Prop Inertia yang dimuat ulang saat filter berubah. */
    only: string[];
    headingLevel?: 'h2' | 'h3';
  }

  let {
    integrations,
    serviceMatrix,
    serverFilters,
    path,
    only,
    headingLevel = 'h3',
  }: Props = $props();

  const filters = createCatalogFilters({
    path: () => path,
    only: () => only,
    source: () => serverFilters,
  });

  const adapterOptions = $derived(
    serviceMatrix.map((row) => ({
      value: row.adapter_key,
      label: row.adapter_name,
      description: row.adapter_key,
    })),
  );
</script>

<div class="bk-hub-stack">
  <CatalogFilterBar
    {filters}
    searchLabel="Cari integrasi"
    searchPlaceholder="Cari kode, nama integrasi, atau kategori…"
    statusOptions={INTEGRATION_STATUS_OPTIONS}
    {adapterOptions}
  />

  <AsyncList
    items={integrations}
    loading={filters.loading}
    itemKey={(item) => `${item.code}:${item.ownership_label}`}
    emptyIcon="activity"
    emptyTitle={filters.hasActive ? 'Tidak ada integrasi yang cocok' : 'Belum ada integrasi terdaftar'}
    emptyText={filters.hasActive
      ? 'Ubah kata kunci atau hapus filter status dan adapter yang aktif.'
      : 'Integrasi ke SIM-ASN, SI-ASN, TTE, atau layanan REST lain tampil di sini setelah admin HUB mendaftarkannya.'}
  >
    {#snippet row(item)}
      <IntegrationEntry {item} {headingLevel} />
    {/snippet}
    {#snippet emptyActions()}
      {#if filters.hasActive}
        <BkButton type="outline" size="sm" icon="x" onclick={() => filters.reset()}>Reset filter</BkButton>
      {:else}
        <LinkButton href="/masuk" size="sm" icon="lock">Masuk portal admin</LinkButton>
      {/if}
    {/snippet}
  </AsyncList>
</div>
