<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Link, page, router } from '@inertiajs/svelte';
  import {
    BkAppShell,
    BkBadge,
    BkButton,
    BkIcon,
    BkThemeToggle,
    BkToastHost,
    extractFlash,
  } from '@bkpsdm/ui-kit-svelte';
  import type { HubPageSharedProps } from '../types/hub';
  import { getPortalRoleLabel, type PortalAdminUser } from '../types/portal';

  interface Props {
    children?: Snippet;
  }

  interface NavItem {
    href: string;
    label: string;
    icon: string;
    exact?: boolean;
  }

  const OPS_NAV: NavItem[] = [
    { href: '/portal', label: 'Dasbor Portal', icon: 'home', exact: true },
    { href: '/portal/aplikasi', label: 'Aplikasi Konsumen', icon: 'grid' },
    { href: '/portal/integrasi', label: 'Integrasi Layanan', icon: 'activity' },
    { href: '/portal/sinkronisasi', label: 'Riwayat Sinkronisasi', icon: 'refresh' },
    { href: '/portal/webhook', label: 'Webhook', icon: 'send' },
  ];

  const AUDIT_NAV: NavItem[] = [
    { href: '/portal/log', label: 'Log Integrasi', icon: 'file-text' },
    { href: '/portal/audit', label: 'Jejak Audit', icon: 'shield' },
  ];

  const REF_NAV: NavItem[] = [
    { href: '/developer', label: 'Developer Portal', icon: 'book' },
    { href: '/', label: 'Katalog Publik', icon: 'external', exact: true },
  ];

  let { children }: Props = $props();

  const shared = $derived(($page.props ?? {}) as HubPageSharedProps & { portal_admin?: PortalAdminUser | null });
  const path = $derived(($page.url ?? '/portal').split('?')[0]);
  const flash = $derived(extractFlash(shared));
  const admin = $derived(shared.portal_admin ?? null);
  const health = $derived(shared.system_health);
  const dbOk = $derived(health ? health.database === 'ok' : true);

  function isActive(item: NavItem): boolean {
    if (item.exact) return path === item.href;
    return path === item.href || path.startsWith(`${item.href}/`);
  }

  function logout() {
    router.post('/keluar');
  }
</script>

{#snippet navGroup(heading: string, items: NavItem[])}
  <div class="bk-hub-sidebar-section">
    <div class="bk-hub-sidebar-heading">{heading}</div>
    {#each items as item (item.href)}
      <Link
        href={item.href}
        class={['bk-hub-sidebar-link', isActive(item) ? 'is-active' : ''].join(' ')}
        aria-current={isActive(item) ? 'page' : undefined}
      >
        <BkIcon name={item.icon} />
        <span>{item.label}</span>
      </Link>
    {/each}
  </div>
{/snippet}

<BkAppShell
  brandTitle="BKPSDM HUB"
  brandSub="Portal Operasional v2"
  brandMark="HB"
  title="Portal Admin & Self-Service"
  showSearch={false}
>
  {#snippet sidebar()}
    {@render navGroup('Operasional', OPS_NAV)}
    {@render navGroup('Pemantauan & Audit', AUDIT_NAV)}
    {@render navGroup('Referensi', REF_NAV)}
  {/snippet}

  {#snippet sidebarFooter()}
    <div class="bk-hub-stack">
      {#if admin}
        <div class="bk-hub-admin-card">
          <div class="bk-hub-admin-meta">
            <span class="bk-hub-admin-name bk-truncate" title={admin.display_name}>
              {admin.display_name}
            </span>
            <span class="bk-fs-xs bk-muted bk-truncate">
              {admin.email ?? admin.sim_asn_user_id ?? 'Akun Darurat'}
            </span>
          </div>
          <div class="bk-hub-actions">
            <BkBadge type={admin.role === 'hub_admin' ? 'primary' : 'info'} soft>
              {getPortalRoleLabel(admin.role)}
            </BkBadge>
            {#if admin.is_break_glass}
              <BkBadge type="warning" soft>Break-Glass</BkBadge>
            {/if}
          </div>
        </div>
      {/if}
      <BkButton type="outline" size="sm" icon="log-out" block onclick={logout}>
        Keluar Portal
      </BkButton>
    </div>
  {/snippet}

  {#snippet topbarRight()}
    <span class="bk-hub-health-pill" title="Status basis data PostgreSQL">
      <span class={['bk-hub-health-dot', dbOk ? '' : 'is-error']}></span>
      <span class="bk-mono">{dbOk ? 'DB OK' : 'DB gangguan'}</span>
    </span>
    {#if admin}
      <BkBadge type={admin.role === 'hub_admin' ? 'primary' : 'info'} soft dot>
        {getPortalRoleLabel(admin.role)}
      </BkBadge>
    {/if}
    <BkThemeToggle cookie={true} />
  {/snippet}

  <div class="bk-hub-stack">
    {@render children?.()}
  </div>
</BkAppShell>

<BkToastHost {flash} />
