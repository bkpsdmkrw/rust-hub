<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    label: string;
    /** Angka/teks utama; tampil monospace tabular. */
    value: string | number;
    variant?: 'box' | 'bento';
    icon?: string;
    foot?: Snippet;
  }

  let { label, value, variant = 'box', icon, foot }: Props = $props();
</script>

<div class={variant === 'bento' ? 'bk-hub-bento-cell' : 'bk-hub-kpi-box'}>
  <div class="bk-hub-kpi-head">
    <div class="bk-hub-kpi-label">{label}</div>
    {#if icon}
      <span class="bk-hub-kpi-icon"><BkIcon name={icon} /></span>
    {/if}
  </div>
  <div class="bk-hub-kpi-num">{value}</div>
  {#if foot}<div class="bk-hub-kpi-foot">{@render foot()}</div>{/if}
</div>
