<script lang="ts">
  /**
   * Combobox dengan pencarian. Reusable untuk filter maupun field form.
   *
   * - `value` bisa di-`bind:`; string kosong = tidak ada pilihan.
   * - `allLabel` menambahkan opsi pertama ("Semua status") yang mengosongkan nilai.
   * - `clearable` mengontrol tombol hapus `[x]` (default `true`; pakai `false` pada field wajib).
   * - Pencarian mencocokkan `label` dan `description`, tanpa membedakan huruf besar/kecil.
   * - Keyboard: ↑ ↓ Home End Enter Esc Tab. Mengikuti pola ARIA combobox + listbox.
   */
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';
  import type { SelectOption } from '../../types/ui';

  interface Props {
    value?: string;
    options: SelectOption[];
    placeholder?: string;
    /** Label opsi "kosong", mis. "Semua adapter". Tanpa ini hanya tombol hapus yang mengosongkan. */
    allLabel?: string;
    emptyText?: string;
    /** Wajib bila tidak ada `<label>` terkait. */
    ariaLabel?: string;
    id?: string;
    name?: string;
    size?: 'sm' | 'md';
    clearable?: boolean;
    invalid?: boolean;
    disabled?: boolean;
    onchange?: (value: string, option: SelectOption | null) => void;
    class?: string;
  }

  let {
    value = $bindable(''),
    options,
    placeholder = 'Cari & pilih…',
    allLabel,
    emptyText = 'Tidak ada yang cocok. Coba kata kunci lain.',
    ariaLabel,
    id,
    name,
    size = 'md',
    clearable = true,
    invalid = false,
    disabled = false,
    onchange,
    class: className = '',
  }: Props = $props();

  const uid = $props.id();
  const listId = `${uid}-list`;
  const optionId = (index: number) => `${uid}-opt-${index}`;

  let open = $state(false);
  let query = $state('');
  let activeIndex = $state(-1);
  let root: HTMLDivElement | undefined = $state();
  let inputEl: HTMLInputElement | undefined = $state();
  let menu: HTMLDivElement | undefined = $state();

  const allOption = $derived<SelectOption | null>(allLabel ? { value: '', label: allLabel } : null);

  const visible = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    const matches = needle
      ? options.filter((o) => `${o.label} ${o.description ?? ''}`.toLowerCase().includes(needle))
      : options;
    // Opsi "Semua" hanya tampil saat tidak sedang mencari.
    return allOption && !needle ? [allOption, ...matches] : matches;
  });

  const selected = $derived(options.find((o) => o.value === value) ?? null);
  const hasValue = $derived(value !== '');
  const showClear = $derived(clearable && hasValue && !disabled);
  const inputText = $derived(open ? query : (selected?.label ?? ''));
  const inputPlaceholder = $derived(open && selected ? selected.label : placeholder);

  function openMenu() {
    if (disabled || open) return;
    open = true;
    const current = visible.findIndex((o) => o.value === value && !o.disabled);
    activeIndex = current >= 0 ? current : firstEnabled(0, 1);
    queueMicrotask(scrollActiveIntoView);
  }

  function closeMenu() {
    open = false;
    query = '';
    activeIndex = -1;
  }

  function toggleMenu() {
    if (disabled) return;
    if (open) {
      closeMenu();
    } else {
      inputEl?.focus();
      openMenu();
    }
  }

  function firstEnabled(from: number, step: 1 | -1): number {
    for (let i = from; i >= 0 && i < visible.length; i += step) {
      if (!visible[i].disabled) return i;
    }
    return -1;
  }

  function move(step: 1 | -1) {
    if (!open) return openMenu();
    if (visible.length === 0) return;
    const start = activeIndex < 0 ? (step === 1 ? 0 : visible.length - 1) : activeIndex + step;
    const next = firstEnabled(Math.max(0, Math.min(start, visible.length - 1)), step);
    if (next >= 0) activeIndex = next;
    scrollActiveIntoView();
  }

  function scrollActiveIntoView() {
    menu?.querySelector<HTMLElement>(`#${CSS.escape(optionId(activeIndex))}`)?.scrollIntoView({
      block: 'nearest',
    });
  }

  function commit(option: SelectOption) {
    if (option.disabled) return;
    value = option.value;
    closeMenu();
    onchange?.(option.value, option.value === '' ? null : option);
  }

  function clear() {
    if (!clearable || disabled) return;
    value = '';
    query = '';
    activeIndex = -1;
    onchange?.('', null);
  }

  function onKeydown(event: KeyboardEvent) {
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        move(1);
        break;
      case 'ArrowUp':
        event.preventDefault();
        move(-1);
        break;
      case 'Home':
        if (open) {
          event.preventDefault();
          activeIndex = firstEnabled(0, 1);
          scrollActiveIntoView();
        }
        break;
      case 'End':
        if (open) {
          event.preventDefault();
          activeIndex = firstEnabled(visible.length - 1, -1);
          scrollActiveIntoView();
        }
        break;
      case 'Enter':
        if (open && activeIndex >= 0 && visible[activeIndex]) {
          event.preventDefault();
          commit(visible[activeIndex]);
        }
        break;
      case 'Escape':
        if (open) {
          event.preventDefault();
          closeMenu();
        }
        break;
      case 'Tab':
        closeMenu();
        break;
    }
  }

  function onInput(event: Event) {
    query = (event.currentTarget as HTMLInputElement).value;
    if (!open) open = true;
    activeIndex = firstEnabled(0, 1);
  }

  // Tutup saat fokus keluar dari seluruh komponen (klik di luar atau Tab).
  function onFocusOut(event: FocusEvent) {
    const next = event.relatedTarget as Node | null;
    if (!next || !root?.contains(next)) closeMenu();
  }

  // Tutup saat pointer menekan area luar komponen meskipun fokus tidak berubah.
  $effect(() => {
    if (!open || typeof document === 'undefined') return;
    const onPointerDown = (event: PointerEvent) => {
      if (root && !root.contains(event.target as Node)) {
        closeMenu();
      }
    };
    document.addEventListener('pointerdown', onPointerDown);
    return () => document.removeEventListener('pointerdown', onPointerDown);
  });
