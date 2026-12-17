<script lang="ts" generics="T extends Record<string, unknown>">
  import type { Snippet } from 'svelte';
  import {
    BkCheckbox,
    BkEmpty,
    BkIcon,
    BkPagination,
    BkSkeleton,
  } from '@bkpsdm/ui-kit-svelte';
  import type {
    BkDataTableColumn,
    BkDataTablePagination,
    BkDataTableSort,
  } from './types.js';

  interface Props {
    columns: BkDataTableColumn<T>[];
    rows: T[];
    rowKey?: (row: T, index: number) => string | number;
    loading?: boolean;
    skeletonRows?: number;
    emptyTitle?: string;
    emptyText?: string;
    emptyIcon?: string;
    empty?: Snippet;
    selectable?: boolean;
    selectedKeys?: Array<string | number>;
    onSelectChange?: (keys: Array<string | number>) => void;
    bulkActions?: Snippet<[Array<string | number>]>;
    sort?: BkDataTableSort | null;
    onSortChange?: (sort: BkDataTableSort) => void;
    pagination?: BkDataTablePagination | null;
    onPageChange?: (page: number) => void;
    compact?: boolean;
    striped?: boolean;
    hover?: boolean;
    caption?: string;
    toolsLeft?: Snippet;
    toolsRight?: Snippet;
    footer?: Snippet;
    onRowClick?: (row: T) => void;
    class?: string;
  }

  let {
    columns,
    rows,
    rowKey = (row, index) => {
      const id = row['id'] ?? row['code'];
      return typeof id === 'string' || typeof id === 'number' ? id : index;
    },
    loading = false,
    skeletonRows = 5,
    emptyTitle = 'Belum ada data',
    emptyText = 'Tidak ada entri yang cocok dengan kriteria saat ini.',
    emptyIcon = 'database',
    empty,
    selectable = false,
    selectedKeys = $bindable<Array<string | number>>([]),
    onSelectChange,
    bulkActions,
    sort = null,
    onSortChange,
    pagination = null,
    onPageChange,
    compact = false,
    striped = false,
    hover = true,
    caption = 'Tabel data',
    toolsLeft,
    toolsRight,
    footer,
    onRowClick,
    class: className = '',
  }: Props = $props();

  const rowKeys = $derived(rows.map((row, idx) => rowKey(row, idx)));
  const allSelected = $derived(
    rows.length > 0 && rowKeys.every((key) => selectedKeys.includes(key)),
  );
  const totalPages = $derived(
    pagination
      ? Math.max(1, pagination.pages ?? Math.ceil(pagination.total / Math.max(1, pagination.perPage)))
      : 1,
  );

  function toggleAll() {
    if (allSelected) {
      const remaining = selectedKeys.filter((k) => !rowKeys.includes(k));
      selectedKeys = remaining;
      onSelectChange?.(remaining);
    } else {
      const merged = Array.from(new Set([...selectedKeys, ...rowKeys]));
      selectedKeys = merged;
      onSelectChange?.(merged);
    }
  }

  function toggleRow(key: string | number) {
    const next = selectedKeys.includes(key)
      ? selectedKeys.filter((k) => k !== key)
      : [...selectedKeys, key];
    selectedKeys = next;
    onSelectChange?.(next);
  }

  function handleSort(col: BkDataTableColumn<T>) {
    if (!col.sortable || !onSortChange) return;
    const nextDir: 'asc' | 'desc' =
      sort && sort.key === col.key && sort.dir === 'asc' ? 'desc' : 'asc';
    onSortChange({ key: col.key, dir: nextDir });
  }

  function formatCell(row: T, col: BkDataTableColumn<T>): string {
    if (col.render) {
      const val = col.render(row);
      return val === null || val === undefined || val === '' ? '—' : String(val);
    }
    const raw = row[col.key];
    return raw === null || raw === undefined || raw === '' ? '—' : String(raw);
  }

  function alignStyle(align?: 'left' | 'center' | 'right', width?: string): string | undefined {
    const parts: string[] = [];
    if (align === 'center') parts.push('text-align:center');
    if (align === 'right') parts.push('text-align:right');
    if (width) parts.push(`width:${width}`);
    return parts.length > 0 ? parts.join(';') : undefined;
  }
</script>

