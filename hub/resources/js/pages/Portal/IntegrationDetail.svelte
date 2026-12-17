<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { page, router, useForm } from '@inertiajs/svelte';
  import {
    BkAlert,
    BkBadge,
    BkButton,
    BkCheckbox,
    BkEmpty,
    BkField,
    BkIcon,
    BkInput,
    BkSelect,
    BkSpinner,
    BkSteps,
    BkTabs,
    BkTextarea,
  } from '@bkpsdm/ui-kit-svelte';
  import {
    BkDataTable,
    BkTree,
    JsonSchemaForm,
    type BkTreeNode,
    type JsonSchemaObject,
  } from '@hub/ui';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import { getAuthTypeLabel, INTEGRATION_STATUS_OPTIONS } from '../../types/hub';
  import {
    canPortalOperate,
    formatDateTimeId,
    isPortalAdmin,
    type PortalAdminUser,
    type PortalConnectionTestResult,
    type PortalCredentialSlot,
    type PortalEndpointRow,
    type PortalFieldMappingRow,
    type PortalIntegrationRow,
    type PortalMappingPreviewRow,
    type PortalRecommendedMapping,
    type PortalValueLookupRow,
  } from '../../types/portal';

  interface Props {
    integration: PortalIntegrationRow;
    adapter: { key: string; name: string; kind: string; version: string; config_schema: JsonSchemaObject };
    credentials: PortalCredentialSlot[];
    endpoints: PortalEndpointRow[];
    mappings: PortalFieldMappingRow[];
    lookups: PortalValueLookupRow[];
    connection_test?: PortalConnectionTestResult | null;
    preview_rows?: PortalMappingPreviewRow[] | null;
    preview_source_samples?: Record<string, unknown>[] | null;
    preview_recommended_mappings?: PortalRecommendedMapping[] | null;
  }

  let {
    integration,
    adapter,
    credentials = [],
    endpoints = [],
    mappings = [],
    lookups = [],
    connection_test = null,
    preview_rows = null,
    preview_source_samples = null,
    preview_recommended_mappings = null,
  }: Props = $props();

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const flashObj = $derived(($page.flash ?? {}) as Record<string, unknown>);
  const admin = $derived((shared['portal_admin'] ?? null) as PortalAdminUser | null);
  const errors = $derived((shared['errors'] ?? {}) as Record<string, string>);
  const canOperate = $derived(canPortalOperate(admin?.role));
  const canAdmin = $derived(isPortalAdmin(admin?.role));
  const activeConnTest = $derived(
    connection_test ?? (flashObj['connection_test'] as PortalConnectionTestResult | null | undefined) ?? null,
  );
  const activePreviewRows = $derived(
    preview_rows ?? (flashObj['preview_rows'] as PortalMappingPreviewRow[] | null | undefined) ?? null,
  );
  const activeSourceSamples = $derived(
    preview_source_samples
      ?? (flashObj['preview_source_samples'] as Record<string, unknown>[] | null | undefined)
      ?? null,
  );
  const activeRecommendedMappings = $derived(
    preview_recommended_mappings
      ?? (flashObj['preview_recommended_mappings'] as PortalRecommendedMapping[] | null | undefined)
      ?? null,
  );

  let activeTab = $state<string | number>('config');
  let testingConn = $state(false);
  let previewing = $state(false);

  // Form konfigurasi utama + If-Match optimistic concurrency
  let editName = $state('');
  let editStatus = $state('');
  let editAuthType = $state('');
  let editTimeoutMs = $state('15000');
  let editConfig = $state<Record<string, unknown>>({});
  let scheduleEnabled = $state(false);
  let scheduleIntervalMinutes = $state('60');
  let scheduleEndpoint = $state('');
  let scheduleParamsJson = $state('{}');

  $effect(() => {
    editName = integration.name;
    editStatus = integration.status;
    editAuthType = integration.auth_type;
    editTimeoutMs = String(integration.timeout_ms);
    editConfig = { ...(integration.config ?? {}) };
    scheduleEnabled = Boolean(integration.config?.['schedule_enabled']);
    const intervalRaw = integration.config?.['schedule_interval_minutes'];
    scheduleIntervalMinutes =
      typeof intervalRaw === 'number' && intervalRaw > 0 ? String(intervalRaw) : '60';
    const epRaw = integration.config?.['schedule_endpoint'];
    scheduleEndpoint = typeof epRaw === 'string' ? epRaw : '';
    const spRaw = integration.config?.['schedule_params'];
    scheduleParamsJson =
      spRaw && typeof spRaw === 'object' ? JSON.stringify(spRaw, null, 2) : '{}';
  });

  function saveConfig(e: SubmitEvent) {
    e.preventDefault();
    const baseUrl = typeof editConfig['base_url'] === 'string' ? editConfig['base_url'] : integration.base_url;
    const nextConfig: Record<string, unknown> = {
      ...editConfig,
      schedule_enabled: scheduleEnabled,
      schedule_interval_minutes: Math.max(1, Math.min(10080, Number(scheduleIntervalMinutes) || 60)),
    };
    const trimmedSchedEp = scheduleEndpoint.trim();
    if (trimmedSchedEp) {
      nextConfig['schedule_endpoint'] = trimmedSchedEp;
    } else {
      delete nextConfig['schedule_endpoint'];
    }
    try {
      const parsed = scheduleParamsJson.trim() ? JSON.parse(scheduleParamsJson) : {};
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed) && Object.keys(parsed).length > 0) {
        nextConfig['schedule_params'] = parsed;
      } else {
        delete nextConfig['schedule_params'];
      }
    } catch {
      window.alert('JSON parameter jadwal tidak valid.');
      return;
    }
    router.put(
      `/portal/integrasi/${integration.code}`,
      {
        if_match: integration.updated_at,
        name: editName,
        status: editStatus,
        auth_type: editAuthType,
        base_url: baseUrl ?? null,
        timeout_ms: Number(editTimeoutMs) || 15000,
        config: nextConfig as Record<string, never>,
      },
      { preserveScroll: true },
    );
  }

  function deleteIntegrationRecord() {
    router.delete(`/portal/integrasi/${integration.code}`);
  }

  function deleteEndpointRecord(endpointCode: string) {
    router.delete(`/portal/integrasi/${integration.code}/endpoint/${encodeURIComponent(endpointCode)}`, {
      preserveScroll: true,
    });
  }

  function deleteMappingRecord(endpointCode: string, mappingId: string) {
    router.delete(
      `/portal/integrasi/${integration.code}/endpoint/${encodeURIComponent(endpointCode)}/mapping/${mappingId}`,
      { preserveScroll: true },
    );
  }

  function deleteLookupRecord(name: string) {
    router.delete(`/portal/integrasi/${integration.code}/lookup/${encodeURIComponent(name)}`, {
      preserveScroll: true,
    });
  }

  // Form kredensial write-only
  const credForm = useForm({
    slot: 'client_secret',
    value: '',
    rotate: true,
    expires_days: '',
  });

  function saveCredential(e: SubmitEvent) {
    e.preventDefault();
    $credForm.post(`/portal/integrasi/${integration.code}/kredensial`, {
      preserveScroll: true,
      onSuccess: () => {
        $credForm.value = '';
      },
    });
  }

  // Uji koneksi 4 tahap
  const STAGE_LABELS: Record<string, string> = {
    dns: '1. DNS (SSRF Guard)',
    tls: '2. TLS & Sertifikat',
    auth: '3. Autentikasi',
    sample: '4. Sampel Respons',
  };
  const testStages = $derived(activeConnTest?.stages ?? []);
  const activeTestStep = $derived.by(() => {
    if (!activeConnTest) return 0;
    const failedIdx = testStages.findIndex((s) => !s.ok);
    return failedIdx === -1 ? testStages.length : failedIdx;
  });

  function runConnectionTest() {
    testingConn = true;
    router.post(
      `/portal/integrasi/${integration.code}/uji-koneksi`,
      {},
      {
        preserveScroll: true,
        onFinish: () => (testingConn = false),
      },
    );
  }

  // Endpoint & Mapping
  let selectedEndpointId = $state('');
  $effect(() => {
    if (!selectedEndpointId && endpoints.length > 0) {
      selectedEndpointId = endpoints[0].id;
    }
  });

  const selectedEndpoint = $derived(
    endpoints.find((ep) => ep.id === selectedEndpointId) ?? endpoints[0] ?? null,
  );
  const endpointMappings = $derived(
    mappings.filter((m) => (selectedEndpoint ? m.endpoint_id === selectedEndpoint.id : false)),
  );

  // Bangun pohon bersarang BkTree dari field_mappings (dipisah per segmen titik pada target_path / source_path).
  const mappingTreeNodes = $derived.by((): BkTreeNode[] => {
    const roots: BkTreeNode[] = [];
    const nodeMap = new Map<string, BkTreeNode>();

    for (const m of endpointMappings) {
      const segments = m.source_path.split('.').filter(Boolean);
      let prefix = '';
      let parentList = roots;

      segments.forEach((seg, idx) => {
        prefix = prefix ? `${prefix}.${seg}` : seg;
        const isLeaf = idx === segments.length - 1;
        let existing = nodeMap.get(prefix);
        if (!existing) {
          existing = {
            id: prefix,
            label: isLeaf ? `${seg} -> ${m.target_path}` : seg,
            icon: isLeaf ? 'arrow-right' : 'folder',
            mono: true,
            badge: isLeaf ? (m.is_required ? 'wajib' : m.transform ?? 'langsung') : undefined,
            children: isLeaf ? undefined : [],
            data: isLeaf ? m : undefined,
          };
          nodeMap.set(prefix, existing);
          parentList.push(existing);
        }
        if (existing.children) {
          parentList = existing.children;
        }
      });
    }
    return roots;
  });

  const endpointForm = useForm({
    code: 'employees.list',
    method: 'GET',
    path: '/api/pegawai',
    direction: 'inbound',
    resource: 'employees',
    pagination_json: '{"style":"page","page_param":"page","per_page_param":"per_page","size":100,"last_page_path":"last_page","total_path":"total","data_path":"data"}',
  });

  function saveEndpoint(e: SubmitEvent) {
    e.preventDefault();
    $endpointForm.post(`/portal/integrasi/${integration.code}/endpoint`, {
      preserveScroll: true,
    });
  }

  let mappingSourcePath = $state('');
  let mappingTargetPath = $state('');
  let mappingTransform = $state('');
  let mappingIsRequired = $state(false);
  let mappingDefaultValue = $state('');
  let mappingSubmitting = $state(false);

  function addMapping(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedEndpoint) return;
    mappingSubmitting = true;
    router.post(
      `/portal/integrasi/${integration.code}/mapping`,
      {
        endpoint_id: selectedEndpoint.id,
        source_path: mappingSourcePath,
        target_path: mappingTargetPath,
        transform: mappingTransform,
        is_required: mappingIsRequired,
        default_value: mappingDefaultValue,
      },
      {
        preserveScroll: true,
        onSuccess: () => {
          mappingSourcePath = '';
          mappingTargetPath = '';
          mappingTransform = '';
          mappingIsRequired = false;
          mappingDefaultValue = '';
        },
        onFinish: () => {
          mappingSubmitting = false;
        },
      },
    );
  }

  const lookupForm = useForm({
    name: 'status_pegawai',
    mapping_json: '{"PNS":"pns","PPPK":"pppk","PPPK PW":"pppk_pw"}',
  });

  function saveLookup(e: SubmitEvent) {
    e.preventDefault();
    $lookupForm.post(`/portal/integrasi/${integration.code}/lookup`, {
      preserveScroll: true,
    });
  }

  let sampleJson = $state(
    '[\n  {\n    "id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13",\n    "jenis": "pns",\n    "nip": "197805211997111001",\n    "nama": "Budi Santoso",\n    "skpd": { "id": 1, "nama": "Sekretariat Daerah" }\n  }\n]',
  );
  let previewParamsJson = $state('{}');

  function runPreview(useSampleInput = true, endpointCode?: string) {
    const code = endpointCode ?? selectedEndpoint?.code;
    if (!code) return;
    previewing = true;
    const payload: Record<string, string> = {
      endpoint_code: code,
    };
    if (useSampleInput && sampleJson.trim()) {
      payload.samples_json = sampleJson;
    }
    if (previewParamsJson.trim()) {
      payload.params_json = previewParamsJson;
    }
    router.post(
      `/portal/integrasi/${integration.code}/pratinjau`,
      payload,
      {
        preserveScroll: true,
        onFinish: () => (previewing = false),
      },
    );
  }

  function fetchSourceForEndpoint(ep: PortalEndpointRow) {
    selectedEndpointId = ep.id;
    runPreview(false, ep.code);
  }

  function applyRecommendedMapping(rec: PortalRecommendedMapping) {
    mappingSourcePath = rec.source_path;
    mappingTargetPath = rec.target_path;
    mappingTransform = rec.transform ?? '';
    mappingIsRequired = rec.is_required;
    mappingDefaultValue = rec.default_value ?? '';
  }

  function saveRecommendedMapping(rec: PortalRecommendedMapping) {
    if (!selectedEndpoint) return;
    router.post(
      `/portal/integrasi/${integration.code}/mapping`,
      {
        endpoint_id: selectedEndpoint.id,
        source_path: rec.source_path,
        target_path: rec.target_path,
        transform: rec.transform ?? '',
        is_required: rec.is_required,
        default_value: rec.default_value ?? '',
      },
      { preserveScroll: true },
    );
  }
