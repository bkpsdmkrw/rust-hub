<script lang="ts">
  import { router } from '@inertiajs/svelte';
  import { BkBadge, BkButton, BkIcon } from '@bkpsdm/ui-kit-svelte';
  import CatalogDirectory from '../components/registry/CatalogDirectory.svelte';
  import HubConnectionBeam from '../components/registry/HubConnectionBeam.svelte';
  import RegistryStatusChecker from '../components/registry/RegistryStatusChecker.svelte';
  import ServiceCoverageTable from '../components/registry/ServiceCoverageTable.svelte';
  import LinkButton from '../components/ui/LinkButton.svelte';
  import Metric from '../components/ui/Metric.svelte';
  import Panel from '../components/ui/Panel.svelte';
  import PolicyItem from '../components/ui/PolicyItem.svelte';
  import SectionHead from '../components/ui/SectionHead.svelte';
  import { compactParams, visitCatalog } from '../lib/catalogFilters.svelte';
  import {
    formatNumberId as n,
    type CatalogFilters,
    type HubOverviewMetrics,
    type PublicApplicationSummary,
    type PublicIntegrationSummary,
    type ServiceCoverageRow,
  } from '../types/hub';

  interface Props {
    overview: HubOverviewMetrics;
    service_matrix: ServiceCoverageRow[];
    integrations: PublicIntegrationSummary[];
    applications: PublicApplicationSummary[];
    filters: CatalogFilters;
    checked_at: string;
  }

  let { overview, service_matrix = [], integrations = [], applications = [], filters, checked_at }: Props = $props();

  let refreshing = $state(false);

  function refresh() {
    refreshing = true;
    router.reload({
      only: ['overview', 'service_matrix', 'integrations', 'applications', 'checked_at'],
      onFinish: () => (refreshing = false),
    });
  }

  function selectAdapter(adapter: string) {
    visitCatalog(
      '/',
      compactParams({ q: filters?.q, status: filters?.status, adapter }),
      ['integrations', 'filters'],
    );
  }
</script>

<svelte:head>
  <title>Beranda registri &amp; integrasi</title>
</svelte:head>

