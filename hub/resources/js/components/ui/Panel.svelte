<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    title?: string;
    subtitle?: string;
    as?: 'section' | 'aside' | 'div';
    /** Tombol kecil di kanan judul. */
    actions?: Snippet;
    children?: Snippet;
    class?: string;
  }

  let { title, subtitle, as = 'section', actions, children, class: className = '' }: Props = $props();

  const headingId = $props.id();
</script>

<svelte:element
  this={as}
  class={['bk-hub-panel', className]}
  aria-labelledby={title ? headingId : undefined}
>
  {#if title}
    <div class="bk-hub-panel-head">
      <div class="bk-hub-panel-head-text">
        <h2 id={headingId} class="bk-hub-section-title">{title}</h2>
        {#if subtitle}<p class="bk-hub-section-sub">{subtitle}</p>{/if}
      </div>
      {#if actions}<div class="bk-hub-actions">{@render actions()}</div>{/if}
    </div>
  {/if}
  {@render children?.()}
</svelte:element>