</script>

<svelte:head>
  <title>Detail Integrasi {integration.code}</title>
</svelte:head>

<PageHeader
  eyebrow={`Adapter: ${adapter.name} (${adapter.key})`}
  eyebrowIcon="settings"
  title={integration.name}
>
  {#snippet lead()}
    Kode: <span class="bk-hub-code-chip bk-mono">{integration.code}</span> · Autentikasi:
    <span class="bk-mono">{getAuthTypeLabel(integration.auth_type)}</span> · Versi konkurensi
    (<span class="bk-mono">If-Match</span>):
    <span class="bk-mono">{integration.updated_at}</span>
  {/snippet}
  {#snippet actions()}
    <StatusBadge status={integration.status} />
    {#if canAdmin}
      <BkButton type="danger" size="sm" icon="trash" onclick={deleteIntegrationRecord}>
        Hapus Integrasi
      </BkButton>
    {/if}
    <LinkButton href="/portal/integrasi" variant="outline" size="sm" icon="chevron-left">
      Kembali
    </LinkButton>
  {/snippet}
</PageHeader>

<BkTabs
  bind:value={activeTab}
  tabs={[
    { key: 'config', label: 'Konfigurasi & Skema', icon: 'settings' },
    { key: 'credentials', label: 'Kredensial (Write-Only)', icon: 'lock' },
    { key: 'test', label: 'Uji Koneksi 4 Tahap', icon: 'activity' },
    { key: 'mappings', label: 'Endpoint, Mapping & Pratinjau', icon: 'layers' },
  ]}
/>

{#if activeTab === 'config'}
  <Panel
    title="Konfigurasi Dinamis dari Schema"
    subtitle="Perubahan menggunakan optimistic concurrency (If-Match) untuk mencegah timpa diam-diam."
  >
    <form class="bk-hub-stack" onsubmit={saveConfig}>
      <div class="bk-hub-form-grid">
        <BkField label="Nama Integrasi" required error={errors['name'] ?? null}>
          <BkInput bind:value={editName} disabled={!canOperate} />
        </BkField>
        <BkField label="Status Integrasi" error={errors['status'] ?? null}>
          <BkSelect bind:value={editStatus} options={INTEGRATION_STATUS_OPTIONS} disabled={!canAdmin} />
        </BkField>
        <BkField label="Tipe Autentikasi">
          <BkSelect
            bind:value={editAuthType}
            options={[
              { value: 'siasn_oauth2', label: 'SI-ASN BKN (Basic + OAuth2 + Static Token)' },
              { value: 'oauth2_cc', label: 'OAuth2 Client Credentials' },
              { value: 'bearer', label: 'Bearer Token' },
              { value: 'api_key', label: 'API Key' },
              { value: 'basic', label: 'Basic Auth' },
              { value: 'none', label: 'Tanpa Autentikasi' },
            ]}
            disabled={!canOperate}
          />
        </BkField>
        <BkField label="Timeout (ms)">
          <BkInput type="number" bind:value={editTimeoutMs} class="bk-mono" disabled={!canOperate} />
        </BkField>
      </div>

      <JsonSchemaForm
        schema={adapter.config_schema}
        bind:values={editConfig}
        {errors}
        disabled={!canOperate}
        idPrefix={`edit-${integration.code}`}
      />

      <div class="bk-hub-form-grid">
        <BkField label="Jadwal Sinkronisasi Otomatis">
          <BkCheckbox
            bind:checked={scheduleEnabled}
            label="Aktifkan penjadwalan sinkronisasi berkala"
            disabled={!canOperate}
          />
        </BkField>
        <BkField label="Interval Sinkronisasi (menit, 1–10080)">
          <BkInput
            type="number"
            bind:value={scheduleIntervalMinutes}
            class="bk-mono"
            disabled={!canOperate}
          />
        </BkField>
        <BkField label="Endpoint Terjadwal (opsional)" hint="Kosongkan untuk menjalankan semua endpoint inbound aktif.">
          <BkInput
            bind:value={scheduleEndpoint}
            placeholder="employees.list"
            class="bk-mono"
            disabled={!canOperate}
          />
        </BkField>
        <BkField
          label="Parameter Jadwal (JSON, opsional)"
          hint="Untuk endpoint berparameter, mis. &#123;&quot;id&quot;: 123&#125; bila path /api/pegawai/&#123;id&#125;."
        >
          <BkTextarea bind:value={scheduleParamsJson} rows={3} class="bk-mono" disabled={!canOperate} />
        </BkField>
      </div>

      {#if canOperate}
        <div class="bk-hub-actions">
          <BkButton nativeType="submit" icon="save">Simpan Konfigurasi (If-Match)</BkButton>
        </div>
      {/if}
    </form>
  </Panel>
{:else if activeTab === 'credentials'}
  <div class="bk-hub-two-col">
    <Panel
      title="Slot Kredensial Tersimpan (Write-Only)"
      subtitle="Nilai rahasia terenkripsi AES-256-GCM dan tidak pernah ditampilkan kembali."
    >
      <BkDataTable
        columns={[
          { key: 'slot', label: 'Slot', mono: true },
          { key: 'status', label: 'Status' },
          { key: 'key_version', label: 'Key Version', mono: true },
          {
            key: 'rotated_at',
            label: 'Dirotasi',
            mono: true,
            render: (r: PortalCredentialSlot) => formatDateTimeId(r.rotated_at),
          },
          {
            key: 'last_used_at',
            label: 'Dipakai',
            mono: true,
            render: (r: PortalCredentialSlot) => formatDateTimeId(r.last_used_at),
          },
        ]}
        rows={credentials}
        emptyTitle="Belum ada kredensial"
        emptyText="Isi form di samping untuk menyimpan rahasia integrasi."
      />
    </Panel>

    <Panel
      title="Simpan / Rotasi Kredensial"
      subtitle="Rahasia langsung dienkripsi sebelum masuk database (ADR-010)."
    >
      {#if !canAdmin}
        <BkAlert type="info" title="Khusus HUB Admin">
          Hanya peran <span class="bk-mono">hub_admin</span> yang berwenang menyimpan atau merotasi kredensial rahasia integrasi.
        </BkAlert>
      {:else}
        <form class="bk-hub-stack" onsubmit={saveCredential}>
          <BkField label="Nama Slot" hint="Contoh: client_secret, api_key, password, aes_key, static_token" required>
            <BkSelect
              bind:value={$credForm.slot}
              options={[
                { value: 'client_secret', label: 'client_secret' },
                { value: 'client_id', label: 'client_id' },
                { value: 'api_key', label: 'api_key' },
                { value: 'password', label: 'password' },
                { value: 'username', label: 'username' },
                { value: 'static_token', label: 'static_token (SI-ASN BKN)' },
                { value: 'token', label: 'token' },
                { value: 'aes_key', label: 'aes_key' },
              ]}
              placeholder="Pilih slot kredensial…"
              disabled={!canAdmin}
            />
          </BkField>
          <BkField label="Nilai Rahasia Baru (Write-Only)" required error={errors['value'] ?? null}>
            <BkInput
              type="password"
              password={true}
              bind:value={$credForm.value}
              placeholder="Masukkan rahasia baru…"
            />
          </BkField>
          <BkCheckbox bind:checked={$credForm.rotate} label="Rotasi slot aktif (transisi aman)" />
          <BkField label="Masa Berlaku (hari, opsional)">
            <BkInput type="number" bind:value={$credForm.expires_days} class="bk-mono" placeholder="365" />
          </BkField>
          <div class="bk-hub-actions">
            <BkButton nativeType="submit" icon="lock" loading={$credForm.processing}>
              Simpan Terenkripsi
            </BkButton>
          </div>
        </form>
      {/if}
    </Panel>
  </div>
{:else if activeTab === 'test'}
  <Panel
    title="Uji Koneksi 4 Tahap"
    subtitle="Urutan: 1. DNS (SSRF Guard) -> 2. TLS -> 3. Auth -> 4. Sample. Status menjadi active hanya bila ke-4 tahap lulus."
  >
    {#snippet actions()}
      {#if canOperate}
        <BkButton icon="activity" loading={testingConn} onclick={runConnectionTest}>
          Jalankan Uji Koneksi
        </BkButton>
      {/if}
    {/snippet}

    <BkSteps items={['DNS', 'TLS', 'Auth', 'Sample']} active={activeTestStep} />

    {#if testingConn}
      <div class="bk-hub-actions bk-mt-2">
        <BkSpinner primary />
        <span class="bk-fs-sm">Sedang menguji koneksi 4 tahap ke upstream…</span>
      </div>
    {/if}

    {#if activeConnTest}
      <div class="bk-hub-stage-list">
        {#each testStages as st (st.stage)}
          <div class={['bk-hub-stage-item', st.ok ? 'is-ok' : 'is-fail'].join(' ')}>
            <div class="bk-hub-actions">
              <BkIcon name={st.ok ? 'check-circle' : 'x-circle'} />
              <div>
                <div class="bk-fw-700">{st.label || STAGE_LABELS[st.stage] || st.stage}</div>
                <div class="bk-fs-xs">{st.detail}</div>
              </div>
            </div>
            <BkBadge type={st.ok ? 'success' : 'danger'} soft>
              <span class="bk-mono">{st.duration_ms} ms</span>
            </BkBadge>
          </div>
        {/each}
      </div>
    {:else}
      <BkEmpty
        icon="activity"
        title="Belum dijalankan"
        text="Klik Jalankan Uji Koneksi untuk memverifikasi DNS, TLS, autentikasi, dan sampel respons."
      />
    {/if}
  </Panel>
{:else}
  <div class="bk-hub-two-col">
    <Panel title="Endpoint Integrasi" subtitle="Daftar endpoint sumber/tujuan untuk sinkronisasi.">
      {#if endpoints.length === 0}
        <BkEmpty icon="arrow-swap" title="Belum ada endpoint" text="Tambahkan endpoint di bawah." />
      {:else}
        <div class="bk-hub-stack">
          {#each endpoints as ep (ep.id)}
            <div class={['bk-hub-stage-item', selectedEndpoint?.id === ep.id ? 'is-ok' : ''].join(' ')}>
              <button
                type="button"
                class="bk-btn bk-btn-ghost bk-btn-xs"
                onclick={() => (selectedEndpointId = ep.id)}
              >
                <div class="bk-fw-700 bk-mono">{ep.method} {ep.path}</div>
                <div class="bk-fs-xs bk-muted bk-mono">
                  {ep.code} · {ep.direction} · resource: {ep.resource ?? '-'}
                </div>
              </button>
              <div class="bk-hub-actions">
                <BkBadge type="primary" soft>{ep.direction}</BkBadge>
                <BkButton
                  size="xs"
                  variant="outline"
                  icon="download"
                  loading={previewing && selectedEndpoint?.id === ep.id}
                  onclick={() => fetchSourceForEndpoint(ep)}
                >
                  Fetch Sumber
                </BkButton>
                {#if canOperate}
                  <BkButton
                    type="danger"
                    size="xs"
                    onclick={() => deleteEndpointRecord(ep.code)}
                  >
                    Hapus
                  </BkButton>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {/if}

      {#if canOperate}
        <form class="bk-hub-stack bk-mt-2" onsubmit={saveEndpoint}>
          <div class="bk-hub-form-grid">
            <BkField label="Kode Endpoint" required>
              <BkInput bind:value={$endpointForm.code} class="bk-mono" />
            </BkField>
            <BkField label="Resource Kanonis">
              <BkInput bind:value={$endpointForm.resource} class="bk-mono" />
            </BkField>
            <BkField label="Metode">
              <BkSelect bind:value={$endpointForm.method} options={['GET', 'POST', 'PUT']} />
            </BkField>
            <BkField label="Arah">
              <BkSelect bind:value={$endpointForm.direction} options={['inbound', 'outbound']} />
            </BkField>
          </div>
          <BkField
            label="Path"
            required
            hint="Boleh berisi placeholder, mis. /api/pegawai/&#123;id&#125;. Isi nilai parameter saat Fetch/Pratinjau atau di Parameter Jadwal."
          >
            <BkInput bind:value={$endpointForm.path} placeholder="/api/pegawai/&#123;id&#125;" class="bk-mono" />
          </BkField>
          <BkField label="Konfigurasi Paginasi (JSON)">
            <BkTextarea bind:value={$endpointForm.pagination_json} rows={3} class="bk-mono" />
          </BkField>
          <BkButton nativeType="submit" size="sm" icon="plus" loading={$endpointForm.processing}>
            Simpan Endpoint
          </BkButton>
        </form>
      {/if}
    </Panel>

    <Panel
      title="Pohon Field Mapping & Value Lookup"
      subtitle="Mapping wajib seperti external_id dan full_name harus lengkap sebelum integrasi aktif."
    >
      <BkTree
        nodes={mappingTreeNodes}
        emptyText="Belum ada field mapping pada endpoint terpilih."
      />

      {#if endpointMappings.length > 0 && selectedEndpoint}
        <div class="bk-hub-stack bk-mt-2">
          {#each endpointMappings as m (m.id)}
            <div class="bk-hub-stage-item">
              <div class="bk-fs-xs bk-mono">
                {m.source_path} -> {m.target_path}
                {#if m.is_required}
                  <BkBadge type="warning" soft>wajib</BkBadge>
                {/if}
              </div>
              {#if canOperate}
                <BkButton
                  type="danger"
                  size="xs"
                  onclick={() => selectedEndpoint && deleteMappingRecord(selectedEndpoint.code, m.id)}
                >
                  Hapus
                </BkButton>
              {/if}
            </div>
          {/each}
        </div>
      {/if}

      {#if canOperate && selectedEndpoint}
        <form class="bk-hub-stack bk-mt-2" onsubmit={addMapping}>
          <div class="bk-hub-form-grid">
            <BkField label="Source Path (dot notation)" required>
              <BkInput bind:value={mappingSourcePath} placeholder="id / skpd.nama" class="bk-mono" />
            </BkField>
            <BkField label="Target Path Kanonis" required>
              <BkInput bind:value={mappingTargetPath} placeholder="external_id / full_name" class="bk-mono" />
            </BkField>
            <BkField label="Transformasi">
              <BkInput bind:value={mappingTransform} placeholder="trim|lookup:status_pegawai" class="bk-mono" />
            </BkField>
            <BkField label="Nilai Default">
              <BkInput bind:value={mappingDefaultValue} class="bk-mono" />
            </BkField>
          </div>
          <BkCheckbox bind:checked={mappingIsRequired} label="Field wajib kanonis (is_required)" />
          <div class="bk-hub-actions">
            <BkButton nativeType="submit" size="sm" icon="plus" loading={mappingSubmitting}>
              Tambah Mapping
            </BkButton>
            <span class="bk-fs-xs bk-muted">Wajib minimal: <span class="bk-mono">id -> external_id (trim, required)</span></span>
          </div>
        </form>
      {/if}

      <div class="bk-mt-2">
        <h3 class="bk-hub-section-title">Tabel Value Lookup ({lookups.length})</h3>
        {#each lookups as lk (lk.id)}
          <div class="bk-hub-stage-item bk-mt-2">
            <pre class="bk-hub-code-block">{lk.name}: {JSON.stringify(lk.mapping)}</pre>
            {#if canOperate}
              <BkButton type="danger" size="xs" onclick={() => deleteLookupRecord(lk.name)}>
                Hapus
              </BkButton>
            {/if}
          </div>
        {/each}

        {#if canOperate}
          <form class="bk-hub-stack bk-mt-2" onsubmit={saveLookup}>
            <BkField label="Nama Lookup" required>
              <BkInput bind:value={$lookupForm.name} class="bk-mono" />
            </BkField>
            <BkField label="Mapping JSON" required>
              <BkTextarea bind:value={$lookupForm.mapping_json} rows={2} class="bk-mono" />
            </BkField>
            <BkButton nativeType="submit" size="sm" variant="outline" icon="save" loading={$lookupForm.processing}>
              Simpan Value Lookup
            </BkButton>
          </form>
        {/if}
      </div>
    </Panel>
  </div>

  <Panel
    title="Pratinjau Sumber Data & Mapping (Maks 5 Baris)"
    subtitle="Fetch sumber data dulu, lihat struktur JSON-nya, lalu pakai rekomendasi mapping atau sesuaikan manual sebelum sinkronisasi."
  >
    {#snippet actions()}
      {#if selectedEndpoint}
        <div class="bk-hub-actions">
          <BkButton size="sm" variant="outline" icon="download" loading={previewing} onclick={() => runPreview(false)}>
            Fetch Sumber Data
          </BkButton>
          <BkButton size="sm" icon="eye" loading={previewing} onclick={() => runPreview(true)}>
            Pratinjau Mapping (Pakai Sampel)
          </BkButton>
        </div>
      {/if}
    {/snippet}

    <BkField
      label="Parameter Path/Query (JSON, opsional)"
      hint="Isi untuk endpoint berparameter, mis. &#123;&quot;id&quot;: 123&#125; untuk /api/pegawai/&#123;id&#125;. Parameter non-path dikirim sebagai query string."
    >
      <BkTextarea bind:value={previewParamsJson} rows={3} class="bk-mono" />
    </BkField>

    <BkField label="Sampel JSON Sumber (opsional, Array maks 5 baris). Kosongkan lalu klik Fetch untuk ambil dari endpoint sumber.">
      <BkTextarea bind:value={sampleJson} rows={6} class="bk-mono" />
    </BkField>

    {#if activeSourceSamples && activeSourceSamples.length > 0}
      <div class="bk-hub-stack bk-mt-2">
        <h3 class="bk-hub-section-title">Sumber Data (preview teredaksi)</h3>
        {#each activeSourceSamples as sample, i (i)}
          <div class="bk-hub-stage-item">
            <div class="bk-hub-stack" style="width:100%">
              <div class="bk-fw-700 bk-mono">Sumber Baris #{i + 1}</div>
              <pre class="bk-hub-code-block">{JSON.stringify(sample, null, 2)}</pre>
            </div>
          </div>
        {/each}
      </div>
    {/if}

    {#if activeRecommendedMappings && activeRecommendedMappings.length > 0}
      <div class="bk-hub-stack bk-mt-2">
        <h3 class="bk-hub-section-title">Rekomendasi Mapping</h3>
        <div class="bk-fs-xs bk-muted">Sistem menyarankan mapping default dari adapter/sampel. Anda bisa pakai langsung atau isi form untuk kustomisasi.</div>
        {#each activeRecommendedMappings as rec (rec.source_path + '->' + rec.target_path)}
          <div class="bk-hub-stage-item">
            <div class="bk-fs-xs bk-mono">
              {rec.source_path} -> {rec.target_path}
              {#if rec.transform} <span class="bk-muted">({rec.transform})</span>{/if}
              {#if rec.is_required} <BkBadge type="warning" soft>wajib</BkBadge>{/if}
            </div>
            {#if canOperate && selectedEndpoint}
              <div class="bk-hub-actions">
                <BkButton size="xs" variant="outline" onclick={() => applyRecommendedMapping(rec)}>Pakai di Form</BkButton>
                <BkButton size="xs" icon="plus" onclick={() => saveRecommendedMapping(rec)}>Simpan Mapping</BkButton>
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    {#if activePreviewRows && activePreviewRows.length > 0}
      <div class="bk-hub-stack bk-mt-2">
        <h3 class="bk-hub-section-title">Hasil Mapping</h3>
        {#each activePreviewRows as row (row.index)}
          <div class={['bk-hub-stage-item', row.ok ? 'is-ok' : 'is-fail'].join(' ')}>
            <div class="bk-hub-stack">
              <div class="bk-fw-700 bk-mono">
                Baris #{row.index + 1} · external_id: {row.external_id ?? '—'} · {row.checksum ?? 'tanpa checksum'}
              </div>
              {#if row.error}
                <div class="bk-fs-xs">{row.error}</div>
              {:else if row.mapped}
                <pre class="bk-hub-code-block">{JSON.stringify(row.mapped, null, 2)}</pre>
              {/if}
            </div>
            <BkBadge type={row.ok ? 'success' : 'danger'} soft>
              {row.ok ? 'Valid' : 'Gagal'}
            </BkBadge>
          </div>
        {/each}
      </div>
    {/if}
  </Panel>
{/if}
