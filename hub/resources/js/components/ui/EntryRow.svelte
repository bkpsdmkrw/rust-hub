<script lang="ts">
  /** Satu baris daftar entri generik (judul, kode, status, deskripsi, meta). */
  import StatusBadge from './StatusBadge.svelte';
  import type { MetaItem } from '../../types/ui';

  interface Props {
    title: string;
    code: string;
    status: string;
    /** Teks pendamping kode (nama adapter, OPD pemilik, dst.). */
    subtitle?: string;
    description?: string | null;
    meta?: MetaItem[];
    /** `h2` pada halaman penuh, `h3` bila di dalam panel yang sudah punya `h2`. */
    headingLevel?: 'h2' | 'h3';
  }

  let { title, code, status, subtitle, description, meta = [], headingLevel = 'h3' }: Props = $props();
</script>

<article class="bk-hub-entry-row">
  <div class="bk-hub-entry-top">
    <div class="bk-hub-entry-title-wrap">
      <svelte:element this={headingLevel} class="bk-hub-entry-title bk-truncate" {title}>{title}</svelte:element>
      <div class="bk-hub-entry-meta">
        <span class="bk-hub-code-chip">{code}</span>
        {#if subtitle}<span class="bk-truncate">{subtitle}</span>{/if}
      </div>
    </div>
    <StatusBadge {status} />
  </div>

  {#if description}
    <p class="bk-hub-entry-desc bk-hub-clamp-2">{description}</p>
  {/if}

  {#if meta.length}
    <dl class="bk-hub-entry-meta">
      {#each meta as item (item.label)}
        <div class="bk-hub-meta-pair">
          <dt>{item.label}</dt>
          <dd class={item.mono ? 'bk-hub-mono' : ''}>{item.value}</dd>
        </div>
      {/each}
    </dl>
  {/if}
</article>
