<script lang="ts">
  import { BkButton, BkIcon } from '@bkpsdm/ui-kit-svelte';
  import type { BkDateRangeValue } from './types.js';

  interface Props {
    mode?: 'single' | 'range';
    value?: string;
    endValue?: string;
    placeholder?: string;
    disabled?: boolean;
    clearable?: boolean;
    id?: string;
    name?: string;
    onchange?: (range: BkDateRangeValue) => void;
    class?: string;
  }

  const MONTHS_ID = [
    'Januari',
    'Februari',
    'Maret',
    'April',
    'Mei',
    'Juni',
    'Juli',
    'Agustus',
    'September',
    'Oktober',
    'November',
    'Desember',
  ];
  const DOW_ID = ['Min', 'Sen', 'Sel', 'Rab', 'Kam', 'Jum', 'Sab'];

  let {
    mode = 'single',
    value = $bindable(''),
    endValue = $bindable(''),
    placeholder,
    disabled = false,
    clearable = true,
    id,
    name,
    onchange,
    class: className = '',
  }: Props = $props();

  let open = $state(false);
  let rootEl: HTMLDivElement | undefined = $state();

  function todayIso(): string {
    const d = new Date();
    return toIso(d.getFullYear(), d.getMonth(), d.getDate());
  }

  function toIso(year: number, monthZero: number, day: number): string {
    const y = String(year).padStart(4, '0');
    const m = String(monthZero + 1).padStart(2, '0');
    const d = String(day).padStart(2, '0');
    return `${y}-${m}-${d}`;
  }

  function parseIso(iso: string): Date | null {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(iso)) return null;
    const [y, m, d] = iso.split('-').map(Number);
    const dt = new Date(y, m - 1, d);
    return Number.isNaN(dt.getTime()) ? null : dt;
  }

  const initialAnchor = parseIso(value) ?? new Date();
  let viewYear = $state(initialAnchor.getFullYear());
  let viewMonth = $state(initialAnchor.getMonth());

  const displayText = $derived.by(() => {
    if (mode === 'range') {
      if (value && endValue) return `${value} s.d. ${endValue}`;
      if (value) return `${value} — pilih akhir`;
      return '';
    }
    return value;
  });

  const effectivePlaceholder = $derived(
    placeholder ?? (mode === 'range' ? 'Pilih rentang tanggal…' : 'Pilih tanggal…'),
  );

  interface CalendarCell {
    iso: string;
    day: number;
    outside: boolean;
  }

  const cells = $derived.by((): CalendarCell[] => {
    const firstDow = new Date(viewYear, viewMonth, 1).getDay();
    const daysInMonth = new Date(viewYear, viewMonth + 1, 0).getDate();
    const prevMonthDays = new Date(viewYear, viewMonth, 0).getDate();
    const list: CalendarCell[] = [];

    for (let i = firstDow - 1; i >= 0; i--) {
      const prevYear = viewMonth === 0 ? viewYear - 1 : viewYear;
      const prevMonth = viewMonth === 0 ? 11 : viewMonth - 1;
      const day = prevMonthDays - i;
      list.push({ iso: toIso(prevYear, prevMonth, day), day, outside: true });
    }

    for (let d = 1; d <= daysInMonth; d++) {
      list.push({ iso: toIso(viewYear, viewMonth, d), day: d, outside: false });
    }

    const trailing = (7 - (list.length % 7)) % 7;
    for (let d = 1; d <= trailing; d++) {
      const nextYear = viewMonth === 11 ? viewYear + 1 : viewYear;
      const nextMonth = viewMonth === 11 ? 0 : viewMonth + 1;
      list.push({ iso: toIso(nextYear, nextMonth, d), day: d, outside: true });
    }
    return list;
  });

  function shiftMonth(delta: number) {
    let m = viewMonth + delta;
    let y = viewYear;
    if (m < 0) {
      m = 11;
      y -= 1;
    } else if (m > 11) {
      m = 0;
      y += 1;
    }
    viewMonth = m;
    viewYear = y;
  }

  function pickDay(iso: string) {
    if (mode === 'single') {
      value = iso;
      endValue = '';
      open = false;
      onchange?.({ value, endValue: '' });
      return;
    }

    if (!value || (value && endValue)) {
      value = iso;
      endValue = '';
    } else if (iso < value) {
      endValue = value;
      value = iso;
      open = false;
      onchange?.({ value, endValue });
    } else {
      endValue = iso;
      open = false;
      onchange?.({ value, endValue });
    }
  }

  function applyQuickDays(daysBack: number) {
    const end = new Date();
    const start = new Date();
    start.setDate(end.getDate() - daysBack);
    value = toIso(start.getFullYear(), start.getMonth(), start.getDate());
    endValue = mode === 'range' ? toIso(end.getFullYear(), end.getMonth(), end.getDate()) : '';
    open = false;
    onchange?.({ value, endValue });
  }

  function clearDate() {
    value = '';
    endValue = '';
    open = false;
    onchange?.({ value: '', endValue: '' });
  }

  function isSelected(iso: string): boolean {
    if (mode === 'single') return value === iso;
    if (!value) return false;
    if (!endValue) return value === iso;
    return iso >= value && iso <= endValue;
  }

  $effect(() => {
    if (!open || typeof document === 'undefined') return;
    const onClickOutside = (e: MouseEvent) => {
      if (rootEl && !rootEl.contains(e.target as Node)) {
        open = false;
      }
    };
    const onKeydown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') open = false;
    };
    document.addEventListener('mousedown', onClickOutside);
    document.addEventListener('keydown', onKeydown);
    return () => {
      document.removeEventListener('mousedown', onClickOutside);
      document.removeEventListener('keydown', onKeydown);
    };
  });
