<script lang="ts">
  import SegmentedTabs from '../ui/SegmentedTabs.svelte';
  import Panel from '../ui/Panel.svelte';
  import IntegrationCatalog from './IntegrationCatalog.svelte';
  import ApplicationCatalog from './ApplicationCatalog.svelte';
  import { visitCatalog } from '../../lib/catalogFilters.svelte';
  import {
    formatNumberId,
    type CatalogFilters,
    type PublicApplicationSummary,
    type PublicIntegrationSummary,
    type ServiceCoverageRow,
  } from '../../types/hub';

  interface Props {
    integrations: PublicIntegrationSummary[];
    applications: PublicApplicationSummary[];
    serviceMatrix: ServiceCoverageRow[];
    serverFilters: CatalogFilters;
  }

  const ONLY = ['integrations', 'applications', 'filters'];

  let { integrations, applications, serviceMatrix, serverFilters }: Props = $props();

  type Tab = 'integrations' | 'applications';
  let tab = $state<Tab>('integrations');
  $effect(() => {
    tab = serverFilters?.tab === 'applications' ? 'applications' : 'integrations';
  });

  const tabs = $derived([
    { value: 'integrations', label: 'Integrasi layanan', icon: 'activity', count: integrations.length },
    { value: 'applications', label: 'Aplikasi pengguna HUB', icon: 'grid', count: applications.length },
  ]);

  function switchTab(next: string) {
    if (next === tab) return;
    tab = next as Tab;
    // Pindah tab mereset filter agar daftar baru tidak tampak "kosong" karena filter lama.
    visitCatalog('/', next === 'applications' ? { tab: next } : {}, ONLY);
  }
</script>

<Panel title="Direktori registri" subtitle={`${formatNumberId(integrations.length)} integrasi · ${formatNumberId(applications.length)} aplikasi pada tampilan ini`}>
  <div class="bk-hub-stack">
    <SegmentedTabs items={tabs} value={tab} ariaLabel="Kategori registri" onchange={switchTab} />

    <div role="tabpanel" id={`panel-${tab}`} aria-labelledby={`tab-${tab}`}>
      {#if tab === 'integrations'}
        <IntegrationCatalog {integrations} {serviceMatrix} {serverFilters} path="/" only={ONLY} />
      {:else}
        <ApplicationCatalog
          {applications}
          {serverFilters}
          path="/"
          only={ONLY}
          extra={{ tab: 'applications' }}
        />
      {/if}
    </div>
  </div>
</Panel>
