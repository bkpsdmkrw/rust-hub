import { router } from '@inertiajs/svelte';
import type { CatalogFilters } from '../types/hub';

export type CatalogParams = Record<string, string>;

/** Buang nilai kosong agar URL tetap bersih (`/?q=sim`, bukan `/?q=sim&status=`). */
export function compactParams(params: Record<string, string | null | undefined>): CatalogParams {
  const out: CatalogParams = {};
  for (const [key, value] of Object.entries(params)) {
    const trimmed = value?.trim();
    if (trimmed) out[key] = trimmed;
  }
  return out;
}

/** Kunjungan Inertia partial reload yang seragam untuk seluruh katalog. */
export function visitCatalog(
  path: string,
  params: CatalogParams,
  only: string[],
  onFinish?: () => void,
): void {
  router.get(path, params, {
    only,
    preserveState: true,
    preserveScroll: true,
    replace: true,
    onFinish,
  });
}

interface CatalogFilterOptions {
  path: () => string;
  only: () => string[];
  /** Props `filters` dari server (sumber kebenaran). */
  source: () => CatalogFilters | undefined;
  /** Parameter tetap, mis. `{ tab: 'applications' }`. */
  extra?: () => Record<string, string>;
  /** Apakah filter `adapter` dipakai (false untuk daftar aplikasi). */
  useAdapter?: boolean;
  debounceMs?: number;
}

/**
 * State filter katalog (pencarian, status, adapter) + aksi partial reload.
 * Harus dipanggil saat inisialisasi komponen (memakai `$effect`).
 */
export function createCatalogFilters(options: CatalogFilterOptions) {
  const useAdapter = options.useAdapter ?? true;
  let q = $state('');
  let status = $state('');
  let adapter = $state('');
  let loading = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  // Sinkronkan dari server (navigasi back/forward), tetapi jangan menimpa
  // ketikan pengguna saat request berjalan atau debounce tertunda.
  $effect(() => {
    const filters = options.source();
    if (loading || timer) return;
    q = filters?.q ?? '';
    status = filters?.status ?? '';
    adapter = filters?.adapter ?? '';
  });

  $effect(() => () => clearTimeout(timer));

  const hasActive = $derived(Boolean(q.trim() || status || (useAdapter && adapter)));

  function apply(overrides: Partial<Pick<CatalogFilters, 'q' | 'status' | 'adapter'>> = {}) {
    clearTimeout(timer);
    timer = undefined;
    const params = compactParams({
      ...(options.extra?.() ?? {}),
      q: overrides.q ?? q,
      status: overrides.status ?? status,
      adapter: useAdapter ? (overrides.adapter ?? adapter) : '',
    });
    loading = true;
    visitCatalog(options.path(), params, options.only(), () => {
      loading = false;
    });
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(() => apply(), options.debounceMs ?? 400);
  }

  function reset() {
    q = '';
    status = '';
    adapter = '';
    apply({ q: '', status: '', adapter: '' });
  }

  return {
    get q() {
      return q;
    },
    set q(value: string) {
      q = value;
    },
    get status() {
      return status;
    },
    set status(value: string) {
      status = value;
    },
    get adapter() {
      return adapter;
    },
    set adapter(value: string) {
      adapter = value;
    },
    get loading() {
      return loading;
    },
    get hasActive() {
      return hasActive;
    },
    apply,
    schedule,
    reset,
  };
}
