<script module lang="ts">
  export { default as layout } from '../../layouts/PortalAdminLayout.svelte';
</script>

<script lang="ts">
  import { page, router, useForm } from '@inertiajs/svelte';
  import {
    BkAlert,
    BkBadge,
    BkButton,
    BkEmpty,
    BkField,
    BkInput,
    BkModal,
    BkSelect,
    BkTextarea,
    toast,
  } from '@bkpsdm/ui-kit-svelte';
  import { BkDataTable, type BkDataTableColumn } from '@hub/ui';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import StatusBadge from '../../components/ui/StatusBadge.svelte';
  import {
    formatDateTimeId,
    isPortalAdmin,
    type PortalAdminUser,
    type PortalApplicationRow,
  } from '../../types/portal';

  interface IssuedSecretFlash {
    application_code: string;
    credential_name: string;
    client_id: string;
    client_secret: string;
  }

  interface Props {
    applications: PortalApplicationRow[];
    issued_secret?: IssuedSecretFlash | null;
  }

  let { applications = [], issued_secret = null }: Props = $props();

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const flashObj = $derived(($page.flash ?? {}) as Record<string, unknown>);
  const admin = $derived((shared['portal_admin'] ?? null) as PortalAdminUser | null);
  const errors = $derived((shared['errors'] ?? {}) as Record<string, string>);
  const canAdmin = $derived(isPortalAdmin(admin?.role));
  const activeSecret = $derived(
    issued_secret ?? (flashObj['issued_secret'] as IssuedSecretFlash | null | undefined) ?? null,
  );

  let createModalOpen = $state(false);
  let selectedAppId = $state<string | null>(null);
  const selectedApp = $derived(applications.find((a) => a.id === selectedAppId) ?? null);
  let credModalOpen = $state(false);
  let secretModalOpen = $state(false);
  let editAppModalOpen = $state(false);
  let scopeModalOpen = $state(false);
  let editingCredId = $state<string | null>(null);
  let editingCredClientId = $state('');

  $effect(() => {
    if (activeSecret?.client_secret) {
      secretModalOpen = true;
    }
  });

  const appForm = useForm({
    code: '',
    name: '',
    owner_unit: '',
    description: '',
    redirect_uris_text: '',
  });

  const editAppForm = useForm({
    status: 'active',
    redirect_uris_text: '',
  });

  const credForm = useForm({
    name: '',
    scopes_text: '',
    expires_days: '365',
  });

  const scopeForm = useForm({
    scopes_text: '',
  });

  const columns: BkDataTableColumn<PortalApplicationRow>[] = [
    { key: 'code', label: 'Kode Aplikasi', mono: true },
    { key: 'name', label: 'Nama & Unit Pemilik' },
    { key: 'redirect_uris', label: 'Redirect URIs OAuth' },
    { key: 'credentials', label: 'Kredensial Aktif', align: 'center' },
    { key: 'status', label: 'Status' },
    { key: 'actions', label: 'Aksi', align: 'right' },
  ];

  // Tambahkan cell snippet agar kolom tetap terstruktur di BkDataTable.
  function submitCreateApp(e: SubmitEvent) {
    e.preventDefault();
    $appForm.post('/portal/aplikasi', {
      preserveScroll: true,
      onSuccess: () => {
        createModalOpen = false;
        $appForm.reset();
      },
    });
  }

  function openIssueCred(app: PortalApplicationRow) {
    selectedAppId = app.id;
    $credForm.reset();
    credModalOpen = true;
  }

  function submitIssueCred(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedApp) return;
    $credForm.post(`/portal/aplikasi/${selectedApp.id}/kredensial`, {
      preserveScroll: true,
      onSuccess: () => {
        credModalOpen = false;
      },
    });
  }

  function openEditApp(app: PortalApplicationRow) {
    selectedAppId = app.id;
    $editAppForm.status = app.status;
    $editAppForm.redirect_uris_text = app.redirect_uris.join('\n');
    editAppModalOpen = true;
  }

  function submitEditApp(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedApp) return;
    $editAppForm.post(`/portal/aplikasi/${selectedApp.id}/status`, {
      preserveScroll: true,
      onSuccess: () => {
        editAppModalOpen = false;
      },
    });
  }

  function openEditScopes(app: PortalApplicationRow, cred: PortalApplicationRow['credentials'][number]) {
    selectedAppId = app.id;
    editingCredId = cred.id;
    editingCredClientId = cred.client_id;
    $scopeForm.scopes_text = cred.scopes.join(' ');
    scopeModalOpen = true;
  }

  function submitEditScopes(e: SubmitEvent) {
    e.preventDefault();
    if (!selectedApp || !editingCredId) return;
    $scopeForm.post(`/portal/aplikasi/${selectedApp.id}/kredensial/${editingCredId}/scope`, {
      preserveScroll: true,
      onSuccess: () => {
        scopeModalOpen = false;
      },
    });
  }

  function revokeCredential(appId: string, credId: string) {
    router.post(
      `/portal/aplikasi/${appId}/kredensial/${credId}/cabut`,
      {},
      { preserveScroll: true },
    );
  }

  async function copySecret(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast.success('Client secret disalin ke papan klip.');
    } catch {
      toast.warning('Silakan salin client secret secara manual.');
    }
  }
