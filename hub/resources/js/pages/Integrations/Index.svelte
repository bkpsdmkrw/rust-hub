<script lang="ts">
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import IntegrationCatalog from '../../components/registry/IntegrationCatalog.svelte';
  import ServiceCoverageTable from '../../components/registry/ServiceCoverageTable.svelte';
  import { compactParams, visitCatalog } from '../../lib/catalogFilters.svelte';
  import {
    formatNumberId as n,
    type CatalogFilters,
    type HubOverviewMetrics,
    type PublicIntegrationSummary,
    type ServiceCoverageRow,
  } from '../../types/hub';

  interface Props {
    overview: HubOverviewMetrics;
    service_matrix: ServiceCoverageRow[];
    integrations: PublicIntegrationSummary[];
    filters: CatalogFilters;
    checked_at: string;
  }

  const ONLY = ['integrations', 'filters', 'checked_at'];

  let { overview, service_matrix = [], integrations = [], filters, checked_at }: Props = $props();

  function selectAdapter(adapter: string) {
    visitCatalog('/integrasi', compactParams({ q: filters?.q, status: filters?.status, adapter }), ONLY);
  }
</script>

<svelte:head>
  <title>Integrasi layanan</title>
</svelte:head>

<div class="bk-hub-section">
  <PageHeader eyebrow="Katalog konektor HUB" eyebrowIcon="activity" title="Integrasi layanan eksternal">
    {#snippet lead()}
      <span class="bk-hub-mono bk-fw-700">{n(overview.integrations.total)}</span> integrasi pada
      <span class="bk-hub-mono bk-fw-700">{n(overview.adapters.total)}</span> adapter
      (<span class="bk-hub-mono">{n(overview.integrations.active)}</span> aktif) · pembaruan
      <span class="bk-hub-mono">{checked_at}</span>.
    {/snippet}
    {#snippet actions()}
      <LinkButton href="/" variant="outline" size="sm" icon="home">Kembali ke ringkasan</LinkButton>
      <LinkButton href="/masuk" size="sm" icon="lock">Kelola via SSO</LinkButton>
    {/snippet}
  </PageHeader>
</div>

<div class="bk-hub-section">
  <ServiceCoverageTable rows={service_matrix} selectedAdapter={filters?.adapter ?? ''} onSelectAdapter={selectAdapter} />
</div>

<Panel class="bk-hub-section">
  <IntegrationCatalog
    {integrations}
    serviceMatrix={service_matrix}
    serverFilters={filters}
    path="/integrasi"
    only={ONLY}
    headingLevel="h2"
  />
</Panel>
