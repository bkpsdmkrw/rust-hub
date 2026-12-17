<script lang="ts">
  /**
   * Bar filter katalog: pencarian (debounce) + status + adapter (opsional) + reset.
   * Diikat ke `createCatalogFilters`, jadi halaman mana pun cukup meneruskan state-nya.
   */
  import { BkButton, BkInput } from '@bkpsdm/ui-kit-svelte';
  import SelectSearch from '../ui/SelectSearch.svelte';
  import type { createCatalogFilters } from '../../lib/catalogFilters.svelte';
  import type { SelectOption } from '../../types/ui';

  interface Props {
    filters: ReturnType<typeof createCatalogFilters>;
    searchLabel: string;
    searchPlaceholder: string;
    statusOptions: SelectOption[];
    adapterOptions?: SelectOption[];
  }

  let { filters, searchLabel, searchPlaceholder, statusOptions, adapterOptions }: Props = $props();
</script>

<form
  class="bk-hub-filter-row"
  role="search"
  onsubmit={(event) => {
    event.preventDefault();
    filters.apply();
  }}
>
  <BkInput
    bind:value={filters.q}
    icon="search"
    size="sm"
    type="search"
    placeholder={searchPlaceholder}
    aria-label={searchLabel}
    oninput={() => filters.schedule()}
  />

  <SelectSearch
    bind:value={filters.status}
    size="sm"
    options={statusOptions}
    allLabel="Semua status"
    placeholder="Semua status"
    ariaLabel="Filter status"
    onchange={() => filters.apply()}
  />

  {#if adapterOptions && adapterOptions.length}
    <SelectSearch
      bind:value={filters.adapter}
      size="sm"
      options={adapterOptions}
      allLabel="Semua adapter"
      placeholder="Semua adapter"
      ariaLabel="Filter adapter layanan"
      onchange={() => filters.apply()}
    />
  {/if}

  {#if filters.hasActive}
    <BkButton type="ghost" size="sm" icon="x" onclick={() => filters.reset()}>Reset</BkButton>
  {/if}
</form>
