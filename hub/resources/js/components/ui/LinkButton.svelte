<script lang="ts">
  /**
   * Tautan navigasi internal (Inertia `<Link>`) yang tampil sebagai tombol UI Kit.
   * Gunakan ini — bukan `<a href>` — untuk semua navigasi internal.
   */
  import type { Snippet } from 'svelte';
  import { Link } from '@inertiajs/svelte';
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    href: string;
    variant?: 'primary' | 'outline' | 'ghost';
    size?: 'sm' | 'md';
    icon?: string;
    block?: boolean;
    children: Snippet;
    onclick?: (event: MouseEvent) => void;
  }

  let { href, variant = 'primary', size = 'md', icon, block = false, children, onclick }: Props = $props();
</script>

<Link
  {href}
  {onclick}
  class={['bk-btn', `bk-btn-${variant}`, size === 'sm' ? 'bk-btn-sm' : '', block ? 'bk-btn-block' : '']
    .filter(Boolean)
    .join(' ')}
>
  {#if icon}<BkIcon name={icon} />{/if}
  <span>{@render children()}</span>
</Link>
