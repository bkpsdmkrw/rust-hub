<script lang="ts">
  import type { Snippet } from 'svelte';
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    icon: string;
    title: string;
    children: Snippet;
  }

  let { icon, title, children }: Props = $props();
</script>

<div class="bk-hub-policy-item">
  <span class="bk-hub-policy-icon"><BkIcon name={icon} /></span>
  <div class="bk-hub-min-0">
    <div class="bk-hub-policy-title">{title}</div>
    <div class="bk-hub-policy-text">{@render children()}</div>
  </div>
</div>
