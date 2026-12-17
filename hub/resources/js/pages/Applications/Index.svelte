<script lang="ts">
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import ApplicationCatalog from '../../components/registry/ApplicationCatalog.svelte';
  import {
    formatNumberId as n,
    type CatalogFilters,
    type HubOverviewMetrics,
    type PublicApplicationSummary,
  } from '../../types/hub';

  interface Props {
    overview: HubOverviewMetrics;
    applications: PublicApplicationSummary[];
    filters: CatalogFilters;
    checked_at: string;
  }

  let { overview, applications = [], filters, checked_at }: Props = $props();
</script>

<svelte:head>
  <title>Aplikasi pengguna HUB</title>
</svelte:head>

<div class="bk-hub-section">
  <PageHeader eyebrow="Registri konsumen" eyebrowIcon="grid" title="Aplikasi pengguna HUB">
    {#snippet lead()}
      <span class="bk-hub-mono bk-fw-700">{n(overview.applications.total)}</span> aplikasi terdaftar
      (<span class="bk-hub-mono">{n(overview.applications.active)}</span> aktif,
      <span class="bk-hub-mono">{n(overview.applications.suspended)}</span> ditangguhkan) · pembaruan
      <span class="bk-hub-mono">{checked_at}</span>.
    {/snippet}
    {#snippet actions()}
      <LinkButton href="/" variant="outline" size="sm" icon="home">Kembali ke ringkasan</LinkButton>
      <LinkButton href="/masuk" size="sm" icon="lock">Daftarkan via SSO</LinkButton>
    {/snippet}
  </PageHeader>
</div>

<Panel class="bk-hub-section">
  <ApplicationCatalog
    {applications}
    serverFilters={filters}
    path="/aplikasi"
    only={['applications', 'filters', 'checked_at']}
    headingLevel="h2"
  />
</Panel>
