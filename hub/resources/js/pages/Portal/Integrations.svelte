<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { page, router } from '@inertiajs/svelte';
  import {
    BkAlert,
    BkBadge,
    BkButton,
    BkField,
    BkInput,
    BkModal,
    BkSelect,
  } from '@bkpsdm/ui-kit-svelte';
  import {
    BkDataTable,
    BkSearchbar,
    BkStepper,
    JsonSchemaForm,
    type BkDataTableColumn,
    type BkStepperStep,
  } from '@hub/ui';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import { getAuthTypeLabel, INTEGRATION_STATUS_OPTIONS } from '../../types/hub';
  import {
    canPortalOperate,
    formatDateTimeId,
    type PortalAdapterInfo,
    type PortalAdminUser,
    type PortalApplicationRow,
    type PortalIntegrationRow,
  } from '../../types/portal';

  interface Props {
    integrations: PortalIntegrationRow[];
    adapters: PortalAdapterInfo[];
    applications: Pick<PortalApplicationRow, 'id' | 'code' | 'name'>[];
    filters?: { q?: string; status?: string; adapter?: string };
  }

  let { integrations = [], adapters = [], applications = [], filters = {} }: Props = $props();

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const admin = $derived((shared['portal_admin'] ?? null) as PortalAdminUser | null);
  const errors = $derived((shared['errors'] ?? {}) as Record<string, string>);
  const canOperate = $derived(canPortalOperate(admin?.role));

  let searchQuery = $state('');
  let statusFilter = $state('');
  let adapterFilter = $state('');

  $effect(() => {
    searchQuery = filters?.q ?? '';
    statusFilter = filters?.status ?? '';
    adapterFilter = filters?.adapter ?? '';
  });

  // Wizard pembuatan integrasi baru berbasis config_schema (T09).
  let wizardOpen = $state(false);
  let activeStep = $state(0);
  let submitting = $state(false);
  let selectedAdapterKey = $state('');
  let applicationId = $state('');
  let code = $state('');
  let name = $state('');
  let category = $state('directory');
  let authType = $state('oauth2_cc');
  let timeoutMs = $state('15000');
  let configValues = $state<Record<string, unknown>>({});

  $effect(() => {
    if (!selectedAdapterKey && adapters.length > 0) {
      selectedAdapterKey = adapters[0].key;
    }
  });

  const selectedAdapter = $derived(
    adapters.find((a) => a.key === selectedAdapterKey) ?? adapters[0] ?? null,
  );

  const wizardSteps: BkStepperStep[] = [
    {
      key: 'identity',
      label: 'Identitas & Adapter',
      description: 'Pilih jenis adapter dan kepemilikan platform atau aplikasi.',
    },
    {
      key: 'schema-config',
      label: 'Konfigurasi Skema',
      description: 'Field di bawah dibangkitkan otomatis dari adapters.config_schema tanpa kode khusus.',
    },
    {
      key: 'review',
      label: 'Tinjau & Simpan',
      description: 'Integrasi dibuat dalam status draf hingga kredensial diisi dan uji koneksi 4 tahap lulus.',
    },
  ];

  function applyFilters() {
    router.get(
      '/portal/integrasi',
      {
        q: searchQuery || undefined,
        status: statusFilter || undefined,
        adapter: adapterFilter || undefined,
      },
      { preserveState: true, replace: true },
    );
  }

  function submitWizard() {
    submitting = true;
    const baseUrl =
      typeof configValues['base_url'] === 'string' ? configValues['base_url'] : '';

    router.post(
      '/portal/integrasi',
      {
        application_id: applicationId || null,
        adapter_key: selectedAdapterKey,
        code: code.trim(),
        name: name.trim(),
        category: category.trim() || 'directory',
        base_url: baseUrl || null,
        auth_type: authType,
        timeout_ms: Number(timeoutMs) || 15000,
        config: configValues as Record<string, never>,
      },
      {
        preserveScroll: true,
        onSuccess: () => {
          wizardOpen = false;
          activeStep = 0;
          code = '';
          name = '';
          configValues = {};
        },
        onFinish: () => {
          submitting = false;
        },
      },
    );
  }

  const columns: BkDataTableColumn<PortalIntegrationRow>[] = [
    { key: 'code', label: 'Kode & Nama' },
    { key: 'adapter_key', label: 'Adapter', mono: true },
    { key: 'ownership', label: 'Kepemilikan' },
    { key: 'auth_type', label: 'Autentikasi' },
    { key: 'endpoints', label: 'Endpoint / Kredensial', align: 'center' },
    { key: 'status', label: 'Status' },
    { key: 'updated_at', label: 'Pembaruan' },
    { key: 'actions', label: 'Aksi', align: 'right' },
  ];
