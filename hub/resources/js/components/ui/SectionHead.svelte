<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    id?: string;
    title: string;
    subtitle?: string;
    actions?: Snippet;
  }

  let { id, title, subtitle, actions }: Props = $props();
</script>

<div class="bk-hub-section-head">
  <div class="bk-hub-panel-head-text">
    <h2 {id} class="bk-hub-section-title">{title}</h2>
    {#if subtitle}<p class="bk-hub-section-sub">{subtitle}</p>{/if}
  </div>
  {#if actions}<div class="bk-hub-actions">{@render actions()}</div>{/if}
</div>
