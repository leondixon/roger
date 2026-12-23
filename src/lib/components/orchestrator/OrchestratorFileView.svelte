<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, resolveAttachmentUrl } from '../../api';
  import { saveArtifact } from '../../artifactSave';
  import { isImagePath, resolveDocRelativePath, type OrchestratorFileTarget } from '../../fileTarget';
  import { detectLanguageFromPath, highlightDiffLine } from '../../highlight';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type { FileViewerContent } from '../../types';
  import FileContentView from '../FileContentView.svelte';
  import { writeClipboard } from '../message/clipboard';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import { Banner, Button, CopyButton, Spinner } from '../ui';
  import ImageArtifactView from './ImageArtifactView.svelte';

  interface Props {
    target: OrchestratorFileTarget;
  }

  // The parent keys this component by target, so one instance only ever loads one file.
  let { target }: Props = $props();

  const HIGHLIGHT_MAX_LINES = 4000;

  type Loaded =
    | { kind: 'loading' }
    | { kind: 'error'; message: string }
    | { kind: 'image'; src: string }
    | { kind: 'text'; path: string; content: string; markdown: boolean; truncated: boolean }
    | { kind: 'rich'; file: FileViewerContent };

  let loaded = $state<Loaded>({ kind: 'loading' });
  let bodyEl = $state<HTMLDivElement | null>(null);
  let chatId: string | null = null;

  const isMarkdownPath = (path: string) => /\.(md|markdown|mdx)$/i.test(path);

  async function read(): Promise<Loaded> {
    const { taskId, path, lineStart } = target;
    const asText = (textPath: string, content: string, truncated: boolean): Loaded => ({
      kind: 'text',
      path: textPath,
      content,
      // A line link is about the source, so it opens there even for markdown.
      markdown: lineStart === undefined && isMarkdownPath(textPath),
      truncated
    });

    if (taskId) {
      if (isImagePath(path)) return { kind: 'image', src: taskImageUrl(taskId, path) };
      const file = await api.readOrchestratorTaskFile(taskId, path);
      if (file.content === null || file.content.includes('\u0000')) {
        return { kind: 'error', message: 'This file can’t be previewed here.' };
      }
      return asText(file.display_path, file.content, Boolean(file.truncated));
    }

    const chat = orchestratorStore.chat ?? (await orchestratorStore.ensureLoaded());
    if (!chat) return { kind: 'error', message: orchestratorStore.error ?? 'Roger isn’t ready yet.' };
    chatId = chat.id;
    const file = await api.readChatFile(chat.id, path);
    const textual =
      file.content !== null &&
      (lineStart !== undefined || file.is_markdown || ['code', 'text'].includes(file.viewer_kind));
    return textual
      ? asText(file.display_path, file.content ?? '', file.truncated)
      : { kind: 'rich', file };
  }

  function taskImageUrl(taskId: string, path: string): string {
    return resolveAttachmentUrl(
      `/api/orchestrator/tasks/${encodeURIComponent(taskId)}/image?path=${encodeURIComponent(path)}`
    );
  }

  async function load() {
    loaded = { kind: 'loading' };
    try {
      loaded = await read();
    } catch (e: unknown) {
      loaded = { kind: 'error', message: e instanceof Error ? e.message : 'Failed to open the file' };
      return;
    }
    await tick();
    bodyEl?.querySelector('.line.marked')?.scrollIntoView({ block: 'center' });
  }

  onMount(() => void load());

  const lines = $derived(
    loaded.kind === 'text' && !loaded.markdown ? loaded.content.replace(/\r\n/g, '\n').split('\n') : []
  );
  const highlighted = $derived.by(() => {
    if (loaded.kind !== 'text') return [];
    const lang = lines.length <= HIGHLIGHT_MAX_LINES ? detectLanguageFromPath(loaded.path) : null;
    return lines.map((line) => highlightDiffLine(line, lang));
  });

  function isMarked(line: number): boolean {
    const { lineStart, lineEnd } = target;
    if (lineStart === undefined) return false;
    return line >= lineStart && line <= Math.max(lineStart, lineEnd ?? lineStart);
  }

  function markdownImageUrl(src: string): string | null {
    if (loaded.kind !== 'text') return null;
    const path = resolveDocRelativePath(loaded.path, src.trim());
    if (!path) return null;
    if (target.taskId) return taskImageUrl(target.taskId, path);
    return chatId ? api.getChatFileRawUrl(chatId, path) : null;
  }

  async function copyText(text: string, label = 'Copied') {
    if (await writeClipboard(text)) store.showToast(label, { variant: 'success' });
  }

  async function download(file: FileViewerContent) {
    try {
      await saveArtifact(
        { kind: 'doc', title: file.name, path: file.path, content: null },
        resolveAttachmentUrl(`${file.raw_url}&download=1`)
      );
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Couldn’t save the file', {
        autoFix: false
      });
    }
  }

  async function openInApp(file: FileViewerContent) {
    const res = await window.rogerDesktop?.openPath?.(file.resolved_path);
    if (res && !res.opened && res.error) {
      store.showErrorToast(`Couldn’t open the file: ${res.error}`, { autoFix: false });
    }
  }
</script>

