<script lang="ts">
  import { onDestroy } from 'svelte';
  import { Check, Copy, Download, ExternalLink, FolderOpen, X } from 'lucide-svelte';
  import { api, resolveAttachmentUrl } from '../../api';
  import {
    artifactSaveSource,
    canCopyArtifactImage,
    canOpenArtifactFile,
    createActionFeedback,
    saveArtifact,
    type ActionState
  } from '../../artifactSave';
  import { isVideoArtifact } from '../../orchestratorVideo';
  import { store } from '../../stores/app.svelte';
  import type { OrchArtifact } from '../../types';
  import { Button, IconButton } from '../ui';
  import { safeHttpUrl } from './helpers';

  interface Props {
    artifact: OrchArtifact;
  }

  // The parent keys this component by artifact id, so state never carries across artifacts.
  let { artifact }: Props = $props();

  const bridge = window.rogerDesktop;
  const downloadUrl = $derived(
    resolveAttachmentUrl(`/api/orchestrator/artifacts/${encodeURIComponent(artifact.id)}/download`)
  );
  const savable = $derived(artifactSaveSource(artifact) !== null);
  const copyableImage = $derived(Boolean(bridge?.copyImageFromUrl) && canCopyArtifactImage(artifact));
  const remoteImageUrl = $derived(
    artifact.kind === 'image' ? safeHttpUrl(artifact.content) : null
  );

  let saveState = $state<ActionState>({ status: 'idle' });
  let copyState = $state<ActionState>({ status: 'idle' });
  let fileState = $state<ActionState>({ status: 'idle' });
  const saveFeedback = createActionFeedback((next) => (saveState = next));
  const copyFeedback = createActionFeedback((next) => (copyState = next));
  const fileFeedback = createActionFeedback((next) => (fileState = next));
  onDestroy(() => {
    saveFeedback.dispose();
    copyFeedback.dispose();
    fileFeedback.dispose();
  });

  let diskPath = $state<string | null>(null);
  $effect(() => {
    const { id, kind, path } = artifact;
    if ((kind === 'url' && !isVideoArtifact(artifact)) || !path || !bridge?.showItemInFolder) return;
    void api
      .getOrchestratorArtifactContent(id)
      .then((file) => (diskPath = file.disk_path ?? null))
      .catch(() => {
        // No reachable file, so no file actions; Save reports the reason if clicked.
      });
  });

  function save() {
    void saveFeedback.run(async () => {
      const outcome = await saveArtifact(artifact, downloadUrl);
      if (outcome.status === 'canceled') return false;
      const { path } = outcome;
      const showItem = bridge?.showItemInFolder;
      if (path && showItem) {
        store.showToast(`Saved to ${path}`, {
          variant: 'success',
          actionLabel: bridge.platform === 'darwin' ? 'Show in Finder' : 'Show in folder',
          onAction: () => void showItem(path)
        });
      }
      return true;
    });
  }

  function copyImage() {
    void copyFeedback.run(async () => {
      const res = await bridge!.copyImageFromUrl!(downloadUrl);
      if (!res.copied) throw new Error(res.error || 'Copy failed');
      return true;
    });
  }

  function openFile(path: string) {
    void fileFeedback.run(async () => {
      const res = await bridge!.openPath!(path);
      if (!res.opened) throw new Error(res.error || 'Open failed');
      return false;
    });
  }

  const saveLabel = $derived(
    saveState.status === 'done' ? 'Saved' : saveState.status === 'failed' ? 'Save failed' : 'Save'
  );
  const copyLabel = $derived(
    copyState.status === 'done'
      ? 'Copied'
      : copyState.status === 'failed'
        ? 'Copy failed'
        : 'Copy image'
  );
</script>

{#if copyableImage}
  <Button
    size="xs"
    variant="ghost"
    title={copyState.status === 'failed' ? copyState.message : copyLabel}
    disabled={copyState.status === 'busy'}
    onclick={copyImage}
  >
    {#if copyState.status === 'done'}
      <Check size={12} aria-hidden="true" />
    {:else if copyState.status === 'failed'}
      <X size={12} aria-hidden="true" />
    {:else}
      <Copy size={12} aria-hidden="true" />
    {/if}
    <span aria-live="polite">{copyLabel}</span>
  </Button>
{/if}

{#if diskPath}
  {#if bridge?.openPath && canOpenArtifactFile(diskPath)}
    <IconButton
      size="xs"
      ariaLabel="Open externally"
      title={fileState.status === 'failed' ? fileState.message : 'Open externally'}
      onclick={() => openFile(diskPath!)}
    >
      {#if fileState.status === 'failed'}
        <X size={12} />
      {:else}
        <ExternalLink size={12} />
      {/if}
    </IconButton>
  {/if}
  <IconButton
    size="xs"
    ariaLabel={bridge?.platform === 'darwin' ? 'Reveal in Finder' : 'Show in folder'}
    onclick={() => void bridge?.showItemInFolder?.(diskPath!)}
  >
    <FolderOpen size={12} />
  </IconButton>
{:else if remoteImageUrl}
  <IconButton size="xs" ariaLabel="Open in browser" onclick={() => store.openExternalUrl(remoteImageUrl)}>
    <ExternalLink size={12} />
  </IconButton>
{/if}

{#if savable}
  <Button
    size="xs"
    variant="secondary"
    title={saveState.status === 'failed' ? saveState.message : 'Save to disk'}
    disabled={saveState.status === 'busy'}
    onclick={save}
  >
    {#if saveState.status === 'done'}
      <Check size={12} aria-hidden="true" />
    {:else if saveState.status === 'failed'}
      <X size={12} aria-hidden="true" />
    {:else}
      <Download size={12} aria-hidden="true" />
    {/if}
    <span aria-live="polite">{saveLabel}</span>
  </Button>
{/if}