</script>

<svelte:head>
  <title>Aplikasi Konsumen HUB</title>
</svelte:head>

<PageHeader eyebrow="Registri aplikasi & kredensial" eyebrowIcon="grid" title="Aplikasi Konsumen">
  {#snippet lead()}
    Kelola aplikasi terdaftar, <span class="bk-mono">redirect_uris</span> untuk OAuth Broker
    (ADR-014), serta penerbitan &amp; pencabutan <span class="bk-mono">client_secret</span>.
  {/snippet}
  {#snippet actions()}
    {#if canAdmin}
      <BkButton icon="plus" onclick={() => (createModalOpen = true)}>Daftarkan Aplikasi</BkButton>
    {:else}
      <BkBadge type="info" soft>Mode Baca Saja ({admin?.role ?? 'auditor'})</BkBadge>
    {/if}
  {/snippet}
</PageHeader>

{#if activeSecret && secretModalOpen}
  <BkAlert type="success" title="Kredensial aplikasi berhasil diterbitkan">
    Simpan <span class="bk-mono">client_secret</span> di bawah ini sekarang juga. Nilai rahasia ini
    hanya ditampilkan satu kali dan tidak disimpan dalam bentuk plaintext di basis data.
  </BkAlert>
{/if}

{#snippet codeCell(row: PortalApplicationRow)}
  <span class="bk-hub-code-chip bk-mono">{row.code}</span>
{/snippet}
{#snippet nameCell(row: PortalApplicationRow)}
  <div class="bk-fw-700">{row.name}</div>
  <div class="bk-fs-xs bk-muted">{row.owner_unit}</div>
{/snippet}
{#snippet uriCell(row: PortalApplicationRow)}
  {#if row.redirect_uris.length === 0}
    <span class="bk-fs-xs bk-muted">Belum ada redirect URI</span>
  {:else}
    <div class="bk-hub-stack">
      {#each row.redirect_uris as uri (uri)}
        <span class="bk-fs-xs bk-mono bk-truncate" title={uri}>{uri}</span>
      {/each}
    </div>
  {/if}
{/snippet}
{#snippet credCell(row: PortalApplicationRow)}
  {@const activeCount = row.credentials.filter((c) => !c.revoked_at).length}
  <BkBadge type={activeCount > 0 ? 'success' : 'outline'} soft>
    <span class="bk-mono">{activeCount} aktif / {row.credentials.length} total</span>
  </BkBadge>
{/snippet}
{#snippet statusCell(row: PortalApplicationRow)}
  <StatusBadge status={row.status} />
{/snippet}
{#snippet actionCell(row: PortalApplicationRow)}
  <div class="bk-hub-actions">
    <BkButton type="outline" size="xs" onclick={() => (selectedAppId = row.id)}>
      Lihat Kredensial
    </BkButton>
    {#if canAdmin}
      <BkButton type="outline" size="xs" icon="settings" onclick={() => openEditApp(row)}>
        Kelola
      </BkButton>
      <BkButton size="xs" icon="plus" onclick={() => openIssueCred(row)}>
        Terbitkan Secret
      </BkButton>
    {/if}
  </div>
{/snippet}

<Panel title="Daftar Aplikasi Terdaftar" subtitle="Klik baris aplikasi untuk melihat daftar kredensial mesin.">
  <BkDataTable
    columns={[
      { ...columns[0], cell: codeCell },
      { ...columns[1], cell: nameCell },
      { ...columns[2], cell: uriCell },
      { ...columns[3], cell: credCell },
      { ...columns[4], cell: statusCell },
      { ...columns[5], cell: actionCell },
    ]}
    rows={applications}
    emptyTitle="Belum ada aplikasi"
    emptyText="Daftarkan aplikasi konsumen pertama untuk mulai menerbitkan client_id dan client_secret."
  />
</Panel>

{#if selectedApp}
  <Panel
    title={`Kredensial Aplikasi: ${selectedApp.name}`}
    subtitle={`Kode: ${selectedApp.code} · Redirect URIs: ${selectedApp.redirect_uris.length}`}
  >
    {#snippet actions()}
      {#if canAdmin}
        <BkButton size="sm" icon="plus" onclick={() => selectedApp && openIssueCred(selectedApp)}>
          Terbitkan Kredensial Baru
        </BkButton>
      {/if}
    {/snippet}

    {#if selectedApp.credentials.length === 0}
      <BkEmpty
        icon="lock"
        title="Belum ada kredensial mesin"
        text="Terbitkan pasangan client_id & client_secret untuk aplikasi ini."
      />
    {:else}
      <div class="bk-table-wrap">
        <table class="bk-table">
          <caption class="bk-visually-hidden">Daftar kredensial aplikasi {selectedApp.code}</caption>
          <thead>
            <tr>
              <th scope="col">Nama &amp; Client ID</th>
              <th scope="col">Scopes</th>
              <th scope="col">Versi Token</th>
              <th scope="col">Status</th>
              <th scope="col">Dipakai Terakhir</th>
              {#if canAdmin}<th scope="col">Aksi</th>{/if}
            </tr>
          </thead>
          <tbody>
            {#each selectedApp.credentials as cred (cred.id)}
              <tr>
                <td>
                  <div class="bk-fw-700">{cred.name}</div>
                  <div class="bk-fs-xs bk-mono bk-muted">{cred.client_id}</div>
                </td>
                <td>
                  {#if cred.scopes.length === 0}
                    <span class="bk-fs-xs bk-muted">Kosong (tanpa scope)</span>
                  {:else}
                    <div class="bk-hub-actions">
                      {#each cred.scopes as scope (scope)}
                        <span class="bk-hub-code-chip bk-mono">{scope}</span>
                      {/each}
                    </div>
                  {/if}
                </td>
                <td class="bk-mono">v{cred.token_version}</td>
                <td>
                  <BkBadge type={cred.revoked_at ? 'danger' : 'success'} soft dot>
                    {cred.revoked_at ? 'Dicabut' : 'Aktif'}
                  </BkBadge>
                </td>
                <td class="bk-mono bk-fs-xs">{formatDateTimeId(cred.last_used_at)}</td>
                {#if canAdmin}
                  <td>
                    {#if !cred.revoked_at && selectedApp}
                      <div class="bk-hub-actions">
                        <BkButton
                          type="outline"
                          size="xs"
                          onclick={() => selectedApp && openEditScopes(selectedApp, cred)}
                        >
                          Ubah Scope
                        </BkButton>
                        <BkButton
                          type="danger"
                          size="xs"
                          onclick={() => selectedApp && revokeCredential(selectedApp.id, cred.id)}
                        >
                          Cabut
                        </BkButton>
                      </div>
                    {:else}
                      <span class="bk-fs-xs bk-muted">Sudah dicabut</span>
                    {/if}
                  </td>
                {/if}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </Panel>
{/if}

<BkModal bind:open={createModalOpen} title="Daftarkan Aplikasi Konsumen Baru" size="lg">
  <form id="create-app-form" class="bk-hub-form-grid" onsubmit={submitCreateApp}>
    <BkField label="Kode Aplikasi" hint="Huruf kecil, angka, dan tanda hubung." error={errors['code'] ?? null} required>
      <BkInput bind:value={$appForm.code} placeholder="corpu" class="bk-mono" invalid={Boolean(errors['code'])} />
    </BkField>
    <BkField label="Nama Aplikasi" error={errors['name'] ?? null} required>
      <BkInput bind:value={$appForm.name} placeholder="Karawang Corpu" invalid={Boolean(errors['name'])} />
    </BkField>
    <BkField label="Unit Pemilik (OPD/Bidang)" error={errors['owner_unit'] ?? null} required>
      <BkInput bind:value={$appForm.owner_unit} placeholder="BKPSDM Bidang Pengembangan" invalid={Boolean(errors['owner_unit'])} />
    </BkField>
    <BkField label="Deskripsi" error={errors['description'] ?? null}>
      <BkInput bind:value={$appForm.description} placeholder="Sistem pembelajaran ASN" />
    </BkField>
    <div class="bk-hub-form-full">
      <BkField
        label="Redirect URIs OAuth Broker (satu per baris atau pisahkan koma)"
        hint="Wajib HTTPS kecuali localhost pengembangan (ADR-014)."
        error={errors['redirect_uris'] ?? null}
      >
        <BkTextarea
          bind:value={$appForm.redirect_uris_text}
          rows={3}
          placeholder="https://corpu.karawangkab.go.id/auth/callback"
          class="bk-mono"
        />
      </BkField>
    </div>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (createModalOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="create-app-form" loading={$appForm.processing}>
      Simpan Aplikasi
    </BkButton>
  {/snippet}
</BkModal>

<BkModal bind:open={credModalOpen} title={`Terbitkan Kredensial: ${selectedApp?.name ?? ''}`}>
  <form id="issue-cred-form" class="bk-hub-stack" onsubmit={submitIssueCred}>
    <BkField label="Nama Kredensial" error={errors['name'] ?? null} required>
      <BkInput bind:value={$credForm.name} placeholder="corpu-production" />
    </BkField>
    <BkField
      label="Daftar Scope (opsional, pisahkan spasi atau koma)"
      hint="Default kosong sesuai prinsip hak akses minimal. Contoh: employees:read integration:read integration:write integration:sync sync:read webhook:write usage:read"
      error={errors['scopes'] ?? null}
    >
      <BkTextarea bind:value={$credForm.scopes_text} rows={3} class="bk-mono" placeholder="Kosongkan bila tanpa scope awal" />
    </BkField>
    <BkField label="Masa Berlaku (hari, opsional)" hint="Kosongkan bila tanpa batas tanggal.">
      <BkInput type="number" bind:value={$credForm.expires_days} class="bk-mono" />
    </BkField>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (credModalOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="issue-cred-form" loading={$credForm.processing}>
      Terbitkan Kredensial
    </BkButton>
  {/snippet}
</BkModal>

<BkModal bind:open={editAppModalOpen} title={`Kelola Aplikasi: ${selectedApp?.name ?? ''}`}>
  <form id="edit-app-form" class="bk-hub-stack" onsubmit={submitEditApp}>
    <BkField label="Status Aplikasi" error={errors['status'] ?? null}>
      <BkSelect
        bind:value={$editAppForm.status}
        options={[
          { value: 'active', label: 'Aktif (active)' },
          { value: 'suspended', label: 'Ditangguhkan (suspended)' },
          { value: 'archived', label: 'Diarsipkan (archived)' },
        ]}
      />
    </BkField>
    <BkField
      label="Redirect URIs OAuth Broker (satu per baris atau pisahkan koma)"
      hint="Wajib HTTPS kecuali localhost pengembangan (ADR-014)."
      error={errors['redirect_uris'] ?? null}
    >
      <BkTextarea bind:value={$editAppForm.redirect_uris_text} rows={4} class="bk-mono" />
    </BkField>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (editAppModalOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="edit-app-form" loading={$editAppForm.processing}>
      Simpan Perubahan
    </BkButton>
  {/snippet}
</BkModal>

<BkModal bind:open={scopeModalOpen} title={`Perbarui Scope: ${editingCredClientId}`}>
  <form id="edit-scope-form" class="bk-hub-stack" onsubmit={submitEditScopes}>
    <BkField
      label="Daftar Scope Aktif (pisahkan spasi atau koma)"
      hint="Memperbarui scope otomatis menaikkan versi token sehingga token lama wajib diperbarui."
      error={errors['scopes'] ?? null}
    >
      <BkTextarea bind:value={$scopeForm.scopes_text} rows={3} class="bk-mono" />
    </BkField>
  </form>
  {#snippet footer()}
    <BkButton type="outline" onclick={() => (scopeModalOpen = false)}>Batal</BkButton>
    <BkButton nativeType="submit" form="edit-scope-form" loading={$scopeForm.processing}>
      Simpan Scope
    </BkButton>
  {/snippet}
</BkModal>

<BkModal bind:open={secretModalOpen} title="Client Secret Baru (Tampil Sekali)">
  {#if activeSecret}
    <div class="bk-hub-stack">
      <BkAlert type="warning" title="Jangan tutup sebelum menyalin">
        HUB hanya menyimpan hash Argon2 dari <span class="bk-mono">client_secret</span>. Setelah
        jendela ini ditutup, secret tidak dapat diambil kembali.
      </BkAlert>
      <div>
        <div class="bk-fs-xs bk-muted bk-fw-700">Client ID</div>
        <pre class="bk-hub-code-block">{activeSecret.client_id}</pre>
      </div>
      <div>
        <div class="bk-fs-xs bk-muted bk-fw-700">Client Secret</div>
        <pre class="bk-hub-code-block">{activeSecret.client_secret}</pre>
      </div>
    </div>
  {/if}
  {#snippet footer()}
    {#if activeSecret}
      <BkButton
        type="outline"
        icon="copy"
        onclick={() => activeSecret && copySecret(activeSecret.client_secret)}
      >
        Salin Client Secret
      </BkButton>
    {/if}
    <BkButton onclick={() => (secretModalOpen = false)}>Sudah Saya Simpan</BkButton>
  {/snippet}
</BkModal>
