<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Link, page } from '@inertiajs/svelte';
  import { BkIcon, BkThemeToggle, BkToastHost, extractFlash } from '@bkpsdm/ui-kit-svelte';
  import LinkButton from '../components/ui/LinkButton.svelte';
  import type { HubPageSharedProps } from '../types/hub';

  interface Props {
    children?: Snippet;
  }

  const NAV = [
    { href: '/', label: 'Ringkasan', icon: 'home' },
    { href: '/integrasi', label: 'Integrasi', icon: 'activity' },
    { href: '/aplikasi', label: 'Aplikasi', icon: 'grid' },
  ];

  let { children }: Props = $props();
  let menuOpen = $state(false);

  const shared = $derived(($page.props ?? {}) as HubPageSharedProps);
  const path = $derived(($page.url ?? '/').split('?')[0]);
  const flash = $derived(extractFlash(shared));
  const brand = $derived(shared.ui_kit?.brand);
  const health = $derived(shared.system_health);
  const dbOk = $derived(health ? health.database === 'ok' : true);

  const isActive = (href: string) => (href === '/' ? path === '/' : path.startsWith(href));

  // Tutup drawer mobile setiap kali halaman berganti.
  $effect(() => {
    path;
    menuOpen = false;
  });
</script>

{#snippet navLink(item: (typeof NAV)[number])}
  <Link
    href={item.href}
    class={['bk-hub-nav-link', isActive(item.href) ? 'is-active' : ''].join(' ')}
    aria-current={isActive(item.href) ? 'page' : undefined}
  >
    <BkIcon name={item.icon} />
    <span>{item.label}</span>
  </Link>
{/snippet}

<a class="bk-hub-skip" href="#konten">Lewati ke konten</a>

<div class="bk-hub-shell">
  <header class="bk-hub-topbar">
    <div class="bk-hub-container">
      <div class="bk-hub-topbar-inner">
        <Link href="/" class="bk-hub-brand" aria-label="BKPSDM HUB — beranda">
          <span class="bk-hub-brand-mark" aria-hidden="true"><BkIcon name="layers" /></span>
          <span class="bk-hub-brand-text">
            <span class="bk-hub-brand-title bk-truncate">{brand?.name ?? 'BKPSDM HUB'}</span>
            <span class="bk-hub-brand-sub bk-truncate">{brand?.sub ?? 'BKPSDM Kabupaten Karawang'}</span>
          </span>
        </Link>

        <nav class="bk-hub-nav" aria-label="Navigasi utama">
          {#each NAV as item (item.href)}{@render navLink(item)}{/each}
        </nav>

        <div class="bk-hub-topbar-actions">
          <span class="bk-hub-health-pill" title="Status basis data PostgreSQL">
            <span class={['bk-hub-health-dot', dbOk ? '' : 'is-error']}></span>
            <span class="bk-hub-mono">{dbOk ? 'DB OK' : 'DB gangguan'}</span>
          </span>

          <BkThemeToggle cookie={true} />
          <LinkButton href="/masuk" size="sm" icon="lock">Masuk SSO</LinkButton>

          <button
            type="button"
            class="bk-icon-btn bk-hub-mobile-toggle"
            aria-label={menuOpen ? 'Tutup navigasi' : 'Buka navigasi'}
            aria-expanded={menuOpen}
            aria-controls="nav-mobile"
            onclick={() => (menuOpen = !menuOpen)}
          >
            <BkIcon name={menuOpen ? 'x' : 'menu'} />
          </button>
        </div>
      </div>

      {#if menuOpen}
        <div class="bk-hub-mobile-drawer" id="nav-mobile">
          <nav class="bk-hub-mobile-nav" aria-label="Navigasi seluler">
            {#each NAV as item (item.href)}{@render navLink(item)}{/each}
          </nav>
        </div>
      {/if}
    </div>
  </header>

  <main id="konten" class="bk-hub-main" tabindex="-1">
    <div class="bk-hub-container">{@render children?.()}</div>
  </main>

  <footer class="bk-hub-footer">
    <div class="bk-hub-container bk-hub-footer-inner">
      <span>
        BKPSDM Kabupaten Karawang · Platform integrasi pusat
        <span class="bk-hub-mono">v{health?.version ?? '0.1.0'}</span>
      </span>
      <div class="bk-hub-footer-links">
        <a href="/api/v1/health" class="bk-hub-text-link bk-hub-mono" target="_blank" rel="noreferrer">/api/v1/health</a>
        <Link href="/masuk" class="bk-hub-text-link">Portal admin SSO</Link>
      </div>
    </div>
  </footer>
</div>

<BkToastHost {flash} />
