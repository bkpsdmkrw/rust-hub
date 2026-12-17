<script lang="ts">
  import { BkAlert, BkBadge, BkButton, BkIcon, toast } from '@bkpsdm/ui-kit-svelte';
  import LinkButton from '../../components/ui/LinkButton.svelte';
  import PageHeader from '../../components/ui/PageHeader.svelte';
  import Panel from '../../components/ui/Panel.svelte';
  import type { DeveloperDomainDoc } from '../../types/portal';

  interface Props {
    api_version: string;
    base_path: string;
    domains: DeveloperDomainDoc[];
  }

  let { api_version = 'v1', base_path = '/api/v1', domains = [] }: Props = $props();

  let selectedDomain = $state('all');
  let query = $state('');

  const filteredDomains = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return domains
      .filter((d) => selectedDomain === 'all' || d.key === selectedDomain)
      .map((domain) => {
        if (!q) return domain;
        const matchedDomain =
          domain.title.toLowerCase().includes(q) || domain.description.toLowerCase().includes(q);
        if (matchedDomain) return domain;
        return {
          ...domain,
          endpoints: domain.endpoints.filter(
            (ep) =>
              ep.path.toLowerCase().includes(q) ||
              ep.summary.toLowerCase().includes(q) ||
              ep.scope.toLowerCase().includes(q) ||
              ep.method.toLowerCase().includes(q),
          ),
        };
      })
      .filter((domain) => domain.endpoints.length > 0);
  });

  function methodBadgeType(method: string): 'primary' | 'success' | 'info' | 'warning' | 'danger' {
    switch (method.toUpperCase()) {
      case 'GET':
        return 'info';
      case 'POST':
        return 'success';
      case 'PUT':
      case 'PATCH':
        return 'warning';
      case 'DELETE':
        return 'danger';
      default:
        return 'primary';
    }
  }

  async function copySnippet(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(`${label} disalin ke papan klip.`);
    } catch {
      toast.warning('Gagal menyalin otomatis; silakan salin teks secara manual.');
    }
  }
</script>

<svelte:head>
  <title>Developer Portal API {api_version}</title>
</svelte:head>

