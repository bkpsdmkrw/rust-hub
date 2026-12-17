<script lang="ts">
  import { BkBadge } from '@bkpsdm/ui-kit-svelte';
  import { getStatusPresentation } from '../../types/hub';

  interface Props {
    /** Kode status mentah dari server (`active`, `testing`, `draft`, ...). */
    status: string;
    dot?: boolean;
  }

  let { status, dot = true }: Props = $props();
  const view = $derived(getStatusPresentation(status));
</script>

<BkBadge type={view.badgeType} soft={view.soft} {dot} class="bk-hub-status">{view.label}</BkBadge>
