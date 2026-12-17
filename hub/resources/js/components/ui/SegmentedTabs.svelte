<script lang="ts">
  /** Tab segmented yang dapat dipakai ulang (ARIA tablist, navigasi panah). */
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';
  import type { TabItem } from '../../types/ui';

  interface Props {
    items: TabItem[];
    value: string;
    ariaLabel: string;
    onchange: (value: string) => void;
  }

  let { items, value, ariaLabel, onchange }: Props = $props();

  let buttons: HTMLButtonElement[] = $state([]);

  function onKeydown(event: KeyboardEvent, index: number) {
    const last = items.length - 1;
    const target =
      event.key === 'ArrowRight' ? (index === last ? 0 : index + 1)
      : event.key === 'ArrowLeft' ? (index === 0 ? last : index - 1)
      : event.key === 'Home' ? 0
      : event.key === 'End' ? last
      : -1;
    if (target < 0) return;
    event.preventDefault();
    buttons[target]?.focus();
    onchange(items[target].value);
  }
</script>

<div class="bk-hub-tab-strip" role="tablist" aria-label={ariaLabel}>
  {#each items as item, index (item.value)}
    <button
      bind:this={buttons[index]}
      type="button"
      role="tab"
      id={`tab-${item.value}`}
      aria-selected={value === item.value}
      aria-controls={`panel-${item.value}`}
      tabindex={value === item.value ? 0 : -1}
      class={['bk-hub-tab-btn', value === item.value ? 'is-active' : '']}
      onclick={() => onchange(item.value)}
      onkeydown={(e) => onKeydown(e, index)}
    >
      {#if item.icon}<BkIcon name={item.icon} />{/if}
      <span>{item.label}</span>
      {#if item.count !== undefined}<span class="bk-hub-mono">({item.count})</span>{/if}
    </button>
  {/each}
</div>
