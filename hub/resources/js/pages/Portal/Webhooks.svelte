<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { page, router, useForm } from '@inertiajs/svelte';
  import {
    BkBadge,
    BkButton,
    BkField,
    BkInput,
    BkModal,
    BkSelect,
  } from '@bkpsdm/ui-kit-svelte';
  import { BkDataTable, type BkDataTableColumn } from '@hub/ui';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import {
    canPortalOperate,
    formatDateTimeId,
    isPortalAdmin,
    type PortalAdminUser,
    type PortalWebhookDeliveryRow,
    type PortalWebhookSubscriptionRow,
  } from '../../types/portal';

  interface Props {
    subscriptions: PortalWebhookSubscriptionRow[];
    deliveries: PortalWebhookDeliveryRow[];
    applications: Array<{ id: string; code: string; name: string }>;
  }

  let { subscriptions = [], deliveries = [], applications = [] }: Props = $props();

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const admin = $derived((shared['portal_admin'] ?? null) as PortalAdminUser | null);
  const errors = $derived((shared['errors'] ?? {}) as Record<string, string>);
  const canOperate = $derived(canPortalOperate(admin?.role));
  const canAdmin = $derived(isPortalAdmin(admin?.role));

  let modalOpen = $state(false);

  const form = useForm({
    application_id: '',
    event: 'sync.completed',
    target_url: '',
    secret: '',
  });

  $effect(() => {
    if (!$form.application_id && applications.length > 0) {
      $form.application_id = applications[0].id;
    }
  });

  function createSubscription(e: SubmitEvent) {
    e.preventDefault();
    $form.post('/portal/webhook', {
      preserveScroll: true,
      onSuccess: () => {
        modalOpen = false;
        $form.target_url = '';
        $form.secret = '';
      },
    });
  }

  function toggleSubscription(sub: PortalWebhookSubscriptionRow) {
    router.post(
      `/portal/webhook/${sub.id}/toggle`,
      { active: !sub.active },
      { preserveScroll: true },
    );
  }

  function deleteSubscription(sub: PortalWebhookSubscriptionRow) {
    router.delete(`/portal/webhook/${sub.id}`, { preserveScroll: true });
  }

  const subColumns: BkDataTableColumn<PortalWebhookSubscriptionRow>[] = [
    { key: 'application_code', label: 'Aplikasi' },
    { key: 'event', label: 'Event', mono: true },
    { key: 'target_url', label: 'Target URL', mono: true },
    { key: 'active', label: 'Status' },
    { key: 'created_at', label: 'Dibuat', mono: true },
    { key: 'actions', label: 'Aksi', align: 'right' },
  ];

  const delColumns: BkDataTableColumn<PortalWebhookDeliveryRow>[] = [
    { key: 'id', label: 'Delivery ID', mono: true },
    { key: 'event', label: 'Event', mono: true },
    { key: 'status', label: 'Status' },
    { key: 'attempts', label: 'Percobaan', align: 'center', mono: true },
    { key: 'response_code', label: 'HTTP Code', align: 'center', mono: true },
    { key: 'created_at', label: 'Waktu', mono: true },
  ];
</script>

<svelte:head>
  <title>Manajemen Webhook</title>
</svelte:head>

