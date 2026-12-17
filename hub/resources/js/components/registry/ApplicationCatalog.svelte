<script lang="ts">
  import { BkButton } from '@bkpsdm/ui-kit-svelte';
  import AsyncList from './AsyncList.svelte';
  import ApplicationEntry from './ApplicationEntry.svelte';
  import CatalogFilterBar from './CatalogFilterBar.svelte';
  import LinkButton from '../ui/LinkButton.svelte';
  import { createCatalogFilters } from '../../lib/catalogFilters.svelte';
  import {
    APPLICATION_STATUS_OPTIONS,
    type CatalogFilters,
    type PublicApplicationSummary,
  } from '../../types/hub';

  interface Props {
    applications: PublicApplicationSummary[];
    serverFilters: CatalogFilters;
    path: string;
    only: string[];
    /** Parameter tetap (mis. `{ tab: 'applications' }` di beranda). */
    extra?: Record<string, string>;
    headingLevel?: 'h2' | 'h3';
  }

  let { applications, serverFilters, path, only, extra, headingLevel = 'h3' }: Props = $props();

  const filters = createCatalogFilters({
    path: () => path,
    only: () => only,
    source: () => serverFilters,
    extra: () => extra ?? {},
    useAdapter: false,
  });
</script>

<div class="bk-hub-stack">
  <CatalogFilterBar
    {filters}
    searchLabel="Cari aplikasi"
    searchPlaceholder="Cari kode aplikasi, nama, atau unit pengelola…"
    statusOptions={APPLICATION_STATUS_OPTIONS}
  />

  <AsyncList
    items={applications}
    loading={filters.loading}
    itemKey={(item) => item.code}
    emptyIcon="grid"
    emptyTitle={filters.hasActive ? 'Tidak ada aplikasi yang cocok' : 'Belum ada aplikasi terdaftar'}
    emptyText={filters.hasActive
      ? 'Coba kata kunci atau status lain untuk menampilkan aplikasi yang terhubung ke HUB.'
      : 'Aplikasi BKPSDM (mis. Karawang Corpu) tampil di sini setelah didaftarkan oleh admin HUB.'}
  >
    {#snippet row(item)}
      <ApplicationEntry {item} {headingLevel} />
    {/snippet}
    {#snippet emptyActions()}
      {#if filters.hasActive}
        <BkButton type="outline" size="sm" icon="x" onclick={() => filters.reset()}>Reset filter</BkButton>
      {:else}
        <LinkButton href="/masuk" size="sm" icon="lock">Daftarkan via portal admin</LinkButton>
      {/if}
    {/snippet}
  </AsyncList>
</div>
