<script lang="ts">
  import {
    AlertTriangle,
    ArrowDown,
    ArrowUp,
    ArrowUpDown,
    Copy,
    Database,
    Download,
    ExternalLink,
    FileArchive,
    FileQuestion,
    FileText,
    Film,
    FolderOpen,
    Maximize2,
    Music,
    RotateCcw,
    RotateCw,
    Search,
    Type,
    ZoomIn,
    ZoomOut
  } from 'lucide-svelte';
  import { untrack } from 'svelte';
  import { resolveAttachmentUrl, resolveHtmlPreviewUrl } from '../api';
  import {
    formatFileSize,
    formatMediaDuration,
    parseCsvTable,
    parseJsonForViewer
  } from '../fileViewer';
  import { highlightDiffLine } from '../highlight';
  import { store } from '../stores/app.svelte';
  import type { FileViewerContent } from '../types';

  interface Props {
    file: FileViewerContent;
    onDownload: () => void;
    onShowInFolder: () => void;
    onOpenInApp: () => void;
    onCopyText: (text: string, label?: string) => void;
  }

  let { file, onDownload, onShowInFolder, onOpenInApp, onCopyText }: Props = $props();

  const uid = Math.random().toString(36).slice(2, 9);
  const rawUrl = $derived(resolveAttachmentUrl(file.raw_url));
  let htmlReloadKey = $state(0);
  const htmlPreviewUrl = $derived(
    resolveHtmlPreviewUrl(
      file.raw_url,
      htmlReloadKey > 0
        ? `${file.content_hash ?? ''}-${htmlReloadKey}`
        : (file.content_hash ?? undefined)
    )
  );
  const isMac =
    typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  const canShowInFolder = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.showItemInFolder);
  const canOpenInApp = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.openPath);
  const canCopyImage = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.copyImageFromUrl);

  // --- Image / SVG state ---
  type Backdrop = 'checker' | 'dark' | 'light';
  let imgZoom = $state(1);
  let imgFitMode = $state(true);
  let imgBackdrop = $state<Backdrop>('checker');
  let imgWidth = $state(0);
  let imgHeight = $state(0);
  let imgError = $state(false);
  let copyingImage = $state(false);
  let imgStageEl = $state<HTMLDivElement | null>(null);
  let panning = $state<{ pointerId: number; x: number; y: number; left: number; top: number } | null>(
    null
  );

  // --- Video / Audio state ---
  let mediaDuration = $state<number | null>(null);
  let videoDims = $state<{ w: number; h: number } | null>(null);
  let mediaError = $state(false);

  // --- CSV state ---
  let csvQuery = $state('');
  let csvSortCol = $state<number | null>(null);
  let csvSortDir = $state<'asc' | 'desc'>('asc');

  // --- Font state ---
  let fontLoadedFamily = $state<string | null>(null);
  let fontLoadError = $state<string | null>(null);
  let fontSample = $state('The quick brown fox jumps over the lazy dog 0123456789');

  // Reset per-file viewer state when switching files
  $effect(() => {
    void file.path;
    void file.content_hash;
    untrack(() => {
      imgZoom = 1;
      imgFitMode = true;
      imgWidth = 0;
      imgHeight = 0;
      imgError = false;
      panning = null;
      mediaDuration = null;
      videoDims = null;
      mediaError = false;
      csvQuery = '';
      csvSortCol = null;
      csvSortDir = 'asc';
      fontLoadedFamily = null;
      fontLoadError = null;
      htmlReloadKey = 0;
    });
  });

  // Load FontFace when viewing font files
  $effect(() => {
    if (file.viewer_kind !== 'font') return;
    if (typeof FontFace === 'undefined' || typeof document === 'undefined') return;
    const family = `RogerPreviewFont_${uid}_${Math.random().toString(36).slice(2, 7)}`;
    const url = rawUrl;
    let cancelled = false;
    let face: FontFace | null = null;
    fontLoadedFamily = null;
    fontLoadError = null;

    try {
      face = new FontFace(family, `url("${url}")`);
      face
        .load()
        .then((loaded) => {
          if (cancelled) return;
          document.fonts.add(loaded);
          fontLoadedFamily = family;
        })
        .catch((err: unknown) => {
          if (cancelled) return;
          fontLoadError = err instanceof Error ? err.message : 'Unable to load font preview';
        });
    } catch (err: unknown) {
      fontLoadError = err instanceof Error ? err.message : 'Unable to load font preview';
    }

    return () => {
      cancelled = true;
      if (face) {
        try {
          document.fonts.delete(face);
        } catch {
          // ignore
        }
      }
    };
  });

  // --- Image helpers ---
  function handleImageLoad(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    imgWidth = img.naturalWidth;
    imgHeight = img.naturalHeight;
    imgError = false;
  }

  function zoomIn() {
    imgFitMode = false;
    imgZoom = Math.min(8, Math.round((imgZoom + 0.25) * 100) / 100);
  }

  function zoomOut() {
    imgFitMode = false;
    imgZoom = Math.max(0.25, Math.round((imgZoom - 0.25) * 100) / 100);
  }

  function setActualSize() {
    imgFitMode = false;
    imgZoom = 1;
  }

  function setFitSize() {
    imgFitMode = true;
    imgZoom = 1;
  }

  function handleImgWheel(e: WheelEvent) {
    if (!(e.metaKey || e.ctrlKey)) return;
    e.preventDefault();
    imgFitMode = false;
    const factor = Math.exp(-e.deltaY * 0.0025);
    imgZoom = Math.min(8, Math.max(0.25, Math.round(imgZoom * factor * 100) / 100));
  }

  function handleImgPointerDown(e: PointerEvent) {
    if (imgFitMode || !imgStageEl || e.button !== 0) return;
    if (
      imgStageEl.scrollWidth <= imgStageEl.clientWidth &&
      imgStageEl.scrollHeight <= imgStageEl.clientHeight
    ) {
      return;
    }
    e.preventDefault();
    imgStageEl.setPointerCapture(e.pointerId);
    panning = {
      pointerId: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      left: imgStageEl.scrollLeft,
      top: imgStageEl.scrollTop
    };
  }

  function handleImgPointerMove(e: PointerEvent) {
    if (!panning || !imgStageEl || e.pointerId !== panning.pointerId) return;
    imgStageEl.scrollLeft = panning.left - (e.clientX - panning.x);
    imgStageEl.scrollTop = panning.top - (e.clientY - panning.y);
  }

  function endImgPan(e: PointerEvent) {
    if (!panning || e.pointerId !== panning.pointerId) return;
    imgStageEl?.releasePointerCapture(e.pointerId);
    panning = null;
  }

  function openInLightbox() {
    store.lightboxAttachment = {
      id: `file-viewer:${file.path}`,
      filename: file.name,
      original_name: file.name,
      mime: file.mime,
      size: file.byte_size,
      url: file.raw_url,
      is_image: true,
      created_at: file.modified_at ?? new Date().toISOString()
    };
  }

  async function copyImage() {
    const copyFn = window.rogerDesktop?.copyImageFromUrl;
    if (!copyFn || copyingImage) return;
    copyingImage = true;
    try {
      const res = await copyFn(rawUrl);
      if (res.copied) store.showToast('Image copied', { variant: 'success' });
      else store.showToast(res.error || "Couldn't copy image", { variant: 'error' });
    } catch (e: any) {
      store.showToast(e?.message || "Couldn't copy image", { variant: 'error' });
    } finally {
      copyingImage = false;
    }
  }

  // --- CSV derived ---
  const csvData = $derived.by(() => {
    if (file.viewer_kind !== 'csv') return null;
    const delimiter: ',' | '\t' = file.extension?.toLowerCase() === 'tsv' ? '\t' : ',';
    return parseCsvTable(file.content ?? '', delimiter);
  });

  const csvFilteredRows = $derived.by(() => {
    if (!csvData) return [];
    const q = csvQuery.trim().toLowerCase();
    let rows = csvData.rows.map((cells, idx) => ({ rowNum: idx + 1, cells }));
    if (q) {
      rows = rows.filter((r) => r.cells.some((c) => c.toLowerCase().includes(q)));
    }
    if (csvSortCol !== null) {
      const col = csvSortCol;
      const dir = csvSortDir === 'asc' ? 1 : -1;
      rows = [...rows].sort((a, b) => {
        const av = (a.cells[col] ?? '').trim();
        const bv = (b.cells[col] ?? '').trim();
        const an = Number(av);
        const bn = Number(bv);
        if (av !== '' && bv !== '' && Number.isFinite(an) && Number.isFinite(bn)) {
          return (an - bn) * dir;
        }
        return av.localeCompare(bv, undefined, { numeric: true, sensitivity: 'base' }) * dir;
      });
    }
    return rows;
  });

  function toggleCsvSort(colIdx: number) {
    if (csvSortCol === colIdx) {
      if (csvSortDir === 'asc') csvSortDir = 'desc';
      else csvSortCol = null;
    } else {
      csvSortCol = colIdx;
      csvSortDir = 'asc';
    }
  }

  // --- JSON derived ---
  const jsonParsed = $derived.by(() => {
    if (file.viewer_kind !== 'json') return null;
    return parseJsonForViewer(file.content ?? '', file.extension);
  });

  const jsonFormattedLines = $derived.by(() => {
    if (!jsonParsed || jsonParsed.mode !== 'json') return [];
    return jsonParsed.formatted.split('\n').map((line) => highlightDiffLine(line, 'json'));
  });

  // --- Binary category icon helper ---
  const binaryCategory = $derived.by((): 'archive' | 'database' | 'doc' | 'other' => {
    const ext = (file.extension ?? '').toLowerCase();
    if (['zip', 'gz', 'tgz', 'tar', '7z', 'rar'].includes(ext)) return 'archive';
    if (['db', 'sqlite', 'sqlite3'].includes(ext)) return 'database';
    if (['doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx'].includes(ext)) return 'doc';
    return 'other';
  });