<PageHeader eyebrow="Notifikasi event T15" eyebrowIcon="send" title="Langganan & Pengiriman Webhook">
  {#snippet lead()}
    Event dikirim dengan tanda tangan HMAC-SHA256 (<span class="bk-mono">X-Hub-Signature-256</span>).
    Secret disimpan terenkripsi dan tidak pernah ditampilkan kembali.
  {/snippet}
  {#snippet actions()}
    {#if canOperate}
      <BkButton icon="plus" onclick={() => (modalOpen = true)}>Tambah Langganan</BkButton>
    {:else}
      <BkBadge type="info" soft>Mode Baca Saja</BkBadge>
    {/if}
  {/snippet}
</PageHeader>

{#snippet appCell(row: PortalWebhookSubscriptionRow)}
  <div class="bk-fw-700">{row.application_name}</div>
  <div class="bk-mono bk-fs-xs bk-muted">{row.application_code}</div>
{/snippet}
{#snippet statusCell(row: PortalWebhookSubscriptionRow)}
  <StatusBadge status={row.active ? 'active' : 'disabled'} />
{/snippet}
{#snippet createdCell(row: PortalWebhookSubscriptionRow)}
  <span class="bk-mono bk-fs-xs">{formatDateTimeId(row.created_at)}</span>
{/snippet}
{#snippet actionCell(row: PortalWebhookSubscriptionRow)}
  <div class="bk-hub-actions">
    {#if canOperate}
      <BkButton type="outline" size="xs" onclick={() => toggleSubscription(row)}>
        {row.active ? 'Nonaktifkan' : 'Aktifkan'}
      </BkButton>
    {/if}
    {#if canAdmin}
      <BkButton type="danger" size="xs" icon="trash" onclick={() => deleteSubscription(row)}>
        Hapus
      </BkButton>
    {/if}
  </div>
{/snippet}
{#snippet delStatusCell(row: PortalWebhookDeliveryRow)}
  <StatusBadge status={row.status === 'delivered' ? 'active' : row.status === 'failed' ? 'disabled' : 'testing'} />
{/snippet}
{#snippet delTimeCell(row: PortalWebhookDeliveryRow)}
  <span class="bk-mono bk-fs-xs">{formatDateTimeId(row.delivered_at ?? row.created_at)}</span>
{/snippet}

<Panel title="Langganan Webhook Aktif & Terdaftar">
  <BkDataTable
    columns={[
      { ...subColumns[0], cell: appCell },
      subColumns[1],
      subColumns[2],
      { ...subColumns[3], cell: statusCell },
      { ...subColumns[4], cell: createdCell },
      { ...subColumns[5], cell: actionCell },
    ]}
    rows={subscriptions}
    emptyTitle="Belum ada langganan webhook"
    emptyText="Tambahkan endpoint penerima event aplikasi konsumen."
  />
</Panel>

<Panel title="Riwayat Pengiriman Webhook Terbaru" subtitle="50 pengiriman terakhir beserta status retry.">
  <BkDataTable
    columns={[
      delColumns[0],
      delColumns[1],
      { ...delColumns[2], cell: delStatusCell },
      delColumns[3],
      delColumns[4],
      { ...delColumns[5], cell: delTimeCell },
    ]}
    rows={deliveries}
    emptyTitle="Belum ada pengiriman webhook"
    emptyText="Pengiriman akan tercatat otomatis saat event sync atau perubahan integrasi terjadi."
  />
</Panel>

<BkModal bind:open={modalOpen} title="Tambah Langganan Webhook">
  <form id="create-webhook-form" class="bk-hub-stack" onsubmit={createSubscription}>
    <BkField label="Aplikasi Konsumen" required>
      <BkSelect
        bind:value={$form.application_id}
        options={applications.map((a) => ({ value: a.id, label: `${a.name} (${a.code})` }))}
      />
    </BkField>
    <BkField label="Event" required>
      <BkSelect
        bind:value={$form.event}
        options={[
          { value: 'sync.completed', label: 'sync.completed' },
          { value: 'sync.failed', label: 'sync.failed' },
          { value: 'integration.updated', label: 'integration.updated' },
          { value: 'integration.degraded', label: 'integration.degraded' },
          { value: 'credential.expiring', label: 'credential.expiring' },
        ]}
      />
    </BkField>
    <BkField label="Target URL (HTTPS)" error={errors['target_url'] ?? null} required>
      <BkInput
        type="url"
        bind:value={$form.target_url}
        placeholder="https://corpu.karawangkab.go.id/hooks/hub"
        class="bk-mono"
      />
    </BkField>
    <BkField
      label="Secret Penandatangan HMAC (Write-Only)"
      hint="Minimal 16 karakter."
      error={errors['secret'] ?? null}
      required
    >
      <BkInput type="password" password={true} bind:value={$form.secret} />
    </BkField>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (modalOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="create-webhook-form" loading={$form.processing}>
      Simpan Webhook
    </BkButton>
  {/snippet}
</BkModal>