</script>

<div
  bind:this={rootEl}
  class={['bk-datepicker', open ? 'is-open' : '', className].filter(Boolean).join(' ')}
>
  <div class="bk-datepicker-input">
    <input
      {id}
      {name}
      type="text"
      readonly
      {disabled}
      class="bk-input bk-mono"
      value={displayText}
      placeholder={effectivePlaceholder}
      onclick={() => {
        if (!disabled) open = !open;
      }}
    />
    <BkIcon name="calendar" />
  </div>

  <div class="bk-datepicker-panel" role="dialog" aria-label="Pemilih tanggal">
    <div class="bk-datepicker-head">
      <button
        type="button"
        class="bk-datepicker-nav"
        aria-label="Bulan sebelumnya"
        onclick={() => shiftMonth(-1)}
      >
        <BkIcon name="chevron-left" />
      </button>
      <div class="bk-datepicker-title">{MONTHS_ID[viewMonth]} {viewYear}</div>
      <button
        type="button"
        class="bk-datepicker-nav"
        aria-label="Bulan berikutnya"
        onclick={() => shiftMonth(1)}
      >
        <BkIcon name="chevron-right" />
      </button>
    </div>

    <div class="bk-datepicker-grid">
      {#each DOW_ID as dow (dow)}
        <div class="bk-datepicker-dow">{dow}</div>
      {/each}
      {#each cells as cell (cell.iso)}
        <button
          type="button"
          class={[
            'bk-datepicker-day bk-mono',
            cell.outside ? 'is-outside' : '',
            cell.iso === todayIso() ? 'is-today' : '',
            isSelected(cell.iso) ? 'is-selected' : '',
          ]
            .filter(Boolean)
            .join(' ')}
          onclick={() => pickDay(cell.iso)}
        >
          {cell.day}
        </button>
      {/each}
    </div>

    <div class="bk-datepicker-foot">
      <BkButton type="outline" size="xs" onclick={() => applyQuickDays(0)}>
        Hari ini
      </BkButton>
      {#if mode === 'range'}
        <BkButton type="outline" size="xs" onclick={() => applyQuickDays(6)}>
          7 hari
        </BkButton>
        <BkButton type="outline" size="xs" onclick={() => applyQuickDays(29)}>
          30 hari
        </BkButton>
      {/if}
      {#if clearable && (value || endValue)}
        <BkButton type="ghost" size="xs" onclick={clearDate}>
          Reset
        </BkButton>
      {/if}
    </div>
  </div>
</div>
