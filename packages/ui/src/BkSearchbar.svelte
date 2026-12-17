<script lang="ts">
  import { BkButton, BkIcon } from '@bkpsdm/ui-kit-svelte';
  import type { BkSearchSuggestion } from './types.js';

  interface Props {
    value?: string;
    placeholder?: string;
    buttonLabel?: string | null;
    showShortcut?: boolean;
    loading?: boolean;
    suggestions?: BkSearchSuggestion[];
    onsubmit?: (query: string) => void;
    oninput?: (query: string) => void;
    onselectSuggestion?: (item: BkSearchSuggestion) => void;
    class?: string;
  }

  let {
    value = $bindable(''),
    placeholder = 'Cari kode, nama, atau identitas…',
    buttonLabel = 'Cari',
    showShortcut = false,
    loading = false,
    suggestions = [],
    onsubmit,
    oninput,
    onselectSuggestion,
    class: className = '',
  }: Props = $props();

  let inputEl: HTMLInputElement | undefined = $state();
  let focused = $state(false);

  const showSuggestions = $derived(focused && suggestions.length > 0);

  $effect(() => {
    if (!showShortcut || typeof document === 'undefined') return;
    const onKeydown = (e: KeyboardEvent) => {
      const tag = document.activeElement?.tagName ?? '';
      if (e.key === '/' && !/INPUT|TEXTAREA|SELECT/.test(tag) && inputEl) {
        e.preventDefault();
        inputEl.focus();
      }
    };
    document.addEventListener('keydown', onKeydown);
    return () => document.removeEventListener('keydown', onKeydown);
  });

  function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    onsubmit?.(value.trim());
  }

  function clearQuery() {
    value = '';
    oninput?.('');
    onsubmit?.('');
    inputEl?.focus();
  }
</script>

<div class={['bk-searchbar-wrap', className].filter(Boolean).join(' ')}>
  <form class="bk-searchbar" onsubmit={handleSubmit} role="search">
    <BkIcon name="search" />
    <input
      bind:this={inputEl}
      type="search"
      bind:value
      {placeholder}
      aria-label={placeholder}
      onfocus={() => (focused = true)}
      onblur={() => setTimeout(() => (focused = false), 150)}
      oninput={() => oninput?.(value)}
    />
    {#if value}
      <button
        type="button"
        class="bk-icon-btn"
        aria-label="Hapus kata kunci"
        onclick={clearQuery}
      >
        <BkIcon name="x" />
      </button>
    {:else if showShortcut}
      <kbd>/</kbd>
    {/if}
    {#if buttonLabel}
      <BkButton nativeType="submit" size="sm" {loading}>
        {buttonLabel}
      </BkButton>
    {/if}
  </form>

  {#if showSuggestions}
    <div class={['bk-searchbar-suggestions', 'is-visible'].join(' ')} role="listbox">
      {#each suggestions as item (item.id)}
        <button
          type="button"
          class="bk-searchbar-suggestion-item"
          role="option"
          aria-selected="false"
          onclick={() => {
            value = item.label;
            onselectSuggestion?.(item);
          }}
        >
          <span>{item.label}</span>
          {#if item.meta}
            <span class="bk-fs-xs bk-muted bk-mono">{item.meta}</span>
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>