<div class="file-view" bind:this={bodyEl}>
  {#if loaded.kind === 'loading'}
    <div class="file-center"><Spinner size={14} label="Loading file" /></div>
  {:else if loaded.kind === 'error'}
    <div class="file-pad">
      <Banner tone="error" compact title={target.path}>
        {loaded.message}
        {#snippet actions()}
          <Button size="xs" variant="secondary" onclick={() => void load()}>Retry</Button>
        {/snippet}
      </Banner>
    </div>
  {:else if loaded.kind === 'image'}
    <ImageArtifactView src={loaded.src} title={target.path} />
  {:else if loaded.kind === 'rich'}
    {@const file = loaded.file}
    <p class="file-path selectable">{file.display_path}</p>
    <div class="file-rich">
      <FileContentView
        {file}
        onDownload={() => void download(file)}
        onShowInFolder={() => void window.rogerDesktop?.showItemInFolder?.(file.resolved_path)}
        onOpenInApp={() => void openInApp(file)}
        onCopyText={(text, label) => void copyText(text, label)}
      />
    </div>
  {:else}
    <div class="file-head">
      <p class="file-path selectable">{loaded.path}</p>
      <CopyButton text={loaded.content} ariaLabel="Copy file" />
    </div>
    {#if loaded.truncated}
      <p class="file-note">Preview truncated to the first section of the file.</p>
    {/if}
    {#if loaded.markdown}
      <div class="file-md">
        <MessageMarkdown
          messageId={`orch-file-${loaded.path}`}
          content={loaded.content}
          baseFilePath={loaded.path}
          imageUrl={markdownImageUrl}
        />
      </div>
    {:else}
      <div class="file-source selectable">
        {#each lines as _line, i (i)}
          <div class="line" class:marked={isMarked(i + 1)}>
            <span class="line-no" aria-hidden="true">{i + 1}</span>
            <code class="line-text">{@html highlighted[i] || '&nbsp;'}</code>
          </div>
        {/each}
      </div>
    {/if}
  {/if}
</div>

<style>
  .file-view {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
  }

  .file-center {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
  }

  .file-pad {
    padding: 16px 20px;
  }

  .file-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-right: 16px;
  }

  .file-path {
    margin: 0;
    padding: 12px 20px;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .file-note {
    margin: 0;
    padding: 0 20px 8px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .file-rich {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 420px;
  }

  .file-md {
    width: 100%;
    max-width: 820px;
    margin: 0 auto;
    padding: 0 20px 28px;
  }

  .file-source {
    flex: none;
    min-width: max-content;
    padding: 4px 0 20px;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    --tok-kw: #569cd6;
    --tok-meta: #c586c0;
    --tok-fn: #dcdcaa;
    --tok-type: #4ec9b0;
    --tok-str: #ce9178;
    --tok-num: #b5cea8;
    --tok-attr: #9cdcfe;
    --tok-tag: #569cd6;
    --tok-comment: #6a9955;
  }

  :global(:root[data-theme='light']) .file-source {
    --tok-kw: #cf222e;
    --tok-meta: #8250df;
    --tok-fn: #8250df;
    --tok-type: #953800;
    --tok-str: #0a3069;
    --tok-num: #0550ae;
    --tok-attr: #0550ae;
    --tok-tag: #116329;
    --tok-comment: #6e7781;
  }

  .line {
    display: flex;
    padding-right: 20px;
  }

  .line.marked {
    background: color-mix(in srgb, var(--warning) 18%, transparent);
  }

  .line-no {
    width: 52px;
    flex: none;
    padding-right: 14px;
    text-align: right;
    color: var(--text-muted);
    user-select: none;
    font-variant-numeric: tabular-nums;
  }

  .line-text {
    white-space: pre;
    font-family: inherit;
    color: var(--text-primary);
  }

  .file-source :global(.hljs-keyword),
  .file-source :global(.hljs-selector-tag),
  .file-source :global(.hljs-literal) {
    color: var(--tok-kw);
  }

  .file-source :global(.hljs-meta),
  .file-source :global(.hljs-doctag) {
    color: var(--tok-meta);
  }

  .file-source :global(.hljs-title),
  .file-source :global(.hljs-section) {
    color: var(--tok-fn);
  }

  .file-source :global(.hljs-type),
  .file-source :global(.hljs-built_in),
  .file-source :global(.hljs-class) {
    color: var(--tok-type);
  }

  .file-source :global(.hljs-string),
  .file-source :global(.hljs-regexp),
  .file-source :global(.hljs-addition) {
    color: var(--tok-str);
  }

  .file-source :global(.hljs-number),
  .file-source :global(.hljs-symbol),
  .file-source :global(.hljs-bullet) {
    color: var(--tok-num);
  }

  .file-source :global(.hljs-attr),
  .file-source :global(.hljs-attribute),
  .file-source :global(.hljs-variable),
  .file-source :global(.hljs-property) {
    color: var(--tok-attr);
  }

  .file-source :global(.hljs-tag),
  .file-source :global(.hljs-name) {
    color: var(--tok-tag);
  }

  .file-source :global(.hljs-comment),
  .file-source :global(.hljs-quote) {
    color: var(--tok-comment);
  }
</style>
