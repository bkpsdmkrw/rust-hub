<script lang="ts">
  import { page, useForm } from '@inertiajs/svelte';
  import { BkButton, BkField, BkIcon, BkInput } from '@bkpsdm/ui-kit-svelte';
  import Panel from '../ui/Panel.svelte';
  import SelectSearch from '../ui/SelectSearch.svelte';
  import StatusBadge from '../ui/StatusBadge.svelte';
  import type { SelectOption } from '../../types/ui';
  import type { RegistryLookupResult } from '../../types/hub';

  const KIND_OPTIONS: SelectOption[] = [
    { value: 'integration', label: 'Integrasi layanan', description: 'mis. sim-asn, si-asn' },
    { value: 'application', label: 'Aplikasi pengguna HUB', description: 'mis. corpu' },
  ];

  const form = useForm({ kind: 'integration', code: '' });

  const lookup = $derived(
    ($page.flash as { lookup_result?: RegistryLookupResult } | undefined)?.lookup_result ?? null,
  );

  function submit(event: SubmitEvent) {
    event.preventDefault();
    $form.post('/cek-status', { preserveScroll: true });
  }
</script>

<Panel
  title="Verifikasi kode registri"
  subtitle="Periksa status aplikasi atau integrasi berdasarkan kodenya, tanpa login."
>
  <form class="bk-hub-form" onsubmit={submit} novalidate>
    <BkField label="Jenis entri" forId="lookup-kind" error={$form.errors.kind} required>
      <SelectSearch
        id="lookup-kind"
        bind:value={$form.kind}
        options={KIND_OPTIONS}
        placeholder="Pilih jenis entri"
        clearable={false}
        invalid={Boolean($form.errors.kind)}
        onchange={() => $form.clearErrors('kind')}
      />
    </BkField>

    <BkField
      label="Kode registri"
      forId="lookup-code"
      error={$form.errors.code}
      hint="Huruf, angka, tanda hubung (-), atau garis bawah (_)."
      required
    >
      <BkInput
        id="lookup-code"
        bind:value={$form.code}
        placeholder={$form.kind === 'application' ? 'contoh: corpu' : 'contoh: sim-asn'}
        invalid={Boolean($form.errors.code)}
        autocomplete="off"
        oninput={() => $form.clearErrors('code')}
      />
    </BkField>

    <BkButton type="primary" nativeType="submit" icon="search" loading={$form.processing} block>
      {$form.processing ? 'Memeriksa registri…' : 'Periksa status kode'}
    </BkButton>
  </form>

  {#if lookup}
    <div class="bk-hub-lookup-result" role="status">
      <div class="bk-hub-entry-top">
        <div class="bk-hub-entry-title-wrap">
          <div class="bk-hub-lookup-kind">
            {lookup.kind === 'application' ? 'Aplikasi terdaftar' : 'Integrasi terdaftar'}
          </div>
          <div class="bk-hub-entry-title bk-truncate" title={lookup.name}>{lookup.name}</div>
        </div>
        <StatusBadge status={lookup.status} />
      </div>
      <div class="bk-hub-entry-meta">
        <span class="bk-hub-code-chip">{lookup.code}</span>
        <span>{lookup.meta_primary}</span>
      </div>
      <p class="bk-hub-entry-desc"><BkIcon name="info" /> {lookup.meta_secondary}</p>
      {#if lookup.description}
        <p class="bk-hub-entry-desc bk-hub-clamp-2">{lookup.description}</p>
      {/if}
    </div>
  {/if}
</Panel>