<div class="bk-hub-section">
  <PageHeader
    eyebrow={`Dokumentasi kontrak ${api_version}`}
    eyebrowIcon="book"
    title="Developer Portal BKPSDM HUB"
  >
    {#snippet lead()}
      Referensi resmi API konsumen <span class="bk-mono">{base_path}</span> untuk integrasi aplikasi
      internal BKPSDM (Karawang Corpu, Mutasi &amp; Rotasi, dan layanan mitra).
    {/snippet}
    {#snippet actions()}
      <LinkButton href="/" variant="outline" size="sm" icon="home">Ringkasan HUB</LinkButton>
      <LinkButton href="/masuk" size="sm" icon="lock">Masuk Portal Admin</LinkButton>
    {/snippet}
  </PageHeader>
</div>

<div class="bk-hub-section">
  <BkAlert type="info" title="Prinsip integrasi aman (ADR-004, ADR-010, ADR-014)">
    Aplikasi konsumen tidak pernah menyimpan kredensial sistem eksternal. Gunakan
    <span class="bk-mono">client_credentials</span> untuk akses data mesin (TTL 3600 d) dan
    OAuth Broker HUB (<span class="bk-mono">/api/v1/oauth/authorize</span>) untuk login pengguna ASN (TTL 900 d).
  </BkAlert>
</div>

<div class="bk-hub-section bk-hub-dev-layout">
  <aside class="bk-hub-dev-nav" aria-label="Navigasi domain API">
    <div class="bk-hub-sidebar-heading">Filter Domain</div>
    <button
      type="button"
      class={['bk-hub-sidebar-link', selectedDomain === 'all' ? 'is-active' : ''].join(' ')}
      onclick={() => (selectedDomain = 'all')}
    >
      <BkIcon name="layers" />
      <span>Semua Domain ({domains.length})</span>
    </button>
    {#each domains as domain (domain.key)}
      <a
        href={`#domain-${domain.key}`}
        class={['bk-hub-sidebar-link', selectedDomain === domain.key ? 'is-active' : ''].join(' ')}
        onclick={() => (selectedDomain = domain.key)}
      >
        <BkIcon name="file-text" />
        <span class="bk-truncate">{domain.title}</span>
      </a>
    {/each}
  </aside>

  <div class="bk-hub-stack">
    <Panel>
      <div class="bk-hub-filter-bar">
        <div class="bk-hub-filter-item">
          <label class="bk-label" for="dev-search">Cari endpoint, path, atau scope</label>
          <input
            id="dev-search"
            type="search"
            class="bk-input"
            bind:value={query}
            placeholder="Contoh: employees, If-Match, X-Hub-Signature-256…"
          />
        </div>
        {#if selectedDomain !== 'all' || query}
          <BkButton
            type="outline"
            size="sm"
            icon="x"
            onclick={() => {
              selectedDomain = 'all';
              query = '';
            }}
          >
            Reset filter
          </BkButton>
        {/if}
      </div>

      {#if filteredDomains.length === 0}
        <BkAlert type="warning" title="Tidak ada endpoint yang cocok">
          Ubah kata kunci pencarian atau pilih "Semua Domain".
        </BkAlert>
      {/if}
    </Panel>

    {#each filteredDomains as domain (domain.key)}
      <section id={`domain-${domain.key}`}>
        <Panel title={domain.title} subtitle={domain.description}>
          {#snippet actions()}
            <BkBadge type="primary" soft>{domain.badge}</BkBadge>
          {/snippet}

          <div class="bk-hub-stack">
            {#each domain.endpoints as ep (ep.method + ep.path)}
              <article class="bk-hub-dev-endpoint">
                <div class="bk-hub-dev-endpoint-head">
                  <div class="bk-hub-dev-path">
                    <BkBadge type={methodBadgeType(ep.method)} soft>
                      <span class="bk-mono">{ep.method}</span>
                    </BkBadge>
                    <code class="bk-mono bk-fw-700">{ep.path}</code>
                  </div>
                  <BkBadge type="outline">
                    <span class="bk-mono">Scope: {ep.scope}</span>
                  </BkBadge>
                </div>

                <p class="bk-hub-section-sub">{ep.summary}</p>

                {#if ep.headers && ep.headers.length > 0}
                  <div>
                    <div class="bk-fs-xs bk-fw-700 bk-muted bk-mb-2">Header / Parameter</div>
                    <ul class="bk-hub-list-inline">
                      {#each ep.headers as hdr (hdr)}
                        <li><code class="bk-mono">{hdr}</code></li>
                      {/each}
                    </ul>
                  </div>
                {/if}

                {#if ep.request_example}
                  <div>
                    <div class="bk-hub-actions bk-mb-2">
                      <span class="bk-fs-xs bk-fw-700 bk-muted">Contoh Permintaan</span>
                      <BkButton
                        type="ghost"
                        size="xs"
                        icon="copy"
                        onclick={() => copySnippet(ep.request_example ?? '', 'Contoh permintaan')}
                      >
                        Salin
                      </BkButton>
                    </div>
                    <pre class="bk-hub-code-block">{ep.request_example}</pre>
                  </div>
                {/if}

                <div>
                  <div class="bk-hub-actions bk-mb-2">
                    <span class="bk-fs-xs bk-fw-700 bk-muted">Contoh Respons</span>
                    <BkButton
                      type="ghost"
                      size="xs"
                      icon="copy"
                      onclick={() => copySnippet(ep.response_example, 'Contoh respons')}
                    >
                      Salin
                    </BkButton>
                  </div>
                  <pre class="bk-hub-code-block">{ep.response_example}</pre>
                </div>

                {#if ep.notes && ep.notes.length > 0}
                  <ul class="bk-hub-list-inline">
                    {#each ep.notes as note (note)}
                      <li>{note}</li>
                    {/each}
                  </ul>
                {/if}
              </article>
            {/each}
          </div>
        </Panel>
      </section>
    {/each}
  </div>
</div>
