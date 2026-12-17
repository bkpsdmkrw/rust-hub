<script lang="ts">
  import { BkSkeleton } from '@bkpsdm/ui-kit-svelte';

  interface Props {
    rows?: number;
  }

  let { rows = 3 }: Props = $props();
</script>

<div class="bk-hub-skeleton" role="status" aria-live="polite" aria-label="Memuat data">
  <BkSkeleton variant="title" width="45%" />
  {#each { length: rows } as _, i (i)}
    <BkSkeleton variant="text" width={`${100 - i * 9}%`} />
  {/each}
</div>
