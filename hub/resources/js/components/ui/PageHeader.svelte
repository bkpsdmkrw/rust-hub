<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    eyebrow?: string;
    eyebrowIcon?: string;
    title: string;
    /** Paragraf pengantar (boleh berisi markup). */
    lead?: Snippet;
    /** Tombol/tautan di sisi kanan (turun ke bawah di mobile). */
    actions?: Snippet;
    /** Ukuran judul: `lg` untuk hero, `md` untuk halaman dalam. */
    size?: 'md' | 'lg';
  }

  let { eyebrow, eyebrowIcon, title, lead, actions, size = 'md' }: Props = $props();
</script>

<header class="bk-hub-page-header">
  <div class="bk-hub-page-header-main">
    {#if eyebrow}
      <div class="bk-hub-eyebrow">
        {#if eyebrowIcon}<BkIcon name={eyebrowIcon} />{/if}
        <span>{eyebrow}</span>
      </div>
    {/if}
    <h1 class={['bk-hub-h1', size === 'md' ? 'bk-hub-h1-md' : '']}>{title}</h1>
    {#if lead}
      <p class="bk-hub-lead">{@render lead()}</p>
    {/if}
  </div>
  {#if actions}
    <div class="bk-hub-actions">{@render actions()}</div>
  {/if}
</header>
