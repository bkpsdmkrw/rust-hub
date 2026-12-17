<script lang="ts">
  import { BkBadge } from '@bkpsdm/ui-kit-svelte';
  import LinkButton from '../components/ui/LinkButton.svelte';
  import PageHeader from '../components/ui/PageHeader.svelte';

  interface Props {
    status?: number;
    message?: string;
    error?: { status?: number; message?: string };
  }

  let { status, message, error }: Props = $props();

  const code = $derived(error?.status ?? status ?? 404);
  const title = $derived(code === 404 ? 'Halaman tidak ditemukan' : 'Terjadi kendala permintaan');
  const detail = $derived(
    error?.message ?? message ?? 'Rute yang Anda akses tidak tersedia pada portal publik BKPSDM HUB.',
  );
</script>

<svelte:head>
  <title>{code} — {title}</title>
</svelte:head>

<div class="bk-hub-narrow bk-hub-panel bk-hub-stack">
  <PageHeader eyebrow="Respons HTTP" eyebrowIcon="alert" {title}>
    {#snippet lead()}{detail}{/snippet}
    {#snippet actions()}
      <BkBadge type={code >= 500 ? 'danger' : 'warning'} soft><span class="bk-hub-mono">{code}</span></BkBadge>
    {/snippet}
  </PageHeader>

  <div class="bk-hub-actions">
    <LinkButton href="/" icon="home">Kembali ke beranda HUB</LinkButton>
    <LinkButton href="/integrasi" variant="outline" icon="activity">Lihat integrasi</LinkButton>
  </div>
</div>
