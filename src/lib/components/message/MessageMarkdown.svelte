<script lang="ts">
  import { resolveDocRelativePath } from '../../fileTarget';
  import { handleMarkdownClickEvent, renderMarkdown, splitStreamingMarkdownBlocks } from '../../markdown';
  import { store } from '../../stores/app.svelte';
  import { statusChips } from '../../statusRefMount';
  import { useFileThread } from '../orchestrator/fileThread';
  import { writeClipboard } from './clipboard';

  interface Props {
    content: string;
    /** Live text: renders block-by-block so finished blocks keep their DOM across tokens. */
    streaming?: boolean;
    messageId: string;
    /** Set when rendering a file, so its relative links resolve against its folder. */
    baseFilePath?: string;
    fileThreadId?: string;
    /** Loads local images. */
    imageUrl?: (path: string) => string | null;
    suppressArtifactIds?: ReadonlySet<string> | readonly string[] | null;
  }

  let {
    content,
    streaming = false,
    messageId,
    baseFilePath,
    fileThreadId,
    imageUrl,
    suppressArtifactIds = null
  }: Props = $props();

  const fileThread = useFileThread();
  const threadId = () => fileThreadId ?? fileThread();
  const liveRefs = statusChips(threadId, () => suppressArtifactIds ?? null);

  const CODE_COLLAPSE_LINES = 24;

  let contentEl = $state<HTMLDivElement | null>(null);

  const renderedHtml = $derived(
    streaming
      ? ''
      : renderMarkdown(content, { domainChips: true, resolveImageUrl: imageUrl })
  );

  // Streaming: finished top-level blocks keep their rendered HTML (and DOM) across tokens;
  // only the growing tail re-renders. renderMarkdown strips ACP markers itself, so feed raw text.
  let streamBlockCache: { text: string; html: string }[] = [];
  const streamBlocks = $derived(
    streaming ? splitStreamingMarkdownBlocks(content) : { completed: [], tail: '' }
  );
  const streamCompletedHtml = $derived.by(() => {
    const resolver = imageUrl;
    const next = streamBlocks.completed.map((text, i) => {
      const prev = streamBlockCache[i];
      return prev && prev.text === text
        ? prev
        : {
            text,
            html: renderMarkdown(text, {
              cache: false,
              domainChips: true,
              resolveImageUrl: resolver
            })
          };
    });
    streamBlockCache = next;
    return next;
  });
  const streamTailHtml = $derived(
    streaming && streamBlocks.tail
      ? renderMarkdown(streamBlocks.tail, {
          cache: false,
          domainChips: true,
          resolveImageUrl: imageUrl
        })
      : ''
  );
  const hasStreamText = $derived(
    streaming && (streamTailHtml.length > 0 || streamCompletedHtml.some((b) => b.html.length > 0))
  );

  function codeLineCount(pre: HTMLElement): number {
    const text = pre.textContent ?? '';
    return text.endsWith('\n') ? text.split('\n').length - 1 : text.split('\n').length;
  }

  // Long code blocks collapse to ~24 lines behind a "Show all" toggle; re-applied whenever {@html} re-renders.
  $effect(() => {
    void renderedHtml;
    const root = contentEl;
    if (!root) return;
    for (const block of root.querySelectorAll<HTMLElement>('.code-block')) {
      if (block.dataset.collapsible) continue;
      const pre = block.querySelector<HTMLElement>('pre');
      if (!pre) continue;
      const lines = codeLineCount(pre);
      if (lines <= CODE_COLLAPSE_LINES) continue;
      block.dataset.collapsible = 'true';
      block.classList.add('is-collapsed');
      const toggle = document.createElement('button');
      toggle.type = 'button';
      toggle.className = 'code-expand-btn';
      toggle.dataset.lines = String(lines);
      toggle.setAttribute('aria-expanded', 'false');
      toggle.textContent = `Show all ${lines} lines`;
      block.appendChild(toggle);
    }
  });

  function toggleCodeCollapse(btn: HTMLButtonElement) {
    const block = btn.closest<HTMLElement>('.code-block');
    if (!block) return;
    const collapsed = block.classList.toggle('is-collapsed');
    btn.setAttribute('aria-expanded', String(!collapsed));
    btn.textContent = collapsed ? `Show all ${btn.dataset.lines ?? ''} lines` : 'Show less';
    if (collapsed) block.scrollIntoView({ block: 'nearest' });
  }

  function openUrl(url: string) {
    if (window.rogerDesktop?.openExternal) {
      void window.rogerDesktop.openExternal(url);
    } else {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  }

  function handleMarkdownClick(e: MouseEvent) {
    const expandBtn = (e.target as HTMLElement | null)?.closest<HTMLButtonElement>('.code-expand-btn');
    if (expandBtn) {
      e.stopPropagation();
      toggleCodeCollapse(expandBtn);
      return;
    }
    handleMarkdownClickEvent(e, {
      onOpenFile: (filePath, lineStart, lineEnd) => {
        const path = baseFilePath ? resolveDocRelativePath(baseFilePath, filePath) : filePath;
        void store.openDocFile(path, lineStart, lineEnd, threadId());
      },
      onOpenImage: (imgEl) => {
        const src = imgEl.getAttribute('src') || imgEl.currentSrc || imgEl.src;
        if (!src) return;
        const containerImgs = Array.from(
          contentEl?.querySelectorAll<HTMLImageElement>('img[data-md-img="true"]') ?? [imgEl]
        );
        const gallery = containerImgs.map((el, idx) => {
          const url = el.getAttribute('src') || el.currentSrc || el.src;
          const label = el.alt?.trim() || `Image ${idx + 1}`;
          return {
            id: `msg-img:${messageId}:${idx}:${url}`,
            filename: label,
            original_name: label,
            mime: 'image/png',
            size: 0,
            url,
            is_image: true,
            created_at: new Date().toISOString()
          };
        });
        const target = gallery.find((item) => item.url === src) ?? gallery[0];
        if (target) store.openLightbox(target, gallery);
      },
      onCopyCode: async (code) => {
        const ok = await writeClipboard(code);
        if (ok) store.showToast('Code copied', { variant: 'success' });
        return ok;
      },
      onAction: (action, arg) => {
        if (action === 'open-url' && arg.startsWith('https://')) {
          openUrl(arg);
        } else if (action === 'mcp-reconnect') {
          store.openSettings('mcp');
        }
      },
      onOpenUrl: openUrl
    });
  }
</script>

{#if streaming}
  {#if hasStreamText}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="md-content assistant-content selectable" onclick={handleMarkdownClick} {@attach liveRefs}>
      {#each streamCompletedHtml as block, idx (idx)}{@html block.html}{/each}{@html streamTailHtml}
    </div>
  {/if}
{:else}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    bind:this={contentEl}
    class="md-content assistant-content selectable"
    onclick={handleMarkdownClick}
    {@attach liveRefs}
  >
    {@html renderedHtml}
  </div>
{/if}

<style>
  /* Rich-markdown rules below are global so live streaming text renders identically. */
  .assistant-content {
    min-width: 0;
    max-width: 100%;
    overflow-wrap: anywhere;
    font-size: 14px;
    line-height: 1.62;
    color: var(--text-primary);
  }

  :global(.assistant-content) :global(p) {
    margin: 0 0 10px;
  }

  :global(.assistant-content) :global(p:last-child) {
    margin-bottom: 0;
  }

  :global(.assistant-content) :global(:is(h2, h3)) {
    margin-top: 18px;
    margin-bottom: 6px;
  }

  :global(.assistant-content) :global(:is(h1, h2, h3):first-child) {
    margin-top: 0;
  }

  :global(.assistant-content) :global(:is(ul, ol)) {
    margin: 0 0 10px;
    padding-left: 20px;
  }

  :global(.assistant-content) :global(li + li) {
    margin-top: 4px;
  }

  :global(.assistant-content) :global(:is(.code-block, .md-mermaid, blockquote, .md-table-wrap)) {
    margin: 4px 0 12px;
  }

  :global(.assistant-content) :global(.code-block:last-child),
  :global(.assistant-content) :global(.md-mermaid:last-child),
  :global(.assistant-content) :global(.md-table-wrap:last-child),
  :global(.assistant-content) :global(blockquote:last-child) {
    margin-bottom: 0;
  }

  :global(.assistant-content) :global(:is(.code-header, .md-mermaid-header)) {
    min-height: 30px;
    padding: 3px 6px 3px 10px;
  }

  :global(.assistant-content) :global(.code-lang) {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 10.5px;
  }

  :global(.assistant-content) :global(:is(.code-copy-btn, .md-mermaid-toggle-btn)) {
    min-height: 24px;
    padding: 2px 10px;
    border: 1px solid transparent;
    font-family: inherit;
  }

  :global(.assistant-content) :global(pre) {
    padding: 10px 12px;
  }

  :global(.assistant-content) :global(pre code) {
    font-size: 12.5px;
    line-height: 1.55;
  }

  /* ~24 lines (12.5px × 1.55) + pre padding; MessageMarkdown adds the toggle when a block exceeds it. */
  :global(.assistant-content) :global(.code-block.is-collapsed pre) {
    max-height: calc(24 * 12.5px * 1.55 + 20px);
    overflow-y: hidden;
    -webkit-mask-image: linear-gradient(to bottom, #000 78%, transparent);
    mask-image: linear-gradient(to bottom, #000 78%, transparent);
  }

  :global(.assistant-content) :global(.code-expand-btn) {
    display: block;
    width: 100%;
    min-height: 28px;
    padding: 4px 10px;
    border: none;
    border-top: 1px solid var(--border-subtle);
    background: transparent;
    color: var(--accent-text);
    font-family: inherit;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }

  :global(.assistant-content) :global(.code-expand-btn:hover) {
    background: var(--bg-surface-hover);
  }

  :global(.assistant-content) :global(.code-expand-btn:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  :global(.assistant-content) :global(.md-action-btn) {
    display: inline-flex;
    align-items: center;
    min-height: 24px;
    padding: 2px 10px;
    margin-right: 6px;
    border: 1px solid var(--border-medium);
    border-radius: 6px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font-family: inherit;
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
  }

  :global(.assistant-content) :global(.md-action-btn:hover) {
    background: var(--bg-surface-hover);
  }

  :global(.assistant-content) :global(.md-action-btn:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  :global(.assistant-content) :global(.md-table-wrap) {
    max-width: 100%;
    overflow-x: auto;
  }

  :global(.assistant-content) :global(.md-table-wrap table) {
    margin: 0;
    table-layout: auto;
  }

  :global(.assistant-content) :global(blockquote) {
    padding: 6px 12px;
    border-left-color: var(--border-strong, var(--border-medium));
  }

  :global(.assistant-content) :global(a[data-md-link]) {
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--accent-text) 40%, transparent);
    text-underline-offset: 2px;
  }

  /* Source links read as quiet grey domain chips; the full URL lives in href/title. */
  :global(.assistant-content) :global(a.md-domain-chip) {
    display: inline-flex;
    align-items: center;
    max-width: 22ch;
    padding: 0 6px;
    margin: 0 1px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 11.5px;
    line-height: 18px;
    vertical-align: 1px;
    text-decoration: none;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  :global(.assistant-content) :global(a.md-domain-chip:hover) {
    color: var(--text-primary);
    background: var(--border-subtle);
  }

  :global(.assistant-content) :global(a.md-domain-chip:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  :global(.assistant-content) :global(.md-diff-add) {
    color: var(--success);
  }

  :global(.assistant-content) :global(.md-diff-del) {
    color: var(--danger);
  }

  :global(.assistant-content) :global(.md-diff-hunk) {
    color: var(--accent-text);
  }

  :global(.assistant-content) :global(:is(.hljs-keyword, .hljs-selector-tag, .hljs-literal, .hljs-section)) {
    color: #569cd6;
  }

  :global(.assistant-content) :global(:is(.hljs-string, .hljs-regexp, .hljs-addition, .hljs-attribute)) {
    color: #ce9178;
  }

  :global(.assistant-content) :global(:is(.hljs-number, .hljs-symbol, .hljs-bullet)) {
    color: #b5cea8;
  }

  :global(.assistant-content) :global(:is(.hljs-comment, .hljs-quote)) {
    color: #6a9955;
    font-style: italic;
  }

  :global(.assistant-content) :global(:is(.hljs-title, .hljs-title.function_, .hljs-function)) {
    color: #dcdcaa;
  }

  :global(.assistant-content) :global(:is(.hljs-type, .hljs-built_in, .hljs-class, .hljs-title.class_)) {
    color: #4ec9b0;
  }

  :global(.assistant-content) :global(:is(.hljs-variable, .hljs-attr, .hljs-params, .hljs-property)) {
    color: #9cdcfe;
  }

  :global(.assistant-content) :global(:is(.hljs-meta, .hljs-doctag, .hljs-tag, .hljs-name)) {
    color: #c586c0;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-keyword, .hljs-selector-tag, .hljs-literal, .hljs-section)) {
    color: #cf222e;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-string, .hljs-regexp, .hljs-addition, .hljs-attribute)) {
    color: #0a3069;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-number, .hljs-symbol, .hljs-bullet)) {
    color: #0550ae;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-comment, .hljs-quote)) {
    color: #6e7781;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-title, .hljs-title.function_, .hljs-function)) {
    color: #8250df;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-type, .hljs-built_in, .hljs-class, .hljs-title.class_)) {
    color: #953800;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-variable, .hljs-attr, .hljs-params, .hljs-property)) {
    color: #0550ae;
  }

  :global(:root[data-theme='light']) :global(.assistant-content) :global(:is(.hljs-meta, .hljs-doctag, .hljs-tag, .hljs-name)) {
    color: #116329;
  }
</style>
