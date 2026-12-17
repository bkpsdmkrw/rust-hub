<script lang="ts" generics="T">
  /**
   * Daftar generik dengan tiga keadaan baku: memuat, kosong, berisi.
   * `empty` menerima satu aksi jelas (reset filter / masuk portal).
   */
  import type { Snippet } from 'svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import ListSkeleton from '../ui/ListSkeleton.svelte';

  interface Props {
    items: T[];
    loading?: boolean;
    emptyIcon: string;
    emptyTitle: string;
    emptyText: string;
    itemKey: (item: T) => string;
    row: Snippet<[T]>;
    emptyActions?: Snippet;
  }

  let { items, loading = false, emptyIcon, emptyTitle, emptyText, itemKey, row, emptyActions }: Props = $props();
</script>

<div class={['bk-hub-async', loading && items.length ? 'is-loading' : '']} aria-busy={loading}>
  {#if loading && items.length === 0}
    <ListSkeleton />
  {:else if items.length === 0}
    <EmptyState icon={emptyIcon} title={emptyTitle} text={emptyText}>
      {#if emptyActions}{@render emptyActions()}{/if}
    </EmptyState>
  {:else}
    <div class="bk-hub-entry-list">
      {#each items as item (itemKey(item))}
        {@render row(item)}
      {/each}
    </div>
  {/if}
</div>