</script>

{#if file.viewer_kind === 'image' || file.viewer_kind === 'svg'}
  <div class="media-shell">
    <div class="media-bar" role="toolbar" aria-label="Image controls">
      <div class="bar-group" role="group" aria-label="Zoom">
        <button type="button" class="m-btn" onclick={zoomOut} aria-label="Zoom out" title="Zoom out">
          <ZoomOut size={13} aria-hidden="true" />
        </button>
        <span class="zoom-readout" aria-live="polite">
          {imgFitMode ? 'Fit' : `${Math.round(imgZoom * 100)}%`}
        </span>
        <button type="button" class="m-btn" onclick={zoomIn} aria-label="Zoom in" title="Zoom in">
          <ZoomIn size={13} aria-hidden="true" />
        </button>
        <button
          type="button"
          class="m-btn text"
          class:active={imgFitMode}
          aria-pressed={imgFitMode}
          onclick={setFitSize}
          title="Fit image to panel"
        >
          Fit
        </button>
        <button
          type="button"
          class="m-btn text"
          class:active={!imgFitMode && imgZoom === 1}
          aria-pressed={!imgFitMode && imgZoom === 1}
          onclick={setActualSize}
          title="Actual pixel size (100%)"
        >
          100%
        </button>
      </div>

      <div class="bar-group" role="group" aria-label="Canvas background">
        <button
          type="button"
          class="m-btn text"
          class:active={imgBackdrop === 'checker'}
          aria-pressed={imgBackdrop === 'checker'}
          onclick={() => (imgBackdrop = 'checker')}
          title="Checkerboard background"
        >
          Grid
        </button>
        <button
          type="button"
          class="m-btn text"
          class:active={imgBackdrop === 'dark'}
          aria-pressed={imgBackdrop === 'dark'}
          onclick={() => (imgBackdrop = 'dark')}
          title="Dark background"
        >
          Dark
        </button>
        <button
          type="button"
          class="m-btn text"
          class:active={imgBackdrop === 'light'}
          aria-pressed={imgBackdrop === 'light'}
          onclick={() => (imgBackdrop = 'light')}
          title="Light background"
        >
          Light
        </button>
      </div>

      <span class="bar-spacer"></span>

      {#if imgWidth > 0 && imgHeight > 0}
        <span class="meta-chip">{imgWidth} × {imgHeight}</span>
      {/if}

      {#if canCopyImage && file.viewer_kind === 'image'}
        <button
          type="button"
          class="m-btn"
          disabled={copyingImage}
          onclick={() => void copyImage()}
          aria-label="Copy image"
          title="Copy image"
        >
          <Copy size={13} aria-hidden="true" />
        </button>
      {/if}
      <button
        type="button"
        class="m-btn"
        onclick={openInLightbox}
        aria-label="Open image fullscreen"
        title="Fullscreen lightbox"
      >
        <Maximize2 size={13} aria-hidden="true" />
      </button>
    </div>

    {#if imgError}
      <div class="fallback-card" role="alert">
        <AlertTriangle size={20} aria-hidden="true" />
        <p class="fallback-title">Couldn't render this image in the browser</p>
        <p class="fallback-desc">
          The format (<code>{file.mime}</code>) may not be natively decoded by Chromium.
        </p>
        <div class="fallback-actions">
          {#if canOpenInApp}
            <button type="button" class="btn btn-primary btn-sm" onclick={onOpenInApp}>
              <ExternalLink size={12} aria-hidden="true" /> Open in default app
            </button>
          {/if}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onDownload}>
            <Download size={12} aria-hidden="true" /> Download
          </button>
        </div>
      </div>
    {:else}
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div
        bind:this={imgStageEl}
        class="img-stage backdrop-{imgBackdrop}"
        class:fit={imgFitMode}
        class:panning={panning !== null}
        role="region"
        aria-label={`Image preview of ${file.name}`}
        onwheel={handleImgWheel}
        onpointerdown={handleImgPointerDown}
        onpointermove={handleImgPointerMove}
        onpointerup={endImgPan}
        onpointercancel={endImgPan}
      >
        <img
          src={rawUrl}
          alt={file.name}
          class="preview-img"
          style:width={!imgFitMode && imgWidth > 0 ? `${Math.round(imgWidth * imgZoom)}px` : undefined}
          style:height={!imgFitMode && imgHeight > 0 ? `${Math.round(imgHeight * imgZoom)}px` : undefined}
          onload={handleImageLoad}
          onerror={() => (imgError = true)}
          draggable="false"
        />
      </div>
    {/if}
  </div>
{:else if file.viewer_kind === 'html'}
  <div class="frame-shell">
    <div class="frame-notice">
      <span class="frame-notice-text">Interactive HTML preview · isolated sandbox</span>
      <div class="frame-notice-actions">
        <button
          type="button"
          class="frame-action-btn"
          onclick={() => (htmlReloadKey += 1)}
          title="Reload HTML preview"
        >
          <RotateCw size={11} aria-hidden="true" /> Reload
        </button>
        {#if canOpenInApp}
          <button
            type="button"
            class="frame-action-btn"
            onclick={onOpenInApp}
            title="Open in system browser"
          >
            <ExternalLink size={11} aria-hidden="true" /> External
          </button>
        {/if}
      </div>
    </div>
    <iframe
      class="sandbox-frame"
      sandbox="allow-scripts allow-forms allow-popups allow-modals allow-same-origin"
      src={htmlPreviewUrl}
      title={`HTML preview of ${file.name}`}
    ></iframe>
  </div>
{:else if file.viewer_kind === 'pdf'}
  <div class="frame-shell">
    <iframe
      class="pdf-frame"
      src={rawUrl}
      title={`PDF preview of ${file.name}`}
    ></iframe>
  </div>
{:else if file.viewer_kind === 'video'}
  <div class="media-shell">
    {#if mediaError}
      <div class="fallback-card" role="alert">
        <Film size={22} aria-hidden="true" />
        <p class="fallback-title">Video codec not supported inline</p>
        <p class="fallback-desc">
          <code>{file.name}</code> ({file.mime}) can't be played directly in this viewer.
        </p>
        <div class="fallback-actions">
          {#if canOpenInApp}
            <button type="button" class="btn btn-primary btn-sm" onclick={onOpenInApp}>
              <ExternalLink size={12} aria-hidden="true" /> Open in default player
            </button>
          {/if}
          {#if canShowInFolder}
            <button type="button" class="btn btn-secondary btn-sm" onclick={onShowInFolder}>
              <FolderOpen size={12} aria-hidden="true" /> {isMac ? 'Show in Finder' : 'Show in folder'}
            </button>
          {/if}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onDownload}>
            <Download size={12} aria-hidden="true" /> Download
          </button>
        </div>
      </div>
    {:else}
      <div class="video-stage">
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          class="video-player"
          controls
          preload="metadata"
          src={rawUrl}
          aria-label={`Video player for ${file.name}`}
          onloadedmetadata={(e) => {
            const v = e.currentTarget as HTMLVideoElement;
            if (Number.isFinite(v.duration)) mediaDuration = v.duration;
            if (v.videoWidth > 0 && v.videoHeight > 0) {
              videoDims = { w: v.videoWidth, h: v.videoHeight };
            }
          }}
          onerror={() => (mediaError = true)}
        ></video>
        <div class="media-meta-row">
          {#if videoDims}
            <span class="meta-chip">{videoDims.w} × {videoDims.h}</span>
          {/if}
          {#if mediaDuration !== null}
            <span class="meta-chip">{formatMediaDuration(mediaDuration)}</span>
          {/if}
          <span class="meta-chip">{file.mime}</span>
          <span class="meta-chip">{formatFileSize(file.byte_size)}</span>
        </div>
      </div>
    {/if}
  </div>
{:else if file.viewer_kind === 'audio'}
  <div class="audio-stage">
    <div class="audio-card">
      <div class="audio-icon" aria-hidden="true">
        <Music size={26} />
      </div>
      <p class="audio-title selectable">{file.name}</p>
      <div class="media-meta-row">
        {#if mediaDuration !== null}
          <span class="meta-chip">{formatMediaDuration(mediaDuration)}</span>
        {/if}
        <span class="meta-chip">{file.mime}</span>
        <span class="meta-chip">{formatFileSize(file.byte_size)}</span>
      </div>
      {#if mediaError}
        <p class="fallback-desc" role="alert">
          Audio format could not be decoded inline. Open in your default player instead.
        </p>
        <div class="fallback-actions">
          {#if canOpenInApp}
            <button type="button" class="btn btn-primary btn-sm" onclick={onOpenInApp}>
              <ExternalLink size={12} aria-hidden="true" /> Open in default player
            </button>
          {/if}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onDownload}>
            <Download size={12} aria-hidden="true" /> Download
          </button>
        </div>
      {:else}
        <audio
          class="audio-player"
          controls
          preload="metadata"
          src={rawUrl}
          aria-label={`Audio player for ${file.name}`}
          onloadedmetadata={(e) => {
            const a = e.currentTarget as HTMLAudioElement;
            if (Number.isFinite(a.duration)) mediaDuration = a.duration;
          }}
          onerror={() => (mediaError = true)}
        ></audio>
      {/if}
    </div>
  </div>
{:else if file.viewer_kind === 'csv' && csvData}
  <div class="csv-shell">
    <div class="csv-bar">
      <div class="csv-search-wrap">
        <Search size={12} class="csv-search-ico" aria-hidden="true" />
        <label for={`csv-filter-${uid}`} class="sr-only">Filter table rows</label>
        <input
          id={`csv-filter-${uid}`}
          type="search"
          class="csv-search"
          placeholder="Filter rows…"
          bind:value={csvQuery}
        />
      </div>
      <span class="meta-chip">
        {csvFilteredRows.length}
        {#if csvQuery.trim()}of {csvData.rows.length}{/if}
        {csvData.totalRows === 1 ? 'row' : 'rows'} · {csvData.columnCount} cols
      </span>
      {#if csvSortCol !== null}
        <button
          type="button"
          class="m-btn text"
          onclick={() => (csvSortCol = null)}
          title="Clear column sort"
        >
          <RotateCcw size={11} aria-hidden="true" /> Reset sort
        </button>
      {/if}
    </div>

    {#if csvData.truncatedRows}
      <div class="inline-notice" role="status">
        Showing first {csvData.rows.length.toLocaleString()} of {csvData.totalRows.toLocaleString()} rows.
      </div>
    {/if}

    {#if csvData.headers.length === 0}
      <p class="empty-note">This table is empty.</p>
    {:else}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div class="csv-table-wrap" role="region" aria-label={`Table view of ${file.name}`} tabindex="0">
        <table class="csv-table">
          <thead>
            <tr>
              <th scope="col" class="csv-rn-col">#</th>
              {#each csvData.headers as header, colIdx (colIdx)}
                {@const sorted = csvSortCol === colIdx}
                <th
                  scope="col"
                  aria-sort={sorted ? (csvSortDir === 'asc' ? 'ascending' : 'descending') : 'none'}
                >
                  <button
                    type="button"
                    class="csv-sort-btn"
                    class:sorted
                    onclick={() => toggleCsvSort(colIdx)}
                  >
                    <span class="csv-th-label">{header}</span>
                    {#if sorted && csvSortDir === 'asc'}
                      <ArrowUp size={11} aria-hidden="true" />
                    {:else if sorted && csvSortDir === 'desc'}
                      <ArrowDown size={11} aria-hidden="true" />
                    {:else}
                      <ArrowUpDown size={11} class="sort-idle" aria-hidden="true" />
                    {/if}
                  </button>
                </th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each csvFilteredRows as row (row.rowNum)}
              <tr>
                <td class="csv-rn">{row.rowNum}</td>
                {#each row.cells as cell, ci (ci)}
                  <td class="selectable">{cell}</td>
                {/each}
              </tr>
            {:else}
              <tr>
                <td colspan={csvData.headers.length + 1} class="csv-empty-row">
                  No rows match “{csvQuery.trim()}”.
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>
{:else if file.viewer_kind === 'json' && jsonParsed}
  <div class="json-shell">
    <div class="json-bar">
      <span class="meta-chip">{jsonParsed.summary}</span>
      {#if !jsonParsed.valid && jsonParsed.error}
        <span class="json-err" role="status">
          <AlertTriangle size={12} aria-hidden="true" /> {jsonParsed.error}
        </span>
      {/if}
      <span class="bar-spacer"></span>
      {#if jsonParsed.mode === 'json' && jsonParsed.valid}
        <button
          type="button"
          class="m-btn text"
          onclick={() => onCopyText(jsonParsed.formatted, 'Formatted JSON copied')}
        >
          <Copy size={11} aria-hidden="true" /> Copy formatted
        </button>
      {/if}
    </div>

    {#if jsonParsed.mode === 'jsonl' && jsonParsed.records}
      {#if jsonParsed.truncatedRecords}
        <div class="inline-notice" role="status">
          Showing first {jsonParsed.records.length} records. Switch to Source or Download for the full file.
        </div>
      {/if}
      <div class="jsonl-list">
        {#each jsonParsed.records as rec (rec.line)}
          <article class="jsonl-card" class:invalid={!rec.valid}>
            <header class="jsonl-head">
              <span class="meta-chip">Line {rec.line}</span>
              {#if !rec.valid && rec.error}
                <span class="json-err">{rec.error}</span>
              {/if}
              <span class="bar-spacer"></span>
              <button
                type="button"
                class="m-btn"
                aria-label={`Copy record on line ${rec.line}`}
                title="Copy record"
                onclick={() => onCopyText(rec.formatted, `Line ${rec.line} copied`)}
              >
                <Copy size={11} aria-hidden="true" />
              </button>
            </header>
            <pre class="json-code selectable">{@html rec.formatted
                .split('\n')
                .map((l) => highlightDiffLine(l, 'json'))
                .join('\n')}</pre>
          </article>
        {:else}
          <p class="empty-note">No JSON records found.</p>
        {/each}
      </div>
    {:else}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div class="json-code-wrap" role="region" aria-label={`Formatted JSON of ${file.name}`} tabindex="0">
        {#each jsonFormattedLines as html, idx (idx)}
          <div class="json-line">
            <span class="json-ln" aria-hidden="true">{idx + 1}</span>
            <code class="json-text selectable">{@html html || '&nbsp;'}</code>
          </div>
        {/each}
      </div>
    {/if}
  </div>
{:else if file.viewer_kind === 'font'}
  <div class="font-shell">
    <div class="font-controls">
      <Type size={14} aria-hidden="true" />
      <label for={`font-sample-${uid}`} class="sr-only">Font preview text</label>
      <input
        id={`font-sample-${uid}`}
        type="text"
        class="font-input"
        bind:value={fontSample}
        placeholder="Type preview text…"
      />
    </div>
    {#if fontLoadError}
      <div class="fallback-card" role="alert">
        <AlertTriangle size={18} aria-hidden="true" />
        <p class="fallback-title">Couldn't render font specimen</p>
        <p class="fallback-desc">{fontLoadError}</p>
      </div>
    {:else if fontLoadedFamily}
      <div class="font-specimens selectable" style:font-family={`"${fontLoadedFamily}", sans-serif`}>
        {#each [14, 20, 28, 42] as sz (sz)}
          <div class="font-row">
            <span class="font-size-tag" style:font-family="var(--font-mono)">{sz}px</span>
            <p class="font-line" style:font-size={`${sz}px`}>{fontSample || 'AaBbCcDdEeFf 0123456789'}</p>
          </div>
        {/each}
        <div class="font-charset">
          <p>ABCDEFGHIJKLMNOPQRSTUVWXYZ</p>
          <p>abcdefghijklmnopqrstuvwxyz</p>
          <p>0123456789 !@#$%^&amp;*()_+-=[]&#123;&#125;;:'",.&lt;&gt;/?</p>
        </div>
      </div>
    {:else}
      <p class="empty-note" role="status">Loading font specimen…</p>
    {/if}
  </div>
{:else}
  <div class="binary-stage">
    <div class="binary-card">
      <div class="binary-icon" aria-hidden="true">
        {#if binaryCategory === 'archive'}
          <FileArchive size={28} />
        {:else if binaryCategory === 'database'}
          <Database size={28} />
        {:else if binaryCategory === 'doc'}
          <FileText size={28} />
        {:else}
          <FileQuestion size={28} />
        {/if}
      </div>
      <h3 class="binary-title selectable">{file.name}</h3>
      <p class="binary-sub">Binary file — inline preview isn't available for this format.</p>

      <dl class="binary-meta">
        <div>
          <dt>Type</dt>
          <dd class="selectable">{file.mime}</dd>
        </div>
        <div>
          <dt>Size</dt>
          <dd>{formatFileSize(file.byte_size)} ({file.byte_size.toLocaleString()} bytes)</dd>
        </div>
        {#if file.modified_at}
          <div>
            <dt>Modified</dt>
            <dd>{new Date(file.modified_at).toLocaleString()}</dd>
          </div>
        {/if}
        <div>
          <dt>Path</dt>
          <dd class="selectable mono">{file.display_path}</dd>
        </div>
        {#if file.content_hash}
          <div>
            <dt>SHA-256</dt>
            <dd class="selectable mono">{file.content_hash.slice(0, 16)}…</dd>
          </div>
        {/if}
      </dl>

      <div class="fallback-actions">
        {#if canOpenInApp}
          <button type="button" class="btn btn-primary btn-sm" onclick={onOpenInApp}>
            <ExternalLink size={12} aria-hidden="true" /> Open in default app
          </button>
        {/if}
        {#if canShowInFolder}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onShowInFolder}>
            <FolderOpen size={12} aria-hidden="true" /> {isMac ? 'Show in Finder' : 'Show in folder'}
          </button>
        {/if}
        <button type="button" class="btn btn-secondary btn-sm" onclick={onDownload}>
          <Download size={12} aria-hidden="true" /> Download
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .media-shell,
  .frame-shell,
  .csv-shell,
  .json-shell,
  .font-shell {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }

  /* Toolbar strip for media / csv / json */
  .media-bar,
  .csv-bar,
  .json-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    flex-shrink: 0;
  }

  .bar-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 6px;
    background: var(--bg-subtle, rgba(128, 128, 128, 0.1));
  }

  .bar-spacer {
    flex: 1;
  }

  .m-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 24px;
    min-width: 24px;
    padding: 0 6px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--text-secondary);
    font-size: 11.5px;
    cursor: pointer;
    transition: background 120ms ease, color 120ms ease;
  }

  .m-btn:hover {
    background: var(--bg-hover, rgba(128, 128, 128, 0.15));
    color: var(--text-primary);
  }

  .m-btn.active {
    background: var(--bg-elevated, var(--bg-surface));
    color: var(--text-primary);
    font-weight: 500;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12);
  }

  .m-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .zoom-readout {
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--text-secondary);
    min-width: 38px;
    text-align: center;
  }

  .meta-chip {
    font-size: 11px;
    color: var(--text-secondary);
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--bg-subtle, rgba(128, 128, 128, 0.1));
    white-space: nowrap;
  }

  /* Image stage */
  .img-stage {
    flex: 1;
    min-height: 220px;
    overflow: auto;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
    user-select: none;
  }

  .img-stage:not(.fit) {
    align-items: flex-start;
    justify-content: flex-start;
    cursor: grab;
  }

  .img-stage.panning {
    cursor: grabbing;
  }

  .img-stage.backdrop-checker {
    background-color: #1c1d21;
    background-image:
      linear-gradient(45deg, rgba(255, 255, 255, 0.06) 25%, transparent 25%),
      linear-gradient(-45deg, rgba(255, 255, 255, 0.06) 25%, transparent 25%),
      linear-gradient(45deg, transparent 75%, rgba(255, 255, 255, 0.06) 75%),
      linear-gradient(-45deg, transparent 75%, rgba(255, 255, 255, 0.06) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 0 8px, 8px -8px, -8px 0;
  }

  :global(:root[data-theme='light']) .img-stage.backdrop-checker {
    background-color: #f3f4f6;
    background-image:
      linear-gradient(45deg, rgba(0, 0, 0, 0.06) 25%, transparent 25%),
      linear-gradient(-45deg, rgba(0, 0, 0, 0.06) 25%, transparent 25%),
      linear-gradient(45deg, transparent 75%, rgba(0, 0, 0, 0.06) 75%),
      linear-gradient(-45deg, transparent 75%, rgba(0, 0, 0, 0.06) 75%);
  }

  .img-stage.backdrop-dark {
    background: #111216;
  }

  .img-stage.backdrop-light {
    background: #ffffff;
  }

  .preview-img {
    display: block;
    margin: auto;
    border-radius: 4px;
    box-shadow: 0 2px 12px rgba(0, 0, 0, 0.18);
  }

  .img-stage.fit .preview-img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  /* Sandboxed HTML & PDF frames */
  .frame-notice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 10px;
    font-size: 11px;
    color: var(--text-secondary);
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-subtle, rgba(128, 128, 128, 0.08));
  }

  .frame-notice-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .frame-notice-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .frame-action-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border-radius: 5px;
    border: none;
    background: var(--bg-surface);
    color: var(--text-secondary);
    font-size: 11px;
    cursor: pointer;
    transition: color 0.12s ease, background 0.12s ease;
  }

  .frame-action-btn:hover {
    color: var(--text-primary);
    background: var(--bg-hover);
  }

  .sandbox-frame,
  .pdf-frame {
    flex: 1;
    width: 100%;
    min-height: 360px;
    border: none;
    background: #ffffff;
  }

  .pdf-frame {
    background: var(--bg-surface);
  }

  /* Video & Audio */
  .video-stage {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 16px;
    background: #0c0d10;
    overflow: auto;
  }

  .video-player {
    max-width: 100%;
    max-height: calc(100vh - 220px);
    border-radius: 8px;
    background: #000;
    outline: none;
  }

  .media-meta-row {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .audio-stage,
  .binary-stage {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px 16px;
    overflow: auto;
  }

  .audio-card,
  .binary-card {
    width: 100%;
    max-width: 440px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 24px 20px;
    border-radius: 12px;
    background: var(--bg-elevated, var(--bg-surface));
    text-align: center;
  }

  .audio-icon,
  .binary-icon {
    width: 56px;
    height: 56px;
    border-radius: 14px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--accent-soft, rgba(99, 102, 241, 0.14));
    color: var(--accent, #6366f1);
  }

  .audio-title,
  .binary-title {
    margin: 0;
    font-size: 14.5px;
    font-weight: 600;
    color: var(--text-primary);
    word-break: break-word;
  }

  .audio-player {
    width: 100%;
    margin-top: 4px;
  }

  .binary-sub {
    margin: -4px 0 2px;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .binary-meta {
    width: 100%;
    margin: 4px 0;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--bg-subtle, rgba(128, 128, 128, 0.08));
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
  }

  .binary-meta > div {
    display: flex;
    gap: 10px;
    justify-content: space-between;
    align-items: baseline;
  }

  .binary-meta dt {
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .binary-meta dd {
    margin: 0;
    color: var(--text-primary);
    text-align: right;
    word-break: break-all;
  }

  .mono {
    font-family: var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace);
    font-size: 11.5px;
  }

  /* CSV table */
  .csv-search-wrap {
    position: relative;
    display: flex;
    align-items: center;
    flex: 1;
    min-width: 140px;
    max-width: 260px;
  }

  .csv-search-wrap :global(.csv-search-ico) {
    position: absolute;
    left: 8px;
    color: var(--text-tertiary, var(--text-secondary));
    pointer-events: none;
  }

  .csv-search {
    width: 100%;
    height: 26px;
    padding: 0 8px 0 26px;
    border-radius: 6px;
    border: none;
    background: var(--bg-input, var(--bg-surface));
    color: var(--text-primary);
    font-size: 12px;
  }

  .csv-table-wrap {
    flex: 1;
    overflow: auto;
    min-height: 0;
  }

  .csv-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .csv-table thead th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--bg-elevated, var(--bg-surface));
    border-bottom: 1px solid var(--border-default, var(--border-subtle));
    border-right: 1px solid var(--border-subtle);
    padding: 0;
    text-align: left;
    white-space: nowrap;
  }

  .csv-table thead th.csv-rn-col {
    padding: 6px 8px;
    width: 40px;
    text-align: right;
    color: var(--text-tertiary, var(--text-secondary));
    font-weight: 500;
  }

  .csv-sort-btn {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    width: 100%;
    padding: 6px 10px;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    text-align: left;
  }

  .csv-sort-btn:hover {
    background: var(--bg-hover, rgba(128, 128, 128, 0.1));
  }

  .csv-sort-btn :global(.sort-idle) {
    opacity: 0.35;
  }

  .csv-sort-btn.sorted {
    color: var(--accent, #6366f1);
  }

  .csv-table tbody td {
    padding: 5px 10px;
    border-bottom: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
    color: var(--text-primary);
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .csv-table tbody tr:nth-child(even) {
    background: rgba(128, 128, 128, 0.04);
  }

  .csv-table tbody td.csv-rn {
    text-align: right;
    color: var(--text-tertiary, var(--text-secondary));
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: 11px;
    padding: 5px 8px;
    user-select: none;
  }

  .csv-empty-row {
    text-align: center;
    padding: 24px 12px !important;
    color: var(--text-secondary) !important;
  }

  /* JSON viewer */
  .json-err {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 11.5px;
    color: var(--danger, #ef4444);
  }

  .json-code-wrap {
    flex: 1;
    overflow: auto;
    padding: 8px 0;
    font-family: var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace);
    font-size: 12px;
    line-height: 1.55;
    --tok-kw: #569cd6;
    --tok-meta: #c586c0;
    --tok-fn: #dcdcaa;
    --tok-type: #4ec9b0;
    --tok-str: #ce9178;
    --tok-num: #b5cea8;
    --tok-attr: #9cdcfe;
    --tok-tag: #569cd6;
    --tok-comment: #6a9955;
    --tok-punct: #d4d8e0;
  }

  :global(:root[data-theme='light']) .json-code-wrap,
  :global(:root[data-theme='light']) .jsonl-list {
    --tok-kw: #cf222e;
    --tok-meta: #8250df;
    --tok-fn: #8250df;
    --tok-type: #953800;
    --tok-str: #0a3069;
    --tok-num: #0550ae;
    --tok-attr: #0550ae;
    --tok-tag: #116329;
    --tok-comment: #6e7781;
    --tok-punct: #1f2328;
  }

  .json-line {
    display: flex;
    padding: 0 12px 0 0;
  }

  .json-ln {
    width: 44px;
    flex-shrink: 0;
    text-align: right;
    padding-right: 10px;
    color: var(--text-tertiary, var(--text-secondary));
    opacity: 0.6;
    user-select: none;
    font-variant-numeric: tabular-nums;
  }

  .json-text {
    white-space: pre;
    font-family: inherit;
    color: var(--text-primary);
  }

  .jsonl-list {
    flex: 1;
    overflow: auto;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    --tok-kw: #569cd6;
    --tok-str: #ce9178;
    --tok-num: #b5cea8;
    --tok-attr: #9cdcfe;
    --tok-comment: #6a9955;
  }

  .jsonl-card {
    border-radius: 8px;
    background: var(--bg-elevated, var(--bg-surface));
    overflow: hidden;
  }

  .jsonl-card.invalid {
    background: var(--danger-soft);
  }

  .jsonl-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 8px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-subtle, rgba(128, 128, 128, 0.06));
  }

  .json-code {
    margin: 0;
    padding: 8px 10px;
    overflow-x: auto;
    font-family: var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace);
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--text-primary);
  }

  .json-code-wrap :global(.hljs-attr),
  .jsonl-list :global(.hljs-attr) {
    color: var(--tok-attr);
  }

  .json-code-wrap :global(.hljs-string),
  .jsonl-list :global(.hljs-string) {
    color: var(--tok-str);
  }

  .json-code-wrap :global(.hljs-number),
  .jsonl-list :global(.hljs-number) {
    color: var(--tok-num);
  }

  .json-code-wrap :global(.hljs-literal),
  .jsonl-list :global(.hljs-literal) {
    color: var(--tok-kw);
  }

  /* Font specimen */
  .font-controls {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .font-input {
    flex: 1;
    height: 28px;
    padding: 0 10px;
    border-radius: 6px;
    border: none;
    background: var(--bg-input, var(--bg-surface));
    color: var(--text-primary);
    font-size: 12.5px;
  }

  .font-specimens {
    flex: 1;
    overflow: auto;
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .font-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .font-size-tag {
    font-size: 10.5px;
    color: var(--text-secondary);
  }

  .font-line {
    margin: 0;
    color: var(--text-primary);
    line-height: 1.3;
    word-break: break-word;
  }

  .font-charset {
    font-size: 18px;
    line-height: 1.6;
    color: var(--text-secondary);
  }

  .font-charset p {
    margin: 0;
    word-break: break-all;
  }

  /* Notices & fallbacks */
  .inline-notice {
    padding: 6px 12px;
    font-size: 11.5px;
    color: var(--text-secondary);
    background: var(--bg-subtle, rgba(128, 128, 128, 0.08));
    border-bottom: 1px solid var(--border-subtle);
  }

  .empty-note {
    padding: 24px 16px;
    text-align: center;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .fallback-card {
    margin: auto;
    padding: 24px 20px;
    max-width: 380px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    text-align: center;
    color: var(--text-secondary);
  }

  .fallback-title {
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .fallback-desc {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .fallback-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 6px;
  }
</style>