<section class="bk-hub-section bk-hub-hero-showcase" aria-label="Ringkasan platform BKPSDM HUB">
  <div class="bk-hub-hero-backdrop" aria-hidden="true"></div>

  <div class="bk-hub-hero-top">
    <div class="bk-hub-hero-copy">
      <div>
        <div class="bk-hub-status-pill">
          <span class="bk-hub-status-pill-tag bk-hub-mono">HUB v2</span>
          <span class={['bk-hub-health-dot', overview.database_ok ? '' : 'is-error'].join(' ')} aria-hidden="true"></span>
          <span>BKPSDM Kab. Karawang · Gateway integrasi terpusat</span>
        </div>

        <h1 class="bk-hub-h1 bk-hub-hero-title">
          Registri aplikasi &amp; <span class="bk-hub-title-accent">integrasi layanan</span>
        </h1>

        <p class="bk-hub-lead">
          Satu titik kontrol untuk menghubungkan aplikasi internal BKPSDM dengan <strong>SIM-ASN</strong>,
          <strong>SI-ASN BKN</strong>, <strong>TTE</strong>, dan API mitra, tanpa menanam kredensial di tiap aplikasi.
        </p>
      </div>

      <div class="bk-hub-stack">
        <div class="bk-hub-actions">
          <LinkButton href="/integrasi" icon="activity">Telusuri integrasi</LinkButton>
          <LinkButton href="/aplikasi" variant="outline" icon="grid">Daftar aplikasi</LinkButton>
          <BkButton type="ghost" icon="refresh" loading={refreshing} onclick={refresh}>
            {refreshing ? 'Menyegarkan…' : 'Segarkan data'}
          </BkButton>
        </div>

        <div class="bk-hub-hero-meta">
          <span class="bk-hub-hero-meta-item">
            <BkIcon name="lock" /><span>Kredensial terenkripsi AES-256-GCM (ADR-010)</span>
          </span>
          <span class="bk-hub-hero-meta-item">
            <BkIcon name="clock" /><span>Pembaruan: <span class="bk-hub-mono">{checked_at}</span></span>
          </span>
        </div>
      </div>
    </div>

    <HubConnectionBeam
      {applications}
      serviceMatrix={service_matrix}
      {overview}
      selectedAdapter={filters?.adapter ?? ''}
      onSelectAdapter={selectAdapter}
    />
  </div>

  <aside class="bk-hub-bento-telemetry" aria-label="Telemetri langsung registri HUB">
    <div class="bk-hub-bento-head">
      <div class="bk-hub-bento-head-left">
        <span class="bk-hub-bento-title">
          <BkIcon name="activity" />
          <span>Telemetri langsung HUB</span>
        </span>
        <span class="bk-hub-bento-sub">Dihitung langsung dari PostgreSQL</span>
      </div>
      <BkBadge type={overview.database_ok ? 'success' : 'danger'} soft dot>
        {overview.database_ok ? 'Tersambung' : 'Terputus'}
      </BkBadge>
    </div>

    <div class="bk-hub-bento-grid">
      <Metric variant="bento" icon="grid" label="Aplikasi pengguna HUB" value={n(overview.applications.total)}>
        {#snippet foot()}
          <span class="bk-hub-mono bk-fw-700">{n(overview.applications.active)}</span> aktif ·
          <span class="bk-hub-mono">{n(overview.applications.suspended)}</span> ditangguhkan
        {/snippet}
      </Metric>

      <Metric variant="bento" icon="activity" label="Integrasi layanan" value={n(overview.integrations.total)}>
        {#snippet foot()}
          <span class="bk-hub-mono bk-fw-700">{n(overview.integrations.active)}</span> aktif ·
          <span class="bk-hub-mono">{n(overview.integrations.testing)}</span> uji coba
        {/snippet}
      </Metric>

      <Metric variant="bento" icon="layers" label="Adapter terdaftar" value={n(overview.adapters.total)}>
        {#snippet foot()}
          <span class="bk-hub-mono bk-fw-700">{n(overview.adapters.custom)}</span> kustom ·
          <span class="bk-hub-mono">{n(overview.integrations.platform_owned)}</span> platform /
          <span class="bk-hub-mono">{n(overview.integrations.app_owned)}</span> app
        {/snippet}
      </Metric>

      <Metric variant="bento" icon="arrow-swap" label="Endpoint terdaftar" value={n(overview.endpoints.total)}>
        {#snippet foot()}
          <span class="bk-hub-mono bk-fw-700">{n(overview.endpoints.inbound)}</span> masuk ·
          <span class="bk-hub-mono">{n(overview.endpoints.outbound)}</span> keluar
        {/snippet}
      </Metric>
    </div>
  </aside>
</section>

<section class="bk-hub-section" aria-labelledby="coverage-heading">
  <SectionHead
    id="coverage-heading"
    title="Cakupan layanan & integrasi HUB"
    subtitle="Jumlah integrasi HUB ke SIM-ASN, SI-ASN, TTE, dan konektor REST generik."
  >
    {#snippet actions()}
      {#if filters?.adapter}
        <BkButton type="outline" size="xs" icon="x" onclick={() => selectAdapter('')}>
          Hapus filter: <span class="bk-hub-mono">{filters.adapter}</span>
        </BkButton>
      {/if}
    {/snippet}
  </SectionHead>

  <ServiceCoverageTable
    rows={service_matrix}
    selectedAdapter={filters?.adapter ?? ''}
    loading={refreshing}
    onSelectAdapter={selectAdapter}
  />
</section>

<section class="bk-hub-section bk-hub-workspace-grid" aria-label="Direktori dan verifikasi kode">
  <CatalogDirectory {integrations} {applications} serviceMatrix={service_matrix} serverFilters={filters} />

  <div class="bk-hub-sidebar-stack">
    <RegistryStatusChecker />

    <Panel
      as="aside"
      title="Arsitektur & keamanan terkunci"
      subtitle="Kontrol teknis yang ditegakkan pada seluruh koneksi HUB."
    >
      <div class="bk-hub-policy-list">
        <PolicyItem icon="lock" title="Kredensial write-only (ADR-010)">
          Rahasia dienkripsi AES-256-GCM dengan key ring dan tidak pernah muncul di API atau halaman publik.
        </PolicyItem>
        <PolicyItem icon="shield" title="Isolasi aplikasi ketat (ADR-004)">
          Token JWT terikat ke <span class="bk-hub-mono">application_id</span>; akses lintas entitas ditolak 404.
        </PolicyItem>
        <PolicyItem icon="user" title="Portal admin via SSO SIM-ASN (ADR-012)">
          Akses operasional memakai delegasi OAuth2 + PKCE SIM-ASN tanpa kata sandi lokal.
        </PolicyItem>
      </div>
    </Panel>
  </div>
</section>