</script>

<svelte:head>
  <title>Integrasi Layanan HUB</title>
</svelte:head>

<PageHeader eyebrow="Katalog & wizard dinamis T09" eyebrowIcon="activity" title="Integrasi Layanan">
  {#snippet lead()}
    Konfigurasi integrasi eksternal dibangkitkan langsung dari
    <span class="bk-mono">adapters.config_schema</span>. Tambah integrasi REST baru tanpa mengubah kode backend.
  {/snippet}
  {#snippet actions()}
    {#if canOperate}
      <BkButton icon="plus" onclick={() => (wizardOpen = true)}>Tambah Integrasi</BkButton>
    {:else}
      <BkBadge type="info" soft>Mode Baca Saja ({admin?.role ?? 'auditor'})</BkBadge>
    {/if}
  {/snippet}
</PageHeader>

{#snippet codeCell(row: PortalIntegrationRow)}
  <div class="bk-fw-700">{row.name}</div>
  <div class="bk-fs-xs bk-muted bk-mono">{row.code}</div>
{/snippet}
{#snippet ownerCell(row: PortalIntegrationRow)}
  {#if row.application_code}
    <BkBadge type="info" soft><span class="bk-mono">{row.application_code}</span></BkBadge>
  {:else}
    <BkBadge type="primary" soft>Platform</BkBadge>
  {/if}
{/snippet}
{#snippet authCell(row: PortalIntegrationRow)}
  <span class="bk-fs-xs">{getAuthTypeLabel(row.auth_type)}</span>
{/snippet}
{#snippet countCell(row: PortalIntegrationRow)}
  <span class="bk-mono bk-fs-xs">
    {row.endpoint_count} ep · {row.active_credential_count} kred
  </span>
{/snippet}
{#snippet statusCell(row: PortalIntegrationRow)}
  <StatusBadge status={row.status} />
{/snippet}
{#snippet updatedCell(row: PortalIntegrationRow)}
  <span class="bk-mono bk-fs-xs">{formatDateTimeId(row.updated_at)}</span>
{/snippet}
{#snippet actionCell(row: PortalIntegrationRow)}
  <LinkButton href={`/portal/integrasi/${row.code}`} size="sm" variant="outline" icon="settings">
    Kelola
  </LinkButton>
{/snippet}

<Panel title="Daftar Integrasi" subtitle="Filter berdasarkan nama/kode, status, atau jenis adapter.">
  <div class="bk-hub-filter-bar">
    <div class="bk-hub-filter-item">
      <BkSearchbar
        bind:value={searchQuery}
        placeholder="Cari kode atau nama integrasi…"
        onsubmit={() => applyFilters()}
      />
    </div>
    <div class="bk-hub-filter-item">
      <BkSelect
        bind:value={statusFilter}
        options={[{ value: '', label: 'Semua Status' }, ...INTEGRATION_STATUS_OPTIONS]}
        onchange={applyFilters}
      />
    </div>
    <div class="bk-hub-filter-item">
      <BkSelect
        bind:value={adapterFilter}
        options={[
          { value: '', label: 'Semua Adapter' },
          ...adapters.map((a) => ({ value: a.key, label: `${a.name} (${a.key})` })),
        ]}
        onchange={applyFilters}
      />
    </div>
  </div>

  <BkDataTable
    columns={[
      { ...columns[0], cell: codeCell },
      columns[1],
      { ...columns[2], cell: ownerCell },
      { ...columns[3], cell: authCell },
      { ...columns[4], cell: countCell },
      { ...columns[5], cell: statusCell },
      { ...columns[6], cell: updatedCell },
      { ...columns[7], cell: actionCell },
    ]}
    rows={integrations}
    emptyTitle="Belum ada integrasi"
    emptyText="Gunakan tombol Tambah Integrasi untuk membuat konektor baru berbasis JSON Schema."
  />
</Panel>

<BkModal bind:open={wizardOpen} title="Wizard Integrasi Baru (JSON Schema)" size="lg">
  {#if Object.keys(errors).length > 0}
    <BkAlert type="danger" title="Validasi gagal">
      {Object.values(errors)[0]}
    </BkAlert>
  {/if}

  <BkStepper
    steps={wizardSteps}
    bind:activeStep
    submitting={submitting}
    submitLabel="Simpan sebagai Draf"
    canProceed={activeStep === 0 ? Boolean(code.trim() && name.trim() && selectedAdapterKey) : true}
    onSubmit={submitWizard}
  >
    {#snippet children(stepIdx: number)}
      {#if stepIdx === 0}
        <div class="bk-hub-form-grid">
          <BkField label="Adapter" required>
            <BkSelect
              bind:value={selectedAdapterKey}
              options={adapters.map((a) => ({ value: a.key, label: `${a.name} (${a.key})` }))}
              onchange={() => {
                configValues = {};
              }}
            />
          </BkField>
          <BkField label="Kepemilikan">
            <BkSelect
              bind:value={applicationId}
              options={[
                { value: '', label: 'Platform (Dipakai Lintas Aplikasi)' },
                ...applications.map((app) => ({
                  value: app.id,
                  label: `${app.name} (${app.code})`,
                })),
              ]}
            />
          </BkField>
          <BkField label="Kode Integrasi" hint="Contoh: sim-asn, e-office" error={errors['code'] ?? null} required>
            <BkInput bind:value={code} placeholder="sim-asn" class="bk-mono" />
          </BkField>
          <BkField label="Nama Integrasi" error={errors['name'] ?? null} required>
            <BkInput bind:value={name} placeholder="SIM-ASN BKPSDM Karawang" />
          </BkField>
          <BkField label="Kategori">
            <BkSelect
              bind:value={category}
              options={[
                { value: 'directory', label: 'Direktori Pegawai' },
                { value: 'identity', label: 'Identitas / SSO' },
                { value: 'signature', label: 'Tanda Tangan Elektronik' },
                { value: 'custom', label: 'Layanan Mitra Lainnya' },
              ]}
            />
          </BkField>
          <BkField label="Tipe Autentikasi">
            <BkSelect
              bind:value={authType}
              options={[
                { value: 'siasn_oauth2', label: 'SI-ASN BKN (Basic + OAuth2 + Static Token)' },
                { value: 'oauth2_cc', label: 'OAuth2 Client Credentials' },
                { value: 'bearer', label: 'Bearer Token' },
                { value: 'api_key', label: 'API Key' },
                { value: 'basic', label: 'Basic Auth' },
                { value: 'none', label: 'Tanpa Autentikasi' },
              ]}
            />
          </BkField>
          <BkField label="Timeout (ms)">
            <BkInput type="number" bind:value={timeoutMs} class="bk-mono" />
          </BkField>
        </div>
      {:else if stepIdx === 1}
        {#if selectedAdapter}
          <div class="bk-hub-stack">
            <BkAlert type="info" title={`Skema adapter ${selectedAdapter.name}`}>
              Nilai rahasia (seperti <span class="bk-mono">client_secret</span> atau
              <span class="bk-mono">api_key</span>) diisi secara write-only pada halaman detail setelah integrasi dibuat.
            </BkAlert>
            <JsonSchemaForm
              schema={selectedAdapter.config_schema}
              bind:values={configValues}
              {errors}
              idPrefix={`wizard-${selectedAdapter.key}`}
            />
          </div>
        {/if}
      {:else}
        <div class="bk-hub-stack">
          <div class="bk-fs-sm">
            Integrasi <strong class="bk-mono">{code}</strong> ({name}) menggunakan adapter
            <span class="bk-mono">{selectedAdapterKey}</span> dan autentikasi
            <span class="bk-mono">{authType}</span>.
          </div>
          <pre class="bk-hub-code-block">{JSON.stringify(configValues, null, 2)}</pre>
        </div>
      {/if}
    {/snippet}
  </BkStepper>
</BkModal>
