<script lang="ts">
  import { page, useForm } from '@inertiajs/svelte';
  import {
    BkAlert,
    BkBadge,
    BkButton,
    BkField,
    BkIcon,
    BkInput,
    extractFlash,
  } from '@bkpsdm/ui-kit-svelte';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import PolicyItem from '../../components/ui/PolicyItem.svelte';

  interface Props {
    sso_provider?: string;
    sso_flow?: string;
    sso_ready?: boolean;
    sso_error?: string | null;
    break_glass_enabled?: boolean;
  }

  let {
    sso_provider = 'SIM-ASN BKPSDM Kabupaten Karawang',
    sso_flow = 'OAuth 2.0 Authorization Code + PKCE (S256)',
    sso_ready = true,
    sso_error = null,
    break_glass_enabled = true,
  }: Props = $props();

  let showBreakGlass = $state(false);

  const shared = $derived(($page.props ?? {}) as Record<string, unknown>);
  const flash = $derived(extractFlash(shared));
  const errors = $derived((shared['errors'] ?? {}) as Record<string, string>);
  const effectiveError = $derived(
    sso_error ?? flash?.error ?? flash?.danger ?? errors['sso'] ?? null,
  );

  const form = useForm({
    email: '',
    password: '',
  });

  function submitBreakGlass(e: SubmitEvent) {
    e.preventDefault();
    $form.post('/masuk/break-glass', {
      preserveScroll: true,
      onFinish: () => {
        $form.password = '';
      },
    });
  }
</script>

<svelte:head>
  <title>Masuk portal admin</title>
</svelte:head>

<div class="bk-hub-narrow bk-hub-panel bk-hub-stack">
  <PageHeader eyebrow="Autentikasi portal HUB" eyebrowIcon="lock" title="Masuk portal admin">
    {#snippet lead()}
      Sesuai <strong>ADR-012</strong>, Admin HUB, Operator, dan Auditor masuk lewat delegasi SSO SIM-ASN.
      HUB tidak menyimpan kata sandi lokal untuk akun portal reguler.
    {/snippet}
    {#snippet actions()}
      <BkBadge type={sso_ready ? 'success' : 'warning'} soft dot>
        {sso_ready ? 'SSO Siap' : 'SSO Belum Aktif'}
      </BkBadge>
    {/snippet}
  </PageHeader>

  {#if effectiveError}
    <BkAlert type="danger" title="Autentikasi gagal">
      {effectiveError}
    </BkAlert>
  {/if}

  {#if flash?.success}
    <BkAlert type="success" title="Informasi">
      {flash.success}
    </BkAlert>
  {/if}

  <BkAlert type="info" title="Login SSO SIM-ASN">
    Alur <span class="bk-mono">{sso_flow}</span> menuju <strong>{sso_provider}</strong>.
    Hanya akun yang terdaftar aktif di <span class="bk-mono">hub_admins</span> yang diizinkan masuk.
  </BkAlert>

  <div class="bk-hub-actions">
    <a href="/masuk/sso" class="bk-btn bk-btn-primary">
      <BkIcon name="lock" />
      <span>Masuk lewat SSO SIM-ASN</span>
    </a>
    <LinkButton href="/" variant="outline" icon="home">Ringkasan HUB</LinkButton>
    <LinkButton href="/developer" variant="ghost" icon="book">Developer Portal</LinkButton>
  </div>

  <div class="bk-hub-policy-list">
    <PolicyItem icon="shield" title="Peran lokal tetap terisolasi">
      SIM-ASN memverifikasi identitas; hak akses <span class="bk-mono">hub_admin / hub_operator / hub_auditor</span>
      ditegakkan di HUB.
    </PolicyItem>
    <PolicyItem icon="alert" title="Akun darurat Break-Glass">
      Hanya dipakai saat SIM-ASN tidak dapat dijangkau. Setiap percobaan masuk berhasil maupun gagal
      dicatat pada <span class="bk-mono">audit_events</span>.
    </PolicyItem>
  </div>

  {#if break_glass_enabled}
    <Panel
      title="Akses Darurat Break-Glass"
      subtitle="Gunakan hanya saat gangguan SSO SIM-ASN dan atas persetujuan insiden."
    >
      {#snippet actions()}
        <BkButton
          type="outline"
          size="xs"
          icon={showBreakGlass ? 'chevron-down' : 'settings'}
          onclick={() => (showBreakGlass = !showBreakGlass)}
        >
          {showBreakGlass ? 'Sembunyikan Form' : 'Buka Form Darurat'}
        </BkButton>
      {/snippet}

      {#if showBreakGlass || Boolean(errors['email']) || Boolean(errors['password'])}
        <form class="bk-hub-stack" onsubmit={submitBreakGlass}>
          <BkAlert type="warning" title="Pemakaian akun darurat diaudit">
            Login break-glass langsung mencatat alamat IP, waktu, dan ID aktor di jejak audit keamanan.
          </BkAlert>

          <BkField
            label="Email Akun Break-Glass"
            forId="bg-email"
            error={errors['email'] ?? null}
            required
          >
            <BkInput
              id="bg-email"
              type="email"
              bind:value={$form.email}
              placeholder="breakglass@bkpsdm.karawangkab.go.id"
              invalid={Boolean(errors['email'])}
              autocomplete="username"
            />
          </BkField>

          <BkField
            label="Kata Sandi Darurat"
            forId="bg-password"
            error={errors['password'] ?? null}
            required
          >
            <BkInput
              id="bg-password"
              type="password"
              password={true}
              bind:value={$form.password}
              placeholder="Masukkan kata sandi dari secret manager…"
              invalid={Boolean(errors['password'])}
              autocomplete="current-password"
            />
          </BkField>

          <div class="bk-hub-actions">
            <BkButton nativeType="submit" type="danger" icon="shield" loading={$form.processing}>
              Masuk dengan Break-Glass
            </BkButton>
          </div>
        </form>
      {/if}
    </Panel>
  {/if}
</div>
