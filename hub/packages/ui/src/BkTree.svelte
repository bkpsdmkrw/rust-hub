<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkEmpty, BkIcon } from '@bkpsdm/ui-kit-svelte';
  import type { BkTreeNode } from './types.js';

  interface Props {
    nodes: BkTreeNode[];
    selectedId?: string | null;
    expandedIds?: string[];
    defaultExpandAll?: boolean;
    onSelect?: (node: BkTreeNode) => void;
    nodeAction?: Snippet<[BkTreeNode]>;
    emptyText?: string;
    class?: string;
  }

  let {
    nodes,
    selectedId = $bindable<string | null>(null),
    expandedIds = $bindable<string[]>([]),
    defaultExpandAll = true,
    onSelect,
    nodeAction,
    emptyText = 'Belum ada struktur pohon field.',
    class: className = '',
  }: Props = $props();

  let initialized = $state(false);

  function collectIds(items: BkTreeNode[]): string[] {
    const ids: string[] = [];
    for (const item of items) {
      if (item.children && item.children.length > 0) {
        ids.push(item.id, ...collectIds(item.children));
      }
    }
    return ids;
  }

  $effect(() => {
    if (!initialized && defaultExpandAll && nodes.length > 0 && expandedIds.length === 0) {
      expandedIds = collectIds(nodes);
      initialized = true;
    }
  });

  function isExpanded(id: string): boolean {
    return expandedIds.includes(id);
  }

  function toggleExpand(id: string, event: MouseEvent) {
    event.stopPropagation();
    if (isExpanded(id)) {
      expandedIds = expandedIds.filter((item) => item !== id);
    } else {
      expandedIds = [...expandedIds, id];
    }
  }

  function selectNode(node: BkTreeNode) {
    selectedId = node.id;
    onSelect?.(node);
  }
</script>

{#snippet treeBranch(node: BkTreeNode)}
  {@const hasChildren = Boolean(node.children && node.children.length > 0)}
  {@const open = hasChildren && isExpanded(node.id)}
  <div class={['bk-tree-node', open ? 'is-open' : ''].filter(Boolean).join(' ')}>
    <div
      class={['bk-tree-row', selectedId === node.id ? 'is-active' : ''].filter(Boolean).join(' ')}
      role="treeitem"
      aria-selected={selectedId === node.id}
      aria-expanded={hasChildren ? open : undefined}
      tabindex="0"
      onclick={() => selectNode(node)}
      onkeydown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          selectNode(node);
        }
      }}
    >
      {#if hasChildren}
        <button
          type="button"
          class="bk-tree-toggle"
          aria-label={open ? `Tutup ${node.label}` : `Buka ${node.label}`}
          onclick={(e) => toggleExpand(node.id, e)}
        >
          <BkIcon name="chevron-right" />
        </button>
      {:else}
        <span class="bk-tree-toggle" aria-hidden="true"></span>
      {/if}

      <BkIcon name={node.icon ?? (hasChildren ? 'folder' : 'file-text')} />

      <span class={['bk-tree-label', node.mono ? 'bk-mono' : ''].filter(Boolean).join(' ')} title={node.label}>
        {node.label}
      </span>

      {#if node.meta}
        <span class="bk-fs-xs bk-muted bk-mono">{node.meta}</span>
      {/if}

      {#if node.badge}
        <span class="bk-tree-badge bk-mono">{node.badge}</span>
      {/if}

      {#if nodeAction}
        <span onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.stopPropagation()} role="none">
          {@render nodeAction(node)}
        </span>
      {/if}
    </div>

    {#if hasChildren && node.children}
      <div class="bk-tree-children" role="group">
        {#each node.children as child (child.id)}
          {@render treeBranch(child)}
        {/each}
      </div>
    {/if}
  </div>
{/snippet}

{#if nodes.length === 0}
  <BkEmpty icon="layers" title="Struktur kosong" text={emptyText} />
{:else}
  <div class={['bk-tree', className].filter(Boolean).join(' ')} role="tree">
    {#each nodes as node (node.id)}
      {@render treeBranch(node)}
    {/each}
  </div>
{/if}