<div class={['bk-datatable', className].filter(Boolean).join(' ')}>
  {#if toolsLeft || toolsRight || (selectable && selectedKeys.length > 0 && bulkActions)}
    <div class="bk-table-tools">
      <div class="bk-tools-left">
        {#if selectable && selectedKeys.length > 0 && bulkActions}
          <span class="bk-fs-xs bk-fw-700 bk-mono">{selectedKeys.length} dipilih</span>
          {@render bulkActions(selectedKeys)}
        {/if}
        {#if toolsLeft}
          {@render toolsLeft()}
        {/if}
      </div>
      {#if toolsRight}
        <div class="bk-tools-right">
          {@render toolsRight()}
        </div>
      {/if}
    </div>
  {/if}

  <div class="bk-table-wrap">
    {#if loading}
      <table
        class={[
          'bk-table',
          compact ? 'bk-table-compact' : '',
        ]
          .filter(Boolean)
          .join(' ')}
      >
        <caption class="bk-visually-hidden">{caption}</caption>
        <thead>
          <tr>
            {#if selectable}
              <th scope="col" style="width:42px"><span class="bk-visually-hidden">Pilih</span></th>
            {/if}
            {#each columns as col (col.key)}
              <th scope="col" style={alignStyle(col.align, col.width)}>{col.label}</th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each { length: skeletonRows } as _, rowIdx (rowIdx)}
            <tr>
              {#if selectable}
                <td><BkSkeleton variant="text" width="18px" /></td>
              {/if}
              {#each columns as col (col.key)}
                <td><BkSkeleton variant="text" width={col.width ?? '75%'} /></td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    {:else if rows.length === 0}
      {#if empty}
        {@render empty()}
      {:else}
        <div class="bk-hub-pad">
          <BkEmpty icon={emptyIcon} title={emptyTitle} text={emptyText} />
        </div>
      {/if}
    {:else}
      <table
        class={[
          'bk-table',
          hover ? 'bk-table-hover' : '',
          striped ? 'bk-table-striped' : '',
          compact ? 'bk-table-compact' : '',
        ]
          .filter(Boolean)
          .join(' ')}
      >
        <caption class="bk-visually-hidden">{caption}</caption>
        <thead>
          <tr>
            {#if selectable}
              <th scope="col" style="width:42px">
                <BkCheckbox
                  checked={allSelected}
                  aria-label="Pilih semua baris"
                  onchange={toggleAll}
                />
              </th>
            {/if}
            {#each columns as col (col.key)}
              {@const isSorted = sort?.key === col.key}
              <th
                scope="col"
                style={alignStyle(col.align, col.width)}
                class={col.sortable ? 'bk-th-sort' : ''}
                aria-sort={isSorted
                  ? sort?.dir === 'asc'
                    ? 'ascending'
                    : 'descending'
                  : undefined}
              >
                {#if col.sortable}
                  <button
                    type="button"
                    class="bk-datatable-sort-btn"
                    onclick={() => handleSort(col)}
                  >
                    <span>{col.label}</span>
                    <BkIcon
                      name={isSorted
                        ? sort?.dir === 'asc'
                          ? 'trend-up'
                          : 'trend-down'
                        : 'arrow-swap'}
                    />
                  </button>
                {:else}
                  {col.label}
                {/if}
              </th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each rows as row, index (rowKey(row, index))}
            {@const key = rowKey(row, index)}
            {@const isChecked = selectedKeys.includes(key)}
            <tr
              class={[
                isChecked ? 'is-selected' : '',
                onRowClick ? 'bk-datatable-row-clickable' : '',
              ]
                .filter(Boolean)
                .join(' ')}
              onclick={() => onRowClick?.(row)}
            >
              {#if selectable}
                <td onclick={(e) => e.stopPropagation()}>
                  <BkCheckbox
                    checked={isChecked}
                    aria-label={`Pilih baris ${String(key)}`}
                    onchange={() => toggleRow(key)}
                  />
                </td>
              {/if}
              {#each columns as col (col.key)}
                <td
                  style={alignStyle(col.align, col.width)}
                  class={col.mono ? 'bk-mono' : ''}
                >
                  {#if col.cell}
                    {@render col.cell(row, col)}
                  {:else}
                    {formatCell(row, col)}
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}

    {#if pagination || footer}
      <div class="bk-table-foot bk-datatable-foot">
        <div class="bk-datatable-foot-info">
          {#if footer}
            {@render footer()}
          {:else if pagination}
            <span class="bk-mono">
              Halaman {pagination.page} dari {totalPages} · Total {new Intl.NumberFormat('id-ID').format(pagination.total)} data
            </span>
          {/if}
        </div>
        {#if pagination && totalPages > 1}
          <BkPagination
            page={pagination.page}
            pages={totalPages}
            inertia={false}
            onchange={(nextPage) => onPageChange?.(nextPage)}
          />
        {/if}
      </div>
    {/if}
  </div>
</div>