</script>

<div
  bind:this={root}
  class={[
    'bk-select-search',
    'bk-hub-select',
    size === 'sm' ? 'bk-hub-select-sm' : '',
    showClear ? 'has-clear' : '',
    open ? 'is-open' : '',
    className,
  ]}
  onfocusout={onFocusOut}
>
  {#if name}
    <input type="hidden" {name} value={value} />
  {/if}

  <input
    bind:this={inputEl}
    {id}
    class={['bk-input', size === 'sm' ? 'bk-input-sm' : '', invalid ? 'is-invalid' : '']}
    type="text"
    role="combobox"
    autocomplete="off"
    spellcheck="false"
    aria-label={ariaLabel}
    aria-autocomplete="list"
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls={listId}
    aria-activedescendant={open && activeIndex >= 0 ? optionId(activeIndex) : undefined}
    aria-invalid={invalid || undefined}
    placeholder={inputPlaceholder}
    value={inputText}
    {disabled}
    onfocus={openMenu}
    onclick={openMenu}
    oninput={onInput}
    onkeydown={onKeydown}
  />

  {#if clearable}
    <button
      type="button"
      tabindex="-1"
      data-select-clear=""
      class={showClear ? 'is-visible' : ''}
      aria-label="Hapus pilihan"
      onmousedown={(e) => e.preventDefault()}
      onclick={clear}
    >
      <BkIcon name="x" />
    </button>
  {/if}

  <button
    type="button"
    tabindex="-1"
    data-select-toggle=""
    aria-label={open ? 'Tutup daftar pilihan' : 'Buka daftar pilihan'}
    {disabled}
    onmousedown={(e) => e.preventDefault()}
    onclick={toggleMenu}
  >
    <BkIcon name="chevron-down" />
  </button>

  <div bind:this={menu} id={listId} class="bk-select-menu" role="listbox" aria-label={ariaLabel}>
    {#each visible as option, index (option.value)}
      <button
        type="button"
        tabindex="-1"
        id={optionId(index)}
        role="option"
        aria-selected={option.value === value}
        aria-disabled={option.disabled || undefined}
        class={[
          'bk-select-option',
          option.value === value ? 'is-selected' : '',
          index === activeIndex ? 'is-active' : '',
        ]}
        onmousedown={(e) => e.preventDefault()}
        onmousemove={() => !option.disabled && (activeIndex = index)}
        onclick={() => commit(option)}
      >
        <span class="bk-hub-select-text">
          <span class="bk-truncate">{option.label}</span>
          {#if option.description}
            <span class="bk-hub-select-desc bk-truncate">{option.description}</span>
          {/if}
        </span>
        <BkIcon name="check" />
      </button>
    {:else}
      <div class="bk-select-empty is-visible" role="status">{emptyText}</div>
    {/each}
  </div>
</div>
