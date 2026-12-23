<script lang="ts">
  import { Download, Paperclip } from 'lucide-svelte';
  import { resolveAttachmentUrl } from '../../api';
  import { store } from '../../stores/app.svelte';
  import type { Attachment } from '../../types';

  interface Props {
    attachments: Attachment[];
  }

  let { attachments }: Props = $props();

  const canSaveNatively = typeof window !== 'undefined' && Boolean(window.rogerDesktop?.saveAttachment);
  const revealLabel =
    typeof window !== 'undefined' && window.rogerDesktop?.platform === 'darwin'
      ? 'Show in Finder'
      : 'Show in folder';

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  async function saveAttachment(att: Attachment) {
    const save = window.rogerDesktop?.saveAttachment;
    if (!save) return;
    const name = att.original_name || att.filename;
    try {
      // Main process fetches with the session token, so `?token=` never reaches an external browser.
      const res = await save({ url: att.url, filename: name });
      if (res.saved && res.path) {
        const savedPath = res.path;
        const reveal = window.rogerDesktop?.showItemInFolder;
        store.showToast(`Saved ${name}`, {
          variant: 'success',
          ...(reveal
            ? { actionLabel: revealLabel, onAction: () => void reveal(savedPath) }
            : {})
        });
      } else if (!res.canceled) {
        store.showErrorToast(res.error ? `Couldn't save ${name}: ${res.error}` : `Couldn't save ${name}`);
      }
    } catch (e: unknown) {
      const reason = e instanceof Error && e.message ? `: ${e.message}` : '';
      store.showErrorToast(`Couldn't save ${name}${reason}`);
    }
  }
</script>

<div class="msg-attachments">
  {#each attachments as att (att.id)}
    {#if att.is_image}
      <button
        type="button"
        class="att-image-btn"
        onclick={() => (store.lightboxAttachment = att)}
        aria-label={`Preview ${att.original_name}`}
      >
        <img src={resolveAttachmentUrl(att.url)} alt={att.original_name} loading="lazy" />
      </button>
    {:else if canSaveNatively}
      <button
        type="button"
        class="att-file-pill"
        onclick={() => void saveAttachment(att)}
        aria-label={`Save ${att.original_name} (${formatBytes(att.size)})`}
      >
        <Paperclip size={13} aria-hidden="true" />
        <span class="att-file-name">{att.original_name}</span>
        <span class="att-file-size">{formatBytes(att.size)}</span>
        <Download size={12} aria-hidden="true" />
      </button>
    {:else}
      <a
        class="att-file-pill"
        href={resolveAttachmentUrl(att.url)}
        download={att.original_name}
        rel="noopener noreferrer"
      >
        <Paperclip size={13} aria-hidden="true" />
        <span class="att-file-name">{att.original_name}</span>
        <span class="att-file-size">{formatBytes(att.size)}</span>
        <Download size={12} aria-hidden="true" />
      </a>
    {/if}
  {/each}
</div>

<style>
  .msg-attachments {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .att-image-btn {
    padding: 0;
    border: none;
    border-radius: 10px;
    overflow: hidden;
    background: var(--bg-surface);
    cursor: pointer;
    max-width: 240px;
    max-height: 180px;
  }

  .att-image-btn img {
    display: block;
    max-width: 240px;
    max-height: 180px;
    object-fit: cover;
  }

  .att-file-pill {
    font-family: inherit;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: 12px;
    text-decoration: none;
  }

  .att-file-pill:hover {
    background: var(--bg-surface-hover);
  }

  .att-file-pill:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .att-file-name {
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .att-file-size {
    color: var(--text-muted);
    font-size: 11px;
  }
</style>
