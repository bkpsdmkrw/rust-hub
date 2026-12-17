<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkEmpty } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    icon?: string;
    title: string;
    text?: string;
    /** Aksi pertama yang jelas untuk pengguna (tombol/tautan). */
    children?: Snippet;
  }

  let { icon = 'folder', title, text, children }: Props = $props();
</script>

<BkEmpty {icon} {title} {text}>
  {#if children}
    <div class="bk-hub-actions bk-hub-actions-center">
      {@render children()}
    </div>
  {/if}
</BkEmpty>
