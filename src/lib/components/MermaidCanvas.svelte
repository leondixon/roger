<script lang="ts">
  import { untrack } from 'svelte';
  import { Maximize2, Minus, Plus, Scan } from 'lucide-svelte';
  import { reportMermaidError } from '../errorReporter';
  import {
    formatMermaidError,
    getCurrentMermaidTheme,
    onMermaidThemeChange,
    renderMermaidSvg,
    type MermaidTheme
  } from '../mermaid';
  import { Spinner } from './ui';

  interface Props {
    source: string;
    title?: string;
    fillHeight?: boolean;
    height?: string;
    onExpand?: () => void;
  }

  let {
    source,
    title = 'Diagram',
    fillHeight = false,
    height = 'clamp(360px, 50vh, 520px)',
    onExpand
  }: Props = $props();

  const MIN_READABLE_SCALE = 0.72;
  const MIN_ZOOM = 0.2;
  const MAX_ZOOM = 3.0;
  const STAGE_PAD = 24;

  let viewportEl = $state<HTMLDivElement | null>(null);
  let svgHostEl = $state<HTMLDivElement | null>(null);

  let theme = $state<MermaidTheme>(getCurrentMermaidTheme());
  let status = $state<'loading' | 'ready' | 'error'>('loading');
  let errorMsg = $state('');
  let renderedSvg = $state('');

  let natW = $state(0);
  let natH = $state(0);
  let viewW = $state(0);
  let viewH = $state(0);

  let scale = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let userInteracted = $state(false);
  let clippedOnLoad = $state(false);
  let isDragging = $state(false);

  let dragPointerId: number | null = null;
  let dragStartX = 0;
  let dragStartY = 0;
  let dragOriginTx = 0;
  let dragOriginTy = 0;

  let renderSeq = 0;
  let lastSource = '';

  const zoomPercent = $derived(Math.round(scale * 100));
  const canPanX = $derived(natW > 0 && viewW > 0 && natW * scale > viewW - STAGE_PAD);
  const canPanY = $derived(natH > 0 && viewH > 0 && natH * scale > viewH - STAGE_PAD);
  const canPan = $derived(canPanX || canPanY);

  function clamp(val: number, lo: number, hi: number): number {
    return Math.max(lo, Math.min(hi, val));
  }

  function computeFitScale(vw: number, vh: number, sw: number, sh: number): number {
    if (vw <= 0 || vh <= 0 || sw <= 0 || sh <= 0) return 1;
    const availW = Math.max(80, vw - STAGE_PAD * 2);
    const availH = Math.max(80, vh - STAGE_PAD * 2);
    return clamp(Math.min(availW / sw, availH / sh, 1), MIN_ZOOM, 1);
  }

  function clampTranslation(nextTx: number, nextTy: number, s: number): { x: number; y: number } {
    if (viewW <= 0 || viewH <= 0 || natW <= 0 || natH <= 0) {
      return { x: nextTx, y: nextTy };
    }
    const scaledW = natW * s;
    const scaledH = natH * s;
    const minVisibleX = Math.min(140, scaledW * 0.4);
    const minVisibleY = Math.min(100, scaledH * 0.4);

    let x: number;
    if (scaledW <= viewW - STAGE_PAD * 2) {
      const margin = Math.max(STAGE_PAD, (viewW - scaledW) / 2);
      x = clamp(nextTx, STAGE_PAD - minVisibleX, viewW - STAGE_PAD - scaledW + minVisibleX);
      if (!userInteracted) x = margin;
    } else {
      x = clamp(nextTx, viewW - scaledW - STAGE_PAD, STAGE_PAD);
    }

    let y: number;
    if (scaledH <= viewH - STAGE_PAD * 2) {
      const margin = Math.max(STAGE_PAD, (viewH - scaledH) / 2);
      y = clamp(nextTy, STAGE_PAD - minVisibleY, viewH - STAGE_PAD - scaledH + minVisibleY);
      if (!userInteracted) y = margin;
    } else {
      y = clamp(nextTy, viewH - scaledH - STAGE_PAD, STAGE_PAD);
    }

    return { x, y };
  }

  function applySmartInitialView() {
    if (viewW <= 0 || viewH <= 0 || natW <= 0 || natH <= 0) return;
    const fit = computeFitScale(viewW, viewH, natW, natH);
    if (fit >= MIN_READABLE_SCALE) {
      scale = fit;
      tx = Math.round((viewW - natW * fit) / 2);
      ty = Math.round((viewH - natH * fit) / 2);
      clippedOnLoad = false;
    } else {
      // Keep text comfortably readable instead of crushing dense diagrams into unreadable pixels.
      const readable = MIN_READABLE_SCALE;
      scale = readable;
      tx = Math.round((viewW - natW * readable) / 2);
      ty = STAGE_PAD;
      clippedOnLoad = true;
    }
  }

  function zoomToFit() {
    if (viewW <= 0 || viewH <= 0 || natW <= 0 || natH <= 0) return;
    userInteracted = true;
    const fit = computeFitScale(viewW, viewH, natW, natH);
    scale = fit;
    tx = Math.round((viewW - natW * fit) / 2);
    ty = Math.round((viewH - natH * fit) / 2);
  }

  function zoomToActual(anchorX?: number, anchorY?: number) {
    if (viewW <= 0 || viewH <= 0 || natW <= 0 || natH <= 0) return;
    userInteracted = true;
    if (anchorX !== undefined && anchorY !== undefined) {
      const ratio = 1 / scale;
      const clamped = clampTranslation(
        anchorX - (anchorX - tx) * ratio,
        anchorY - (anchorY - ty) * ratio,
        1
      );
      scale = 1;
      tx = Math.round(clamped.x);
      ty = Math.round(clamped.y);
      return;
    }
    scale = 1;
    tx = Math.round((viewW - natW) / 2);
    ty = natH <= viewH - STAGE_PAD * 2 ? Math.round((viewH - natH) / 2) : STAGE_PAD;
  }

  function zoomBy(factor: number, anchorX?: number, anchorY?: number) {
    if (viewW <= 0 || viewH <= 0 || natW <= 0 || natH <= 0) return;
    userInteracted = true;
    const nextScale = clamp(scale * factor, MIN_ZOOM, MAX_ZOOM);
    if (Math.abs(nextScale - scale) < 0.001) return;
    const ax = anchorX ?? viewW / 2;
    const ay = anchorY ?? viewH / 2;
    const ratio = nextScale / scale;
    const nextTx = ax - (ax - tx) * ratio;
    const nextTy = ay - (ay - ty) * ratio;
    scale = nextScale;
    const clamped = clampTranslation(nextTx, nextTy, nextScale);
    tx = clamped.x;
    ty = clamped.y;
  }

  // Subscribe to light/dark theme changes.
  $effect(() => {
    return onMermaidThemeChange((next) => {
      theme = next;
    });
  });

  // Track viewport size cleanly via ResizeObserver.
  $effect(() => {
    const el = viewportEl;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        viewW = rect.width;
        viewH = rect.height;
        if (!userInteracted && natW > 0 && natH > 0) {
          applySmartInitialView();
        }
      }
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  });

  // Render Mermaid SVG whenever source or theme changes.
  $effect(() => {
    const src = source;
    const activeTheme = theme;
    const sourceChanged = src !== lastSource;
    lastSource = src;

    const seq = ++renderSeq;
    untrack(() => {
      if (sourceChanged) {
        userInteracted = false;
        clippedOnLoad = false;
      }
      if (!src.trim()) {
        status = 'error';
        errorMsg = 'Empty diagram definition.';
        renderedSvg = '';
        reportMermaidError(viewportEl, errorMsg);
        return;
      }
      status = 'loading';
      errorMsg = '';
    });

    void renderMermaidSvg(src, activeTheme)
      .then((res) => {
        if (seq !== renderSeq) return;
        renderedSvg = res.svg;
        status = 'ready';
      })
      .catch((err: unknown) => {
        if (seq !== renderSeq) return;
        renderedSvg = '';
        status = 'error';
        errorMsg = formatMermaidError(err);
        reportMermaidError(viewportEl, err);
      });
  });

  // Mount SVG into DOM and normalize intrinsic pixel dimensions without Mermaid's max-width clamping.
  $effect(() => {
    const host = svgHostEl;
    const svg = renderedSvg;
    if (!host) return;
    if (!svg) {
      host.innerHTML = '';
      return;
    }

    host.innerHTML = svg;
    const svgEl = host.querySelector('svg');
    if (!svgEl) return;

    let w = 0;
    let h = 0;
    const vb = (svgEl.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/).map(Number.parseFloat);
    if (vb.length === 4 && Number.isFinite(vb[2]) && Number.isFinite(vb[3]) && vb[2] > 0 && vb[3] > 0) {
      w = vb[2];
      h = vb[3];
    } else {
      try {
        const box = svgEl.getBBox();
        if (box.width > 0 && box.height > 0) {
          w = box.width + 16;
          h = box.height + 16;
        }
      } catch {
        // Fallback to attribute dimensions below.
      }
    }

    if (w <= 0 || h <= 0) {
      const attrW = Number.parseFloat(svgEl.getAttribute('width') ?? '');
      const attrH = Number.parseFloat(svgEl.getAttribute('height') ?? '');
      w = Number.isFinite(attrW) && attrW > 0 ? attrW : 640;
      h = Number.isFinite(attrH) && attrH > 0 ? attrH : 360;
    }

    svgEl.setAttribute('width', `${Math.ceil(w)}`);
    svgEl.setAttribute('height', `${Math.ceil(h)}`);
    svgEl.style.width = `${Math.ceil(w)}px`;
    svgEl.style.height = `${Math.ceil(h)}px`;
    svgEl.style.maxWidth = 'none';
    svgEl.style.minWidth = '0';
    svgEl.style.display = 'block';

    untrack(() => {
      natW = Math.ceil(w);
      natH = Math.ceil(h);
      if (!userInteracted) {
        applySmartInitialView();
      }
    });
  });

  // Non-passive wheel listener for smooth pinch/Ctrl+wheel zoom and natural two-finger pan.
  $effect(() => {
    const el = viewportEl;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (status !== 'ready') return;
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault();
        const rect = el.getBoundingClientRect();
        const factor = Math.exp(-e.deltaY * 0.0045);
        zoomBy(factor, e.clientX - rect.left, e.clientY - rect.top);
        return;
      }

      if (!canPan) return;

      const prevTx = tx;
      const prevTy = ty;
      const clamped = clampTranslation(tx - e.deltaX, ty - e.deltaY, scale);
      const movedX = Math.abs(clamped.x - prevTx) > 0.25;
      const movedY = Math.abs(clamped.y - prevTy) > 0.25;

      if (movedX || movedY) {
        e.preventDefault();
        userInteracted = true;
        tx = clamped.x;
        ty = clamped.y;
      }
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  });

  function handlePointerDown(e: PointerEvent) {
    if (e.button !== 0 || status !== 'ready') return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('.mermaid-controls')) return;
    const el = viewportEl;
    if (!el) return;
    dragPointerId = e.pointerId;
    dragStartX = e.clientX;
    dragStartY = e.clientY;
    dragOriginTx = tx;
    dragOriginTy = ty;
    isDragging = true;
    try {
      el.setPointerCapture(e.pointerId);
    } catch {
      // Ignore synthetic events without pointer capture.
    }
  }

  function handlePointerMove(e: PointerEvent) {
    if (!isDragging || e.pointerId !== dragPointerId) return;
    const dx = e.clientX - dragStartX;
    const dy = e.clientY - dragStartY;
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) {
      userInteracted = true;
    }
    const clamped = clampTranslation(dragOriginTx + dx, dragOriginTy + dy, scale);
    tx = clamped.x;
    ty = clamped.y;
  }

  function endDrag(e: PointerEvent) {
    if (!isDragging || e.pointerId !== dragPointerId) return;
    isDragging = false;
    dragPointerId = null;
    try {
      viewportEl?.releasePointerCapture(e.pointerId);
    } catch {
      // Ignore if already released.
    }
  }

  function handleDoubleClick(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (target?.closest('.mermaid-controls') || status !== 'ready') return;
    const rect = viewportEl?.getBoundingClientRect();
    const fit = computeFitScale(viewW, viewH, natW, natH);
    const isNearActual = Math.abs(scale - 1) < 0.06;
    if (isNearActual || fit >= 0.98) {
      zoomToFit();
    } else if (rect) {
      zoomToActual(e.clientX - rect.left, e.clientY - rect.top);
    } else {
      zoomToActual();
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (status !== 'ready') return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === '+' || e.key === '=') {
      e.preventDefault();
      zoomBy(1.2);
    } else if (e.key === '-' || e.key === '_') {
      e.preventDefault();
      zoomBy(1 / 1.2);
    } else if (e.key === '0') {
      e.preventDefault();
      zoomToFit();
    } else if (e.key === '1') {
      e.preventDefault();
      zoomToActual();
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      userInteracted = true;
      const c = clampTranslation(tx + 56, ty, scale);
      tx = c.x;
      ty = c.y;
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      userInteracted = true;
      const c = clampTranslation(tx - 56, ty, scale);
      tx = c.x;
      ty = c.y;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      userInteracted = true;
      const c = clampTranslation(tx, ty + 56, scale);
      tx = c.x;
      ty = c.y;
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      userInteracted = true;
      const c = clampTranslation(tx, ty - 56, scale);
      tx = c.x;
      ty = c.y;
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  bind:this={viewportEl}
  class="mermaid-canvas"
  class:fill-height={fillHeight}
  class:dragging={isDragging}
  class:pannable={status === 'ready'}
  style:height={fillHeight ? undefined : height}
  role="region"
  aria-roledescription="interactive diagram"
  aria-label={`${title} diagram — drag to pan, scroll with Command or Control to zoom`}
  tabindex="0"
  onpointerdown={handlePointerDown}
  onpointermove={handlePointerMove}
  onpointerup={endDrag}
  onpointercancel={endDrag}
  ondblclick={handleDoubleClick}
  onkeydown={handleKeydown}
>
  {#if status === 'loading'}
    <div class="mermaid-state">
      <Spinner size={15} label="Rendering diagram" />
      <span>Rendering diagram…</span>
    </div>
  {:else if status === 'error'}
    <div class="mermaid-error-box" role="alert" data-mermaid-error>
      <p class="mermaid-error-msg">{errorMsg}</p>
      <pre class="mermaid-error-src selectable">{source}</pre>
    </div>
  {/if}

  <div
    bind:this={svgHostEl}
    class="mermaid-svg-layer"
    class:hidden={status !== 'ready'}
    style:transform={`translate3d(${tx}px, ${ty}px, 0) scale(${scale})`}
  ></div>

  {#if status === 'ready' && clippedOnLoad && !userInteracted}
    <div class="mermaid-hint" aria-hidden="true">
      Drag to pan · Fit to overview
    </div>
  {/if}

  {#if status === 'ready'}
    <div class="mermaid-controls" role="toolbar" aria-label="Diagram zoom controls">
      <button
        type="button"
        class="mc-btn"
        title="Zoom out (-)"
        aria-label="Zoom out"
        disabled={scale <= MIN_ZOOM + 0.01}
        onclick={() => zoomBy(1 / 1.22)}
      >
        <Minus size={12} aria-hidden="true" />
      </button>

      <button
        type="button"
        class="mc-btn mc-pct"
        title="Reset to 100% (1)"
        aria-label={`Zoom ${zoomPercent}%, click to reset to 100%`}
        onclick={() => zoomToActual()}
      >
        {zoomPercent}%
      </button>

      <button
        type="button"
        class="mc-btn"
        title="Zoom in (+)"
        aria-label="Zoom in"
        disabled={scale >= MAX_ZOOM - 0.01}
        onclick={() => zoomBy(1.22)}
      >
        <Plus size={12} aria-hidden="true" />
      </button>

      <span class="mc-sep" aria-hidden="true"></span>

      <button
        type="button"
        class="mc-btn mc-fit"
        title="Fit entire diagram (0)"
        aria-label="Fit diagram to view"
        onclick={zoomToFit}
      >
        <Scan size={11} aria-hidden="true" />
        <span>Fit</span>
      </button>

      {#if onExpand}
        <span class="mc-sep" aria-hidden="true"></span>
        <button
          type="button"
          class="mc-btn"
          title="Open full-screen"
          aria-label="Open diagram full-screen"
          onclick={onExpand}
        >
          <Maximize2 size={11} aria-hidden="true" />
        </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .mermaid-canvas {
    position: relative;
    width: 100%;
    min-height: 260px;
    overflow: hidden;
    background-color: var(--bg-surface);
    background-image: radial-gradient(rgba(255, 255, 255, 0.045) 1px, transparent 1px);
    background-size: 20px 20px;
    user-select: none;
    touch-action: none;
    outline: none;
  }

  :global(:root[data-theme='light']) .mermaid-canvas {
    background-color: var(--bg-chat);
    background-image: radial-gradient(rgba(0, 0, 0, 0.06) 1px, transparent 1px);
  }

  .mermaid-canvas.fill-height {
    flex: 1;
    min-height: 360px;
    height: 100%;
  }

  .mermaid-canvas.pannable {
    cursor: grab;
  }

  .mermaid-canvas.dragging {
    cursor: grabbing;
  }

  .mermaid-canvas:focus-visible {
    box-shadow: inset 0 0 0 2px var(--focus-ring);
  }

  .mermaid-svg-layer {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
    will-change: transform;
  }

  .mermaid-svg-layer.hidden {
    visibility: hidden;
    pointer-events: none;
  }

  /* Native SVG typography and stroke polish */
  .mermaid-svg-layer :global(svg) {
    text-rendering: geometricPrecision;
    shape-rendering: geometricPrecision;
  }

  .mermaid-svg-layer :global(.node rect),
  .mermaid-svg-layer :global(.node polygon),
  .mermaid-svg-layer :global(.node circle),
  .mermaid-svg-layer :global(.node path) {
    stroke-width: 1.35px;
  }

  .mermaid-svg-layer :global(.cluster rect) {
    rx: 10px;
    ry: 10px;
    stroke-width: 1.15px;
  }

  .mermaid-svg-layer :global(.cluster-label .nodeLabel),
  .mermaid-svg-layer :global(.cluster-label span),
  .mermaid-svg-layer :global(.cluster-label text) {
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .mermaid-svg-layer :global(.flowchart-link),
  .mermaid-svg-layer :global(.edgePath path.path) {
    stroke-width: 1.5px;
  }

  .mermaid-svg-layer :global(.edgeLabel) {
    font-size: 12px;
  }

  .mermaid-state {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .mermaid-error-box {
    position: absolute;
    inset: 0;
    overflow: auto;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    user-select: text;
    cursor: default;
  }

  .mermaid-error-msg {
    margin: 0;
    padding: 8px 11px;
    border: 1px solid var(--danger-border);
    border-radius: var(--radius-md);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .mermaid-error-src {
    margin: 0;
    padding: 10px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .mermaid-hint {
    position: absolute;
    left: 12px;
    bottom: 12px;
    padding: 4px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--glass-pill-bg);
    backdrop-filter: blur(8px);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    pointer-events: none;
  }

  .mermaid-controls {
    position: absolute;
    right: 12px;
    bottom: 12px;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px 4px;
    border: 1px solid var(--border-medium);
    border-radius: 999px;
    background: var(--glass-pill-bg);
    backdrop-filter: blur(10px);
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.28);
    cursor: default;
  }

  .mc-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .mc-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .mc-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .mc-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .mc-pct {
    min-width: 42px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    color: var(--text-primary);
  }

  .mc-fit {
    padding: 0 8px;
  }

  .mc-sep {
    width: 1px;
    height: 12px;
    margin: 0 2px;
    background: var(--border-subtle);
  }
</style>
