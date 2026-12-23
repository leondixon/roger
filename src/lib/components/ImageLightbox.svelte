<script lang="ts">
  import {
    X,
    ZoomIn,
    ZoomOut,
    Download,
    ChevronLeft,
    ChevronRight,
    RotateCcw,
    Copy,
    Maximize,
    Scan
  } from 'lucide-svelte';
  import { untrack } from 'svelte';
  import { resolveAttachmentUrl } from '../api';
  import { focusTrap } from '../focusTrap';
  import { registerEscapeLayer } from '../escapeStack';
  import { store } from '../stores/app.svelte';
  import type { Attachment, BrowserScreenshot } from '../types';

  let zoom = $state(1);

  let stageEl = $state<HTMLDivElement | null>(null);
  let imgEl = $state<HTMLImageElement | null>(null);
  let naturalWidth = $state(0);
  let naturalHeight = $state(0);
  let fitScale = $state(1);
  let panning = $state<{ pointerId: number; x: number; y: number; left: number; top: number } | null>(
    null
  );

  function screenshotToAttachment(shot: BrowserScreenshot): Attachment {
    return {
      id: shot.id,
      filename: shot.filename,
      original_name: shot.title || shot.filename,
      mime: 'image/png',
      size: 0,
      url: shot.url,
      is_image: true,
      created_at: shot.created_at
    };
  }

  const galleryImages = $derived.by((): Attachment[] => {
    const current = store.lightboxAttachment;
    if (!current) return [];

    if (store.lightboxGallery && store.lightboxGallery.some((a) => a.id === current.id)) {
      return store.lightboxGallery;
    }

    const fromRoger = store.messages.flatMap((m) => m.attachments.filter((a) => a.is_image));
    if (fromRoger.some((a) => a.id === current.id)) return fromRoger;

    return [current];
  });

  const currentIndex = $derived.by(() => {
    const current = store.lightboxAttachment;
    if (!current) return -1;
    return galleryImages.findIndex((a) => a.id === current.id);
  });

  const hasMultiple = $derived(galleryImages.length > 1);

  // Reset zoom whenever the image changes. Effects run after render, so a cached image may
  // already be complete (its load event fired or never will): read its size directly then.
  $effect(() => {
    void store.lightboxAttachment?.id;
    const img = imgEl;
    untrack(() => {
      zoom = 1;
      panning = null;
      if (img?.complete && img.naturalWidth > 0) {
        naturalWidth = img.naturalWidth;
        naturalHeight = img.naturalHeight;
        computeFitScale();
      } else {
        naturalWidth = 0;
        naturalHeight = 0;
      }
    });
  });

  const MIN_ZOOM = 0.5;
  const MAX_ZOOM = 3;

  const isMac =
    typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const modKey = isMac ? '⌘' : 'Ctrl+';
  const canCopyImage = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.copyImageFromUrl);
  let saving = $state(false);
  let copying = $state(false);

  /** Zoom (relative to fit) that renders the image at 1:1 device-independent pixels. */
  const actualZoom = $derived(fitScale > 0 ? 1 / fitScale : 1);
  const maxZoom = $derived(Math.max(MAX_ZOOM, actualZoom));
  const isActualSize = $derived(naturalWidth > 0 && Math.abs(zoom - actualZoom) < 0.005);
  const actualPercent = $derived(Math.round(zoom * fitScale * 100));

  $effect(() => {
    if (!store.lightboxAttachment) return;
    return untrack(() => registerEscapeLayer('image-lightbox', close));
  });

  // Zoom is relative to the fit-to-stage size; the image is sized by layout (not transform)
  // so zooming past the stage grows the scroll area and every edge stays reachable.
  const displayWidth = $derived(naturalWidth > 0 ? Math.round(naturalWidth * fitScale * zoom) : 0);
  const displayHeight = $derived(naturalHeight > 0 ? Math.round(naturalHeight * fitScale * zoom) : 0);
  const canPan = $derived.by(() => {
    if (!stageEl || displayWidth === 0) return false;
    return displayWidth > stageEl.clientWidth || displayHeight > stageEl.clientHeight;
  });

  function computeFitScale() {
    if (naturalWidth === 0 || naturalHeight === 0) return;
    const maxW = window.innerWidth * 0.82;
    const maxH = window.innerHeight * 0.74;
    fitScale = Math.min(1, maxW / naturalWidth, maxH / naturalHeight);
  }

  function handleImageLoad(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    naturalWidth = img.naturalWidth;
    naturalHeight = img.naturalHeight;
    computeFitScale();
  }

  function setZoom(next: number, anchor?: { clientX: number; clientY: number }) {
    const clamped = Math.min(maxZoom, Math.max(MIN_ZOOM, Math.round(next * 100) / 100));
    if (clamped === zoom) return;
    const el = stageEl;
    if (!el) {
      zoom = clamped;
      return;
    }
    const rect = el.getBoundingClientRect();
    const ax = anchor ? anchor.clientX - rect.left : el.clientWidth / 2;
    const ay = anchor ? anchor.clientY - rect.top : el.clientHeight / 2;
    const ratio = clamped / zoom;
    const targetLeft = (el.scrollLeft + ax) * ratio - ax;
    const targetTop = (el.scrollTop + ay) * ratio - ay;
    zoom = clamped;
    requestAnimationFrame(() => {
      el.scrollLeft = targetLeft;
      el.scrollTop = targetTop;
    });
  }

  function handleWheel(e: WheelEvent) {
    if (!(e.metaKey || e.ctrlKey)) return;
    e.preventDefault();
    const factor = Math.exp(-e.deltaY * 0.0025);
    setZoom(zoom * factor, e);
  }

  function handlePointerDown(e: PointerEvent) {
    if (!canPan || !stageEl || e.button !== 0) return;
    e.preventDefault();
    stageEl.setPointerCapture(e.pointerId);
    panning = {
      pointerId: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      left: stageEl.scrollLeft,
      top: stageEl.scrollTop
    };
  }

  function handlePointerMove(e: PointerEvent) {
    if (!panning || !stageEl || e.pointerId !== panning.pointerId) return;
    stageEl.scrollLeft = panning.left - (e.clientX - panning.x);
    stageEl.scrollTop = panning.top - (e.clientY - panning.y);
  }

  function endPan(e: PointerEvent) {
    if (!panning || e.pointerId !== panning.pointerId) return;
    stageEl?.releasePointerCapture(e.pointerId);
    panning = null;
  }

  function close() {
    store.closeLightbox();
  }

  function zoomIn() {
    setZoom(zoom + 0.25);
  }

  function zoomOut() {
    setZoom(zoom - 0.25);
  }

  function resetZoom() {
    zoom = 1;
  }

  function toggleActualSize() {
    if (naturalWidth === 0) return;
    if (isActualSize) resetZoom();
    else setZoom(actualZoom);
  }

  async function downloadImage(att: Attachment) {
    const url = resolveAttachmentUrl(att.url);
    const api = window.rogerDesktop;
    if (!api?.saveAttachment) {
      // Browser dev: in-page download without target=_blank so the tokenised URL never opens a tab.
      const a = document.createElement('a');
      a.href = url;
      a.download = att.original_name;
      document.body.appendChild(a);
      a.click();
      a.remove();
      return;
    }
    if (saving) return;
    saving = true;
    try {
      const res = await api.saveAttachment({ url, filename: att.original_name });
      if (res.saved && res.path) {
        const path = res.path;
        const showItem = api.showItemInFolder;
        store.showToast(`Saved ${att.original_name}`, {
          variant: 'success',
          ...(showItem
            ? {
                actionLabel: api.platform === 'darwin' ? 'Show in Finder' : 'Show in folder',
                onAction: () => void showItem(path)
              }
            : {})
        });
      } else if (res.error) {
        store.showToast(`Couldn't save image: ${res.error}`, { variant: 'error' });
      }
    } catch (e: any) {
      store.showToast(`Couldn't save image: ${e?.message || 'unknown error'}`, { variant: 'error' });
    } finally {
      saving = false;
    }
  }

  async function copyImage(att: Attachment) {
    const copy = window.rogerDesktop?.copyImageFromUrl;
    if (!copy || copying) return;
    copying = true;
    try {
      const res = await copy(resolveAttachmentUrl(att.url));
      if (res.copied) store.showToast('Image copied to clipboard', { variant: 'success' });
      else store.showToast(`Couldn't copy image${res.error ? `: ${res.error}` : ''}`, { variant: 'error' });
    } catch (e: any) {
      store.showToast(`Couldn't copy image: ${e?.message || 'unknown error'}`, { variant: 'error' });
    } finally {
      copying = false;
    }
  }

  function goPrev() {
    if (!hasMultiple || currentIndex < 0) return;
    const prevIdx = (currentIndex - 1 + galleryImages.length) % galleryImages.length;
    store.lightboxAttachment = galleryImages[prevIdx];
  }

  function goNext() {
    if (!hasMultiple || currentIndex < 0) return;
    const nextIdx = (currentIndex + 1) % galleryImages.length;
    store.lightboxAttachment = galleryImages[nextIdx];
  }

  function handleKeydown(e: KeyboardEvent) {
    const att = store.lightboxAttachment;
    if (!att) return;
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c') {
      const selection = window.getSelection()?.toString() ?? '';
      if (!canCopyImage || selection) return;
      e.preventDefault();
      void copyImage(att);
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'ArrowLeft') {
      e.preventDefault();
      goPrev();
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      goNext();
    } else if (e.key === '+' || e.key === '=') {
      e.preventDefault();
      zoomIn();
    } else if (e.key === '-') {
      e.preventDefault();
      zoomOut();
    } else if (e.key === '0') {
      e.preventDefault();
      resetZoom();
    } else if (e.key === '1') {
      e.preventDefault();
      toggleActualSize();
    }
  }
  let pointerDownInside = false;

  function handleBackdropPointerDown(e: PointerEvent) {
    pointerDownInside = e.target !== e.currentTarget;
  }

  function handleBackdropClick(e: MouseEvent) {
    const wasInside = pointerDownInside;
    pointerDownInside = false;
    if (e.target === e.currentTarget && !wasInside) {
      close();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} onresize={computeFitScale} />

{#if store.lightboxAttachment}
  {@const att = store.lightboxAttachment}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    use:focusTrap
    class="lb-backdrop"
    role="dialog"
    aria-modal="true"
    aria-label="Image preview"
    tabindex="-1"
    onpointerdown={handleBackdropPointerDown}
    onclick={handleBackdropClick}
  >
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div class="lb-toolbar" role="group" aria-label="Image controls" onclick={(e) => e.stopPropagation()}>
      <button
        type="button"
        class="lb-tool-btn"
        onclick={zoomOut}
        disabled={zoom <= MIN_ZOOM}
        title="Zoom out (-)"
        aria-label="Zoom out"
      >
        <ZoomOut size={16} />
      </button>
      <span class="lb-zoom-label" aria-live="polite" aria-atomic="true">
        <span class="sr-only">Zoom </span>{naturalWidth > 0 ? actualPercent : Math.round(zoom * 100)}%
      </span>
      <button
        type="button"
        class="lb-tool-btn"
        onclick={zoomIn}
        disabled={zoom >= maxZoom}
        title="Zoom in (+)"
        aria-label="Zoom in"
      >
        <ZoomIn size={16} />
      </button>
      {#if zoom !== 1}
        <button
          type="button"
          class="lb-tool-btn"
          onclick={resetZoom}
          title="Reset zoom (0)"
          aria-label="Reset zoom"
        >
          <RotateCcw size={15} />
        </button>
      {/if}
      <div class="lb-divider" aria-hidden="true"></div>
      <button
        type="button"
        class="lb-tool-btn lb-size-btn"
        onclick={() => (isActualSize ? resetZoom() : toggleActualSize())}
        disabled={naturalWidth === 0}
        aria-pressed={isActualSize}
        title={isActualSize ? 'Fit to window (0)' : 'Actual size, 100% (1)'}
        aria-label={isActualSize ? 'Fit to window' : 'Show actual size (100%)'}
      >
        {#if isActualSize}
          <Maximize size={15} aria-hidden="true" />
          <span>Fit</span>
        {:else}
          <Scan size={15} aria-hidden="true" />
          <span>100%</span>
        {/if}
      </button>
      <div class="lb-divider" aria-hidden="true"></div>
      {#if canCopyImage}
        <button
          type="button"
          class="lb-tool-btn"
          onclick={() => void copyImage(att)}
          disabled={copying}
          title={`Copy image (${modKey}C)`}
          aria-label="Copy image"
          aria-keyshortcuts={isMac ? 'Meta+C' : 'Control+C'}
        >
          <Copy size={15} aria-hidden="true" />
        </button>
      {/if}
      <button
        type="button"
        class="lb-tool-btn"
        onclick={() => void downloadImage(att)}
        disabled={saving}
        title="Download image"
        aria-label="Download image"
      >
        <Download size={16} aria-hidden="true" />
      </button>
    </div>

    <button
      type="button"
      class="lb-close"
      onclick={(e) => {
        e.stopPropagation();
        close();
      }}
      title="Close (Esc)"
      aria-label="Close image preview"
    >
      <X size={18} />
    </button>

    {#if hasMultiple}
      <button
        type="button"
        class="lb-nav lb-prev"
        onclick={(e) => {
          e.stopPropagation();
          goPrev();
        }}
        title="Previous image (Left arrow)"
        aria-label="Previous image"
      >
        <ChevronLeft size={22} />
      </button>
      <button
        type="button"
        class="lb-nav lb-next"
        onclick={(e) => {
          e.stopPropagation();
          goNext();
        }}
        title="Next image (Right arrow)"
        aria-label="Next image"
      >
        <ChevronRight size={22} />
      </button>
    {/if}

    <div class="lb-content" onclick={(e) => e.stopPropagation()}>
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        bind:this={stageEl}
        class="lb-stage"
        class:can-pan={canPan}
        class:panning={panning !== null}
        title={canPan ? 'Drag to pan · ⌘+scroll to zoom' : '⌘+scroll to zoom'}
        onwheel={handleWheel}
        onpointerdown={handlePointerDown}
        onpointermove={handlePointerMove}
        onpointerup={endPan}
        onpointercancel={endPan}
      >
        <img
          bind:this={imgEl}
          src={resolveAttachmentUrl(att.url)}
          alt={att.original_name}
          draggable="false"
          onload={handleImageLoad}
          style:width={displayWidth > 0 ? `${displayWidth}px` : undefined}
          style:height={displayHeight > 0 ? `${displayHeight}px` : undefined}
          class:sized={displayWidth > 0}
        />
      </div>
      <div class="lb-caption">
        <span>{att.original_name}</span>
        {#if hasMultiple && currentIndex >= 0}
          <span class="lb-counter">{currentIndex + 1} / {galleryImages.length}</span>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .lb-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.86);
    backdrop-filter: blur(10px);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: var(--z-modal);
    -webkit-app-region: no-drag;
  }

  .lb-toolbar {
    position: absolute;
    top: 18px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 5px 8px;
    border-radius: 999px;
    background: rgba(30, 30, 34, 0.92);
    z-index: calc(var(--z-modal) + 10);
    -webkit-app-region: no-drag;
  }

  .lb-tool-btn {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    color: #e4e4e7;
    display: flex;
    align-items: center;
    justify-content: center;
    text-decoration: none;
    transition: background var(--motion-fast) ease, color var(--motion-fast) ease;
  }

  .lb-tool-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.12);
    color: #ffffff;
  }

  .lb-size-btn {
    width: auto;
    min-width: 30px;
    padding: 0 9px;
    gap: 5px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .lb-tool-btn[aria-pressed='true'] {
    background: rgba(255, 255, 255, 0.14);
  }

  .lb-tool-btn:focus-visible,
  .lb-close:focus-visible,
  .lb-nav:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .lb-tool-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .lb-zoom-label {
    min-width: 44px;
    text-align: center;
    font-size: 12px;
    font-weight: 500;
    color: #d4d4d8;
    font-variant-numeric: tabular-nums;
  }

  .lb-divider {
    width: 1px;
    height: 16px;
    background: rgba(255, 255, 255, 0.14);
    margin: 0 3px;
  }

  .lb-close {
    position: absolute;
    top: 18px;
    right: 18px;
    width: 36px;
    height: 36px;
    border-radius: 50%;
    background: #252528;
    color: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: calc(var(--z-modal) + 10);
    cursor: pointer;
    -webkit-app-region: no-drag;
    transition: background var(--motion-fast) ease;
  }

  .lb-close:hover {
    background: #35353a;
  }

  .lb-nav {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    width: 42px;
    height: 42px;
    border-radius: 50%;
    background: rgba(32, 32, 36, 0.88);
    color: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: calc(var(--z-modal) + 10);
    cursor: pointer;
    -webkit-app-region: no-drag;
    transition: background var(--motion-fast) ease;
  }

  .lb-nav:hover {
    background: rgba(52, 52, 58, 0.96);
  }

  .lb-prev {
    left: 20px;
  }

  .lb-next {
    right: 20px;
  }

  .lb-content {
    max-width: 86vw;
    max-height: 86vh;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
  }

  .lb-stage {
    max-width: 84vw;
    max-height: 76vh;
    overflow: auto;
    display: grid;
    place-items: safe center;
    border-radius: 14px;
    overscroll-behavior: contain;
  }

  .lb-stage.can-pan {
    cursor: grab;
  }

  .lb-stage.panning {
    cursor: grabbing;
    user-select: none;
  }

  .lb-stage img {
    max-width: 82vw;
    max-height: 74vh;
    border-radius: 14px;
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.6);
    -webkit-user-drag: none;
  }

  /* Once natural size is known, layout size drives zoom; drop the fit caps so it can grow. */
  .lb-stage img.sized {
    max-width: none;
    max-height: none;
  }

  .lb-caption {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
    color: #d4d4d8;
  }

  .lb-counter {
    font-size: 12px;
    color: #a1a1aa;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.08);
  }
</style>
