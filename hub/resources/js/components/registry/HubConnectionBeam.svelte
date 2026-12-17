<script lang="ts">
  import { BkIcon } from '@bkpsdm/ui-kit-svelte';
  import {
    formatNumberId,
    type HubOverviewMetrics,
    type PublicApplicationSummary,
    type ServiceCoverageRow,
  } from '../../types/hub';

  interface Props {
    applications: PublicApplicationSummary[];
    serviceMatrix: ServiceCoverageRow[];
    overview: HubOverviewMetrics;
    selectedAdapter?: string;
    onSelectAdapter?: (adapterKey: string) => void;
  }

  interface ConsumerNode {
    code: string;
    name: string;
    icon: string;
    isLive: boolean;
  }

  interface UpstreamNode {
    adapterKey: string;
    label: string;
    title: string;
    icon: string;
    count: number;
    isLive: boolean;
  }

  interface BeamGeometry {
    d: string;
    srcX: number;
    srcY: number;
    destX: number;
    destY: number;
    delay: number;
  }

  let nextUid = 0;

  const FALLBACK_CONSUMERS: ConsumerNode[] = [
    { code: 'corpu', name: 'Karawang Corpu', icon: 'graduation', isLive: false },
    { code: 'mutasi', name: 'Mutasi & Rotasi', icon: 'arrow-swap', isLive: false },
    { code: 'layanan-asn', name: 'Layanan ASN', icon: 'id-card', isLive: false },
  ];

  const ADAPTER_ICON_MAP: Record<string, { label: string; icon: string }> = {
    sim_asn: { label: 'SIM-ASN', icon: 'database' },
    si_asn: { label: 'SI-ASN BKN', icon: 'building' },
    tte: { label: 'TTE / Mitra', icon: 'shield' },
    generic_rest: { label: 'REST Mitra', icon: 'external' },
  };

  const BEAM_SPECS: Array<{ side: 'left' | 'right'; index: number; toHub: boolean; delay: number }> = [
    { side: 'left', index: 0, toHub: true, delay: 0.0 },
    { side: 'left', index: 1, toHub: false, delay: 1.1 },
    { side: 'left', index: 2, toHub: true, delay: 2.2 },
    { side: 'right', index: 0, toHub: true, delay: 0.5 },
    { side: 'right', index: 1, toHub: true, delay: 1.6 },
    { side: 'right', index: 2, toHub: false, delay: 2.7 },
  ];

  const DURATION_SEC = 4.2;
  const COMET_SPAN = 0.38;

  function pickConsumerIcon(code: string, name: string, index: number): string {
    const text = `${code} ${name}`.toLowerCase();
    if (text.includes('corpu') || text.includes('diklat')) return 'graduation';
    if (text.includes('mutasi') || text.includes('rotasi')) return 'arrow-swap';
    if (text.includes('kinerja') || text.includes('skp')) return 'chart';
    if (text.includes('presensi') || text.includes('cuti')) return 'calendar';
    return ['grid', 'users', 'briefcase'][index % 3];
  }

  let {
    applications = [],
    serviceMatrix = [],
    overview,
    selectedAdapter = '',
    onSelectAdapter,
  }: Props = $props();

  const uid = `hub-beam-${++nextUid}`;

  const leftNodes = $derived.by<ConsumerNode[]>(() => {
    const slots: ConsumerNode[] = [];
    for (let i = 0; i < 3; i++) {
      const app = applications[i];
      if (app) {
        slots.push({
          code: app.code,
          name: app.name,
          icon: pickConsumerIcon(app.code, app.name, i),
          isLive: app.status === 'active',
        });
      } else {
        slots.push(FALLBACK_CONSUMERS[i]);
      }
    }
    return slots;
  });

  const rightNodes = $derived.by<UpstreamNode[]>(() => {
    const byKey = new Map(serviceMatrix.map((row) => [row.adapter_key, row]));
    const preferredKeys = ['sim_asn', 'si_asn', 'tte'];
    const picked: ServiceCoverageRow[] = [];

    for (const key of preferredKeys) {
      const match = byKey.get(key);
      if (match) picked.push(match);
    }

    for (const row of serviceMatrix) {
      if (picked.length >= 3) break;
      if (!picked.some((p) => p.adapter_key === row.adapter_key)) {
        picked.push(row);
      }
    }

    if (picked.length > 0) {
      return picked.slice(0, 3).map((row) => {
        const meta = ADAPTER_ICON_MAP[row.adapter_key];
        return {
          adapterKey: row.adapter_key,
          label: meta?.label ?? row.adapter_key,
          title: row.adapter_name,
          icon: meta?.icon ?? 'external',
          count: row.integration_count,
          isLive: row.active_count > 0 || row.readiness === 'active',
        };
      });
    }

    return [
      { adapterKey: 'sim_asn', label: 'SIM-ASN', title: 'SIM-ASN Kabupaten Karawang', icon: 'database', count: 0, isLive: false },
      { adapterKey: 'si_asn', label: 'SI-ASN BKN', title: 'SI-ASN BKN Pusat', icon: 'building', count: 0, isLive: false },
      { adapterKey: 'tte', label: 'TTE / Mitra', title: 'Tanda Tangan Elektronik & Mitra', icon: 'shield', count: 0, isLive: false },
    ];
  });

  let stageEl = $state<HTMLDivElement | null>(null);
  let hubEl = $state<HTMLDivElement | null>(null);
  let leftCircleEls = $state<(HTMLElement | null)[]>([null, null, null]);
  let rightCircleEls = $state<(HTMLElement | null)[]>([null, null, null]);
  let gradEls = $state<(SVGLinearGradientElement | null)[]>([]);

  let svgSize = $state({ w: 360, h: 256 });
  let beams = $state<BeamGeometry[]>([]);
  let reducedMotion = $state(false);
  let isVisible = $state(true);

  function computeGeometry() {
    if (!stageEl || !hubEl) return;

    const stageRect = stageEl.getBoundingClientRect();
    if (stageRect.width < 1 || stageRect.height < 1) return;

    const hubRect = hubEl.getBoundingClientRect();
    const hx = hubRect.left - stageRect.left + hubRect.width / 2;
    const hy = hubRect.top - stageRect.top + hubRect.height / 2;

    const nextBeams: BeamGeometry[] = [];

    for (const spec of BEAM_SPECS) {
      const el = spec.side === 'left' ? leftCircleEls[spec.index] : rightCircleEls[spec.index];
      if (!el) continue;

      const rect = el.getBoundingClientRect();
      const ox = rect.left - stageRect.left + rect.width / 2;
      const oy = rect.top - stageRect.top + rect.height / 2;

      const cx = (ox + hx) / 2;
      const cy = oy + (hy - oy) * 0.92;
      const d = `M ${ox.toFixed(1)},${oy.toFixed(1)} Q ${cx.toFixed(1)},${cy.toFixed(1)} ${hx.toFixed(1)},${hy.toFixed(1)}`;

      nextBeams.push({
        d,
        srcX: spec.toHub ? ox : hx,
        srcY: spec.toHub ? oy : hy,
        destX: spec.toHub ? hx : ox,
        destY: spec.toHub ? hy : oy,
        delay: spec.delay,
      });
    }

    svgSize = {
      w: Math.round(stageRect.width),
      h: Math.round(stageRect.height),
    };
    beams = nextBeams;
  }

  $effect(() => {
    // Depend on node lists so geometry updates if items change.
    leftNodes;
    rightNodes;

    if (!stageEl) return;

    computeGeometry();

    const ro = new ResizeObserver(() => {
      computeGeometry();
    });
    ro.observe(stageEl);
    if (hubEl) ro.observe(hubEl);

    const onResize = () => computeGeometry();
    window.addEventListener('resize', onResize, { passive: true });

    let io: IntersectionObserver | null = null;
    if (typeof IntersectionObserver !== 'undefined') {
      io = new IntersectionObserver(
        (entries) => {
          isVisible = entries.some((entry) => entry.isIntersecting);
        },
        { threshold: 0.05 },
      );
      io.observe(stageEl);
    }

    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    reducedMotion = mq.matches;
    const onMotionChange = (e: MediaQueryListEvent) => {
      reducedMotion = e.matches;
    };
    mq.addEventListener('change', onMotionChange);

    return () => {
      ro.disconnect();
      io?.disconnect();
      window.removeEventListener('resize', onResize);
      mq.removeEventListener('change', onMotionChange);
    };
  });

  $effect(() => {
    const activeBeams = beams;
    if (activeBeams.length === 0) return;

    if (reducedMotion) {
      activeBeams.forEach((beam, i) => {
        const grad = gradEls[i];
        if (!grad) return;
        grad.setAttribute('x1', beam.srcX.toFixed(1));
        grad.setAttribute('y1', beam.srcY.toFixed(1));
        grad.setAttribute('x2', beam.destX.toFixed(1));
        grad.setAttribute('y2', beam.destY.toFixed(1));
      });
      return;
    }

    if (!isVisible) return;

    let rafId = 0;
    const t0 = performance.now();

    const tick = (now: number) => {
      if (document.hidden) {
        rafId = requestAnimationFrame(tick);
        return;
      }

      for (let i = 0; i < activeBeams.length; i++) {
        const beam = activeBeams[i];
        const grad = gradEls[i];
        if (!grad) continue;

        const shifted = (now - t0) / 1000 - beam.delay;
        let head = -0.05;
        if (shifted >= 0) {
          const raw = (shifted % DURATION_SEC) / DURATION_SEC;
          const eased = 1 - Math.pow(1 - raw, 3.2);
          head = -0.05 + eased * (1.05 + COMET_SPAN);
        }
        const tail = head - COMET_SPAN;

        const x1 = beam.srcX + (beam.destX - beam.srcX) * tail;
        const y1 = beam.srcY + (beam.destY - beam.srcY) * tail;
        const x2 = beam.srcX + (beam.destX - beam.srcX) * head;
        const y2 = beam.srcY + (beam.destY - beam.srcY) * head;

        grad.setAttribute('x1', x1.toFixed(1));
        grad.setAttribute('y1', y1.toFixed(1));
        grad.setAttribute('x2', x2.toFixed(1));
        grad.setAttribute('y2', y2.toFixed(1));
      }

      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);

    return () => {
      cancelAnimationFrame(rafId);
    };
  });

  function handleAdapterClick(adapterKey: string) {
    if (!onSelectAdapter) return;
    onSelectAdapter(selectedAdapter === adapterKey ? '' : adapterKey);
  }
</script>

<figure class="bk-hub-beam-card" aria-label="Topologi aliran data aplikasi pengguna ke layanan mitra melalui BKPSDM HUB">
  <div class="bk-hub-beam-head">
    <span>Aplikasi konsumen</span>
    <span>Gateway</span>
    <span>Layanan mitra</span>
  </div>

  <div class="bk-hub-beam-stage" bind:this={stageEl}>
    <svg
      class="bk-hub-beam-svg"
      aria-hidden="true"
      width={svgSize.w}
      height={svgSize.h}
      viewBox={`0 0 ${svgSize.w} ${svgSize.h}`}
    >
      <defs>
        {#each beams as beam, i (i)}
          <linearGradient
            id={`${uid}-grad-${i}`}
            gradientUnits="userSpaceOnUse"
            bind:this={gradEls[i]}
            x1={reducedMotion ? beam.srcX : 0}
            y1={reducedMotion ? beam.srcY : 0}
            x2={reducedMotion ? beam.destX : 0}
            y2={reducedMotion ? beam.destY : 0}
          >
            <stop offset="0%" style="stop-color: var(--bk-primary)" stop-opacity="0" />
            <stop
              offset="55%"
              style="stop-color: var(--bk-primary)"
              stop-opacity={reducedMotion ? '0.35' : '0.85'}
            />
            <stop
              offset="92%"
              style="stop-color: var(--bk-bright)"
              stop-opacity={reducedMotion ? '0.45' : '1'}
            />
            <stop offset="100%" style="stop-color: var(--bk-bright)" stop-opacity="0" />
          </linearGradient>
        {/each}
      </defs>

      {#each beams as beam, i (i)}
        <path d={beam.d} class="bk-hub-beam-track" />
        <path d={beam.d} class="bk-hub-beam-pulse" stroke={`url(#${uid}-grad-${i})`} />
      {/each}
    </svg>

    <div class="bk-hub-beam-cols">
      <div class="bk-hub-beam-col">
        {#each leftNodes as node, i (node.code + '-' + i)}
          <div class="bk-hub-beam-node" title={node.name}>
            <span
              class={['bk-hub-beam-circle', node.isLive ? 'is-live' : ''].join(' ')}
              bind:this={leftCircleEls[i]}
            >
              <BkIcon name={node.icon} />
            </span>
            <span class="bk-hub-beam-label bk-hub-mono" title={node.name}>{node.code}</span>
          </div>
        {/each}
      </div>

      <div class="bk-hub-beam-center-wrap">
        <div class="bk-hub-beam-center" bind:this={hubEl} title="BKPSDM HUB Gateway">
          <BkIcon name="layers" />
        </div>
        <span class="bk-hub-beam-center-tag bk-hub-mono">BKPSDM HUB</span>
      </div>

      <div class="bk-hub-beam-col">
        {#each rightNodes as node, i (node.adapterKey)}
          {#if onSelectAdapter}
            {@const selected = selectedAdapter === node.adapterKey}
            <button
              type="button"
              class={['bk-hub-beam-node is-interactive', selected ? 'is-selected' : ''].join(' ')}
              title={`${node.title} — klik untuk filter integrasi`}
              aria-pressed={selected}
              onclick={() => handleAdapterClick(node.adapterKey)}
            >
              <span
                class={['bk-hub-beam-circle', node.isLive ? 'is-live' : ''].join(' ')}
                bind:this={rightCircleEls[i]}
              >
                <BkIcon name={node.icon} />
              </span>
              <span class="bk-hub-beam-label bk-hub-mono">{node.label}</span>
            </button>
          {:else}
            <div class="bk-hub-beam-node" title={node.title}>
              <span
                class={['bk-hub-beam-circle', node.isLive ? 'is-live' : ''].join(' ')}
                bind:this={rightCircleEls[i]}
              >
                <BkIcon name={node.icon} />
              </span>
              <span class="bk-hub-beam-label bk-hub-mono">{node.label}</span>
            </div>
          {/if}
        {/each}
      </div>
    </div>
  </div>

  <figcaption class="bk-hub-beam-foot">
    <span class="bk-hub-beam-foot-left">
      <BkIcon name="shield" />
      <span>Pertukaran data terisolasi JWT &amp; OAuth2</span>
    </span>
    <span class="bk-hub-mono">
      {formatNumberId(overview.applications.total)} aplikasi ⇄ HUB ⇄ {formatNumberId(overview.adapters.total)} adapter
    </span>
  </figcaption>
</figure>
