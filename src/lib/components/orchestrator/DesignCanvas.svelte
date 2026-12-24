<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import {
    Code,
    Copy,
    MapPin,
    MessageSquareText,
    Monitor,
    MousePointer2,
    Play,
    Save,
    Smartphone,
    Tablet,
    Undo2
  } from 'lucide-svelte';
  import { api } from '../../api';
  import {
    collectAnnotationFiles,
    compileDesignBundleToHtml,
    DESIGN_VIEWPORT_WIDTHS,
    formatAnnotationsForThreadPrompt,
    generateBridgeNonce,
    parseDesignContent,
    type DesignVariant,
    type DesignViewportPreset
  } from '../../designCanvas';
  import {
    createSandboxSession,
    HIDDEN_SANDBOX,
    type SandboxSession,
    type SandboxState
  } from '../../sandboxSession';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    Attachment,
    OrchArtifact,
    OrchArtifactAnnotation,
    OrchArtifactRevision,
    UpdateOrchAnnotationInput
  } from '../../types';
  import ArtifactAnnotationsRail from './ArtifactAnnotationsRail.svelte';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import SandboxStrip from './SandboxStrip.svelte';

  interface Props {
    artifact: OrchArtifact;
    rawContent: string;
    revisions?: OrchArtifactRevision[];
    annotations?: OrchArtifactAnnotation[];
    compareVersion?: number | null;
    onClearCompare?: () => void;
    onSaved?: (artifact: OrchArtifact) => void;
    onAnnotationsChange?: (annotations: OrchArtifactAnnotation[]) => void;
  }

  let {
    artifact,
    rawContent,
    revisions = [],
    annotations = [],
    compareVersion = null,
    onClearCompare,
    onSaved,
    onAnnotationsChange
  }: Props = $props();

  let iframeEl = $state<HTMLIFrameElement | null>(null);
  let bridgeNonce = $state(generateBridgeNonce());
  let previewUrl = $state<string | null>(null);
  let previewError = $state<string | null>(null);

  let mode = $state<'interact' | 'annotate'>('interact');
  let viewport = $state<DesignViewportPreset>('desktop');
  let liveEditOpen = $state(false);
  let annotationsOpen = $state(false);
  let editorDraft = $state('');
  let saving = $state(false);
  let sendingPins = $state(false);
  let selectedAnnotationId = $state<string | null>(null);
  let frameReady = $state(false);

  let variants = $state<DesignVariant[]>([]);
  let activeVariantId = $state<string>('default');

  interface PendingPin {
    variantId: string;
    selector: string;
    elementLabel: string;
    xPct: number;
    yPct: number;
  }
  let pendingPin = $state<PendingPin | null>(null);
  let pendingPinText = $state('');
  let droppingPin = $state(false);
  let pinInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let pinExtras = $state({ hasExtras: false, uploading: false });

  let sandbox = $state.raw<SandboxState>(HIDDEN_SANDBOX);
  let sandboxSession: SandboxSession | null = null;
  let connectedKey = '';
  let reapplyDraft = false;
  let previewRequest = 0;

  let liveApplyTimer: ReturnType<typeof setTimeout> | null = null;
  let lastArtifactId = '';
  let lastVersion = -1;
  let lastContent = '';

  const isDirty = $derived(liveEditOpen && editorDraft !== rawContent);
  const openCount = $derived(annotations.filter((a) => a.status === 'open').length);
  const compareRevision = $derived(
    compareVersion !== null
      ? (revisions.find((r) => r.version === compareVersion) ?? null)
      : null
  );

  const artifactId = $derived(artifact.id);
  const pinKey = $derived(`ann-pin:${artifact.id}`);
  const sandboxKey = $derived(
    sandbox.connection ? `${sandbox.connection.id}:${sandbox.connection.load}` : ''
  );

  // Declared before the preview effects so a new artifact never previews with the old sandbox.
  $effect(() => {
    const session = createSandboxSession({
      artifactId,
      onChange: (next) => (sandbox = next)
    });
    sandboxSession = session;
    sandbox = session.state;
    connectedKey = '';
    void untrack(() => session.init());
    return () => session.dispose();
  });

  // Reload the preview when it gains, loses or resets its sandbox.
  $effect(() => {
    const key = sandboxKey;
    if (key === connectedKey) return;
    connectedKey = key;
    untrack(() => {
      // A new nonce changes the URL, which also reloads a reset sandbox that kept its id.
      bridgeNonce = generateBridgeNonce();
      frameReady = false;
      reapplyDraft = isDirty;
      void refreshPreviewUrl();
    });
  });

  // Sync draft & parsed variants when switching artifact or saving a new version.
  $effect(() => {
    const id = artifact.id;
    const version = artifact.version ?? 1;
    const content = rawContent;
    // rawContent can arrive after the version bump, so it must trigger a resync on its own.
    if (id === lastArtifactId && version === lastVersion && content === lastContent) return;
    const switchedArtifact = id !== lastArtifactId;
    lastArtifactId = id;
    lastVersion = version;
    lastContent = content;
    untrack(() => {
      editorDraft = content;
      const parsed = parseDesignContent(content);
      variants = parsed.variants;
      if (switchedArtifact) {
        activeVariantId = parsed.variants[0]?.id ?? 'default';
        pendingPin = null;
        pendingPinText = '';
        selectedAnnotationId = null;
        bridgeNonce = generateBridgeNonce();
        if (annotations.some((a) => a.status === 'open')) {
          annotationsOpen = true;
        }
      } else if (
        parsed.variants.length > 0 &&
        !parsed.variants.some((v) => v.id === activeVariantId)
      ) {
        activeVariantId = parsed.variants[0].id;
      }
      void refreshPreviewUrl();
    });
  });

  async function refreshPreviewUrl() {
    const request = ++previewRequest;
    previewError = null;
    try {
      const url = await api.orchestratorArtifactPreviewUrl(artifact.id, {
        variant: activeVariantId !== 'default' ? activeVariantId : null,
        nonce: bridgeNonce,
        mode,
        version: artifact.version ?? 1,
        sandbox: sandbox.connection?.id
      });
      if (request === previewRequest) previewUrl = url;
    } catch (err: unknown) {
      if (request !== previewRequest) return;
      previewError = err instanceof Error ? err.message : 'Failed to build design preview URL';
    }
  }

  function postToFrame(payload: Record<string, unknown>) {
    const win = iframeEl?.contentWindow;
    if (!win) return;
    win.postMessage({ ...payload, nonce: bridgeNonce }, '*');
  }

  function syncPinsToFrame() {
    const ordered = annotations
      .filter((a) => a.kind === 'pin' && a.status !== 'resolved')
      .map((a, idx) => ({
        id: a.id,
        number: idx + 1,
        variant_id: a.variant_id,
        selector: a.selector,
        element_label: a.element_label,
        x_pct: a.x_pct,
        y_pct: a.y_pct,
        body: a.body,
        status: a.status
      }));
    postToFrame({
      type: 'roger:sync-pins',
      pins: ordered,
      selectedPinId: selectedAnnotationId
    });
  }

  $effect(() => {
    void frameReady;
    void annotations;
    void selectedAnnotationId;
    void activeVariantId;
    if (!frameReady) return;
    untrack(() => syncPinsToFrame());
  });

  $effect(() => {
    void mode;
    if (!frameReady) return;
    untrack(() => postToFrame({ type: 'roger:set-mode', mode }));
  });

  // Listen to verified bridge messages from the sandboxed preview iframe.
  $effect(() => {
    const handleMessage = (event: MessageEvent) => {
      if (iframeEl && event.source !== iframeEl.contentWindow) return;
      const data = event.data;
      if (!data || typeof data !== 'object') return;
      if ((data as { nonce?: string }).nonce !== bridgeNonce) return;

      const msg = data as Record<string, unknown>;
      switch (msg.type) {
        case 'roger:ready': {
          frameReady = true;
          const incomingVariants = msg.variants;
          if (Array.isArray(incomingVariants) && incomingVariants.length > 0) {
            variants = incomingVariants.map((v, idx) => {
              const obj = v as { id?: string; label?: string };
              return {
                id: obj.id || `variant-${idx + 1}`,
                label: obj.label || `Variant ${idx + 1}`
              };
            });
          }
          if (typeof msg.activeVariantId === 'string' && msg.activeVariantId) {
            activeVariantId = msg.activeVariantId;
          }
          postToFrame({ type: 'roger:set-mode', mode });
          syncPinsToFrame();
          // Applying the draft posts `ready` again, so clear the flag first.
          if (reapplyDraft) {
            reapplyDraft = false;
            handleEditorInput(editorDraft);
          }
          break;
        }
        case 'roger:variant-changed': {
          if (typeof msg.activeVariantId === 'string' && msg.activeVariantId) {
            activeVariantId = msg.activeVariantId;
            syncPinsToFrame();
          }
          break;
        }
        case 'roger:pin-click': {
          pendingPin = {
            variantId: typeof msg.variantId === 'string' ? msg.variantId : activeVariantId,
            selector: typeof msg.selector === 'string' ? msg.selector : '',
            elementLabel: typeof msg.elementLabel === 'string' ? msg.elementLabel : 'Element',
            xPct: typeof msg.xPct === 'number' ? msg.xPct : 50,
            yPct: typeof msg.yPct === 'number' ? msg.yPct : 50
          };
          pendingPinText = '';
          store.clearPendingAttachments(pinKey);
          requestAnimationFrame(() => pinInput?.focus());
          break;
        }
        case 'roger:pin-select': {
          if (typeof msg.pinId === 'string') {
            selectedAnnotationId = msg.pinId;
            annotationsOpen = true;
          }
          break;
        }
      }
    };
    window.addEventListener('message', handleMessage);
    return () => window.removeEventListener('message', handleMessage);
  });

  // Live HTML/CSS edit debounce pushed into iframe without reloading.
  function handleEditorInput(val: string) {
    editorDraft = val;
    if (liveApplyTimer) clearTimeout(liveApplyTimer);
    liveApplyTimer = setTimeout(() => {
      postToFrame({
        type: 'roger:apply-live-html',
        html: compileDesignBundleToHtml(val) ?? val,
        variantId: activeVariantId
      });
    }, 180);
  }

  onDestroy(() => {
    if (liveApplyTimer) clearTimeout(liveApplyTimer);
  });

  function selectVariant(variantId: string) {
    activeVariantId = variantId;
    pendingPin = null;
    postToFrame({ type: 'roger:set-variant', variantId });
  }

  function setCanvasMode(next: 'interact' | 'annotate') {
    mode = next;
    pendingPin = null;
    if (next === 'annotate') {
      annotationsOpen = true;
    }
  }

  async function saveDesign() {
    if (saving || !isDirty) return;
    saving = true;
    try {
      const res = await orchestratorStore.updateArtifact(artifact.id, {
        content: editorDraft,
        summary: 'Live edited design canvas'
      });
      onSaved?.(res.artifact);
      const syncMsg = res.file_synced
        ? `Saved v${res.artifact.version ?? 1} & synced to file`
        : `Saved design revision v${res.artifact.version ?? 1}`;
      store.showToast(syncMsg, { variant: 'success' });
      if (res.file_sync_error) {
        store.showErrorToast(`File sync skipped: ${res.file_sync_error}`);
      }
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to save design');
    } finally {
      saving = false;
    }
  }

  function discardEdits() {
    editorDraft = rawContent;
    postToFrame({
      type: 'roger:apply-live-html',
      html: compileDesignBundleToHtml(rawContent) ?? rawContent,
      variantId: activeVariantId
    });
  }

  function handleKeydown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      if (isDirty) {
        e.preventDefault();
        void saveDesign();
      }
    }
  }

  function cancelPendingPin() {
    pendingPin = null;
    pendingPinText = '';
    store.clearPendingAttachments(pinKey);
  }

  async function submitPendingPin() {
    if (!pendingPin || !pinInput || droppingPin) return;
    const { text, attachments, uploading } = pinInput.getPayload();
    if (uploading || (!text && attachments.length === 0)) return;
    const key = pinKey;
    droppingPin = true;
    try {
      const created = await api.createOrchestratorArtifactAnnotation(artifact.id, {
        kind: 'pin',
        body: text,
        attachments,
        variant_id: pendingPin.variantId,
        selector: pendingPin.selector || null,
        element_label: pendingPin.elementLabel || null,
        x_pct: pendingPin.xPct,
        y_pct: pendingPin.yPct,
        viewport
      });
      store.clearPendingAttachments(key);
      onAnnotationsChange?.([...annotations, created]);
      selectedAnnotationId = created.id;
      annotationsOpen = true;
      pendingPin = null;
      pendingPinText = '';
      store.showToast('Pinned annotation added');
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to add pin');
    } finally {
      droppingPin = false;
    }
  }

  async function createGeneralNote(body: string, attachments: Attachment[]) {
    try {
      const created = await api.createOrchestratorArtifactAnnotation(artifact.id, {
        kind: 'text',
        body,
        attachments,
        variant_id: activeVariantId !== 'default' ? activeVariantId : null,
        viewport
      });
      onAnnotationsChange?.([...annotations, created]);
      selectedAnnotationId = created.id;
      return true;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to add note');
      return false;
    }
  }

  async function updateAnnotation(id: string, patch: UpdateOrchAnnotationInput) {
    try {
      const updated = await api.updateOrchestratorAnnotation(id, patch);
      onAnnotationsChange?.(annotations.map((a) => (a.id === id ? updated : a)));
      return true;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to update annotation');
      return false;
    }
  }

  async function deleteAnnotation(id: string) {
    try {
      await api.deleteOrchestratorAnnotation(id);
      onAnnotationsChange?.(annotations.filter((a) => a.id !== id));
      if (selectedAnnotationId === id) selectedAnnotationId = null;
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to delete annotation');
    }
  }

  function focusAnnotation(ann: OrchArtifactAnnotation) {
    selectedAnnotationId = ann.id;
    if (ann.kind === 'pin') {
      if (ann.variant_id && ann.variant_id !== activeVariantId && variants.some((v) => v.id === ann.variant_id)) {
        activeVariantId = ann.variant_id;
        postToFrame({ type: 'roger:set-variant', variantId: ann.variant_id });
        setTimeout(() => postToFrame({ type: 'roger:focus-pin', pinId: ann.id }), 80);
      } else {
        postToFrame({ type: 'roger:focus-pin', pinId: ann.id });
      }
    }
  }

  async function sendAnnotationsToThread(openAnns: OrchArtifactAnnotation[]) {
    if (sendingPins || openAnns.length === 0) return;
    sendingPins = true;
    try {
      const prompt = formatAnnotationsForThreadPrompt({
        artifact,
        annotations: openAnns,
        includeUserEdits: Boolean(artifact.edited_by_user)
      });
      await orchestratorStore.sendTaskFollowup(
        artifact.task_id,
        prompt,
        collectAnnotationFiles(openAnns)
      );
      const refreshed = await api.markOrchestratorArtifactAnnotationsSent(
        artifact.id,
        openAnns.map((a) => a.id)
      );
      onAnnotationsChange?.(refreshed);
      store.showToast(
        `Sent ${openAnns.length} ${openAnns.length === 1 ? 'annotation' : 'annotations'} to thread`,
        { variant: 'success' }
      );
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : 'Failed to send annotations to thread',
        { autoFix: false }
      );
    } finally {
      sendingPins = false;
    }
  }

  async function copySource() {
    try {
      await navigator.clipboard.writeText(liveEditOpen ? editorDraft : rawContent);
      store.showToast('Copied HTML');
    } catch {
      store.showErrorToast('Copy failed');
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="dc-root" onkeydown={handleKeydown}>
  <div class="dc-subbar" role="toolbar" aria-label="Design canvas controls">
    <div class="dc-group">
      {#if variants.length > 1}
        <div class="dc-seg" role="tablist" aria-label="Prototype variants">
          {#each variants as v (v.id)}
            <button
              type="button"
              role="tab"
              aria-selected={activeVariantId === v.id}
              class="dc-seg-btn"
              class:active={activeVariantId === v.id}
              title={v.description ?? v.label}
              onclick={() => selectVariant(v.id)}
            >
              {v.label}
            </button>
          {/each}
        </div>
      {/if}

      <div class="dc-seg" role="group" aria-label="Canvas interaction mode">
        <button
          type="button"
          class="dc-seg-btn"
          class:active={mode === 'interact'}
          aria-pressed={mode === 'interact'}
          onclick={() => setCanvasMode('interact')}
        >
          <MousePointer2 size={12} aria-hidden="true" />
          <span>Interact</span>
        </button>
        <button
          type="button"
          class="dc-seg-btn"
          class:annotate={mode === 'annotate'}
          aria-pressed={mode === 'annotate'}
          onclick={() => setCanvasMode('annotate')}
        >
          <MapPin size={12} aria-hidden="true" />
          <span>Annotate</span>
        </button>
      </div>
    </div>

    <div class="dc-group">
      <div class="dc-seg" role="group" aria-label="Viewport presets">
        <button
          type="button"
          class="dc-seg-btn"
          class:active={viewport === 'desktop'}
          aria-label="Desktop viewport"
          title="Desktop (100%)"
          onclick={() => (viewport = 'desktop')}
        >
          <Monitor size={12} aria-hidden="true" />
        </button>
        <button
          type="button"
          class="dc-seg-btn"
          class:active={viewport === 'tablet'}
          aria-label="Tablet viewport"
          title="Tablet (768px)"
          onclick={() => (viewport = 'tablet')}
        >
          <Tablet size={12} aria-hidden="true" />
        </button>
        <button
          type="button"
          class="dc-seg-btn"
          class:active={viewport === 'mobile'}
          aria-label="Mobile viewport"
          title="Mobile (390px)"
          onclick={() => (viewport = 'mobile')}
        >
          <Smartphone size={12} aria-hidden="true" />
        </button>
      </div>

      {#if !sandbox.connection && (sandbox.phase === 'idle' || sandbox.phase === 'starting')}
        <button
          type="button"
          class="dc-btn"
          disabled={sandbox.phase === 'starting'}
          title="Connect this mock to a throwaway copy of Roger with made-up data"
          onclick={() => void sandboxSession?.start()}
        >
          <Play size={12} aria-hidden="true" />
          <span>Try it live</span>
        </button>
      {/if}

      <button
        type="button"
        class="dc-btn"
        class:active={liveEditOpen}
        aria-pressed={liveEditOpen}
        onclick={() => (liveEditOpen = !liveEditOpen)}
      >
        <Code size={12} aria-hidden="true" />
        <span>Live Edit</span>
      </button>

      {#if liveEditOpen}
        {#if isDirty}
          <button
            type="button"
            class="dc-btn"
            title="Discard unsaved changes"
            onclick={discardEdits}
          >
            <Undo2 size={12} aria-hidden="true" />
            <span>Discard</span>
          </button>
        {/if}
        <button
          type="button"
          class="dc-btn primary"
          disabled={!isDirty || saving}
          title="Save as new revision (⌘S)"
          onclick={() => void saveDesign()}
        >
          <Save size={12} aria-hidden="true" />
          <span>{saving ? 'Saving…' : isDirty ? 'Save*' : 'Saved'}</span>
        </button>
      {/if}

      <button
        type="button"
        class="dc-btn"
        aria-label="Copy HTML source"
        title="Copy HTML"
        onclick={() => void copySource()}
      >
        <Copy size={12} aria-hidden="true" />
      </button>

      <button
        type="button"
        class="dc-btn"
        class:active={annotationsOpen}
        aria-pressed={annotationsOpen}
        onclick={() => (annotationsOpen = !annotationsOpen)}
      >
        <MessageSquareText size={12} aria-hidden="true" />
        <span>{openCount > 0 ? `Pins (${openCount})` : 'Pins'}</span>
      </button>
    </div>
  </div>

  <SandboxStrip
    {sandbox}
    onReset={() => void sandboxSession?.reset()}
    onStop={() => void sandboxSession?.stop()}
    onRetry={() => void sandboxSession?.start()}
    onDismiss={() => sandboxSession?.dismiss()}
  />

  {#if compareRevision}
    <div class="dc-compare-bar" role="status">
      <span>
        Comparing <strong>v{compareRevision.version}</strong> ({compareRevision.author === 'user' ? 'You' : 'Agent'}) against current <strong>v{artifact.version ?? 1}</strong>
      </span>
      <button type="button" class="dc-compare-close" onclick={() => onClearCompare?.()}>
        Close compare
      </button>
    </div>
  {/if}

  <div class="dc-workspace">
    {#if liveEditOpen}
      <div class="dc-editor">
        <div class="dc-pane-head">
          <span>HTML / CSS Source</span>
          <span class="dc-mono">{isDirty ? 'Unsaved edits' : `v${artifact.version ?? 1}`}</span>
        </div>
        <textarea
          class="dc-code"
          value={editorDraft}
          spellcheck="false"
          aria-label="Design HTML and CSS editor"
          oninput={(e) => handleEditorInput(e.currentTarget.value)}
        ></textarea>
      </div>
    {/if}

    <div class="dc-stage">
      {#if compareRevision}
        <div class="dc-diff-split">
          <div class="dc-diff-col">
            <div class="dc-pane-head">v{compareRevision.version} · Previous</div>
            <pre class="dc-diff-pre selectable">{compareRevision.content ?? ''}</pre>
          </div>
          <div class="dc-diff-col">
            <div class="dc-pane-head">v{artifact.version ?? 1} · Current</div>
            <pre class="dc-diff-pre selectable">{liveEditOpen ? editorDraft : rawContent}</pre>
          </div>
        </div>
      {:else if previewError}
        <div class="dc-error">{previewError}</div>
      {:else if previewUrl}
        <div class="dc-frame-shell" style:width={DESIGN_VIEWPORT_WIDTHS[viewport]}>
          <iframe
            bind:this={iframeEl}
            title={artifact.title}
            sandbox="allow-scripts"
            src={previewUrl}
            class="dc-iframe"
          ></iframe>
        </div>
      {/if}

      {#if pendingPin}
        <div class="dc-pin-composer" role="dialog" aria-label="Add spatial annotation pin">
          <div class="dc-pin-meta">
            <MapPin size={12} aria-hidden="true" />
            <span class="dc-pin-label" title={pendingPin.selector}>
              {pendingPin.elementLabel}
            </span>
          </div>
          <OrchestratorFollowupInput
            bind:this={pinInput}
            id={`ann-pin-${artifact.id}`}
            draftKey={pinKey}
            bind:value={pendingPinText}
            variant="note"
            ariaLabel="Describe the change you want on this element…"
            placeholder="Describe the change you want on this element…"
            showSend={false}
            submitOn="mod-enter"
            onSubmit={() => void submitPendingPin()}
            onEscape={() => (pendingPin = null)}
            onExtrasChange={(info) => (pinExtras = info)}
          />
          <div class="dc-pin-actions">
            <button type="button" class="dc-btn" onclick={cancelPendingPin}>
              Cancel
            </button>
            <button
              type="button"
              class="dc-btn amber"
              disabled={droppingPin ||
                pinExtras.uploading ||
                (!pendingPinText.trim() && !pinExtras.hasExtras)}
              onclick={() => void submitPendingPin()}
            >
              {droppingPin ? 'Dropping…' : 'Drop Pin'}
            </button>
          </div>
        </div>
      {/if}
    </div>

    {#if annotationsOpen}
      <ArtifactAnnotationsRail
        {artifact}
        {annotations}
        {selectedAnnotationId}
        sending={sendingPins}
        hint={mode === 'annotate'
          ? 'Click any element in the prototype to drop a numbered pin.'
          : 'Switch to Annotate mode to drop spatial pins directly on elements.'}
        onSelect={focusAnnotation}
        onCreateNote={createGeneralNote}
        onUpdate={updateAnnotation}
        onDelete={deleteAnnotation}
        onSendToThread={sendAnnotationsToThread}
        onClose={() => (annotationsOpen = false)}
      />
    {/if}
  </div>
</div>

<style>
  .dc-root {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-chat);
    overflow: hidden;
  }

  .dc-subbar {
    flex: 0 0 auto;
    min-height: 40px;
    padding: 5px 12px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
  }

  .dc-group {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .dc-seg {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    background: var(--bg-chat);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
  }

  .dc-seg-btn {
    height: 24px;
    padding: 0 9px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .dc-seg-btn:hover {
    color: var(--text-primary);
  }

  .dc-seg-btn.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .dc-seg-btn.annotate {
    background: color-mix(in srgb, var(--roger-amber) 18%, transparent);
    color: var(--roger-amber);
  }

  .dc-btn {
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-chat);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .dc-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
  }

  .dc-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .dc-btn.primary {
    background: var(--accent-color);
    border-color: transparent;
    color: var(--text-on-accent);
  }

  .dc-btn.amber {
    background: var(--roger-amber);
    border-color: transparent;
    color: #141210;
    font-weight: 600;
  }

  .dc-btn:disabled {
    opacity: 0.48;
    cursor: default;
  }

  .dc-compare-bar {
    flex: 0 0 auto;
    padding: 6px 14px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-subtle);
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .dc-compare-close {
    padding: 3px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }

  .dc-workspace {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .dc-editor {
    flex: 0 0 40%;
    max-width: 560px;
    min-width: 280px;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--border-subtle);
    background: var(--bg-sidebar);
  }

  .dc-pane-head {
    flex: 0 0 auto;
    height: 30px;
    padding: 0 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    border-bottom: 1px solid var(--border-subtle);
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 600;
  }

  .dc-mono {
    font-family: var(--font-mono);
    font-weight: 500;
  }

  .dc-code {
    flex: 1 1 0;
    width: 100%;
    resize: none;
    border: none;
    padding: 14px;
    background: var(--bg-chat);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.6;
    outline: none;
  }

  .dc-stage {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    position: relative;
    display: flex;
    justify-content: center;
    overflow: auto;
    padding: 16px;
    background:
      radial-gradient(circle at 1px 1px, rgba(255, 255, 255, 0.05) 1px, transparent 0) 0 0 / 20px 20px,
      var(--bg-chat);
  }

  .dc-frame-shell {
    height: 100%;
    min-height: 360px;
    max-width: 100%;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: #ffffff;
    overflow: hidden;
    transition: width 160ms var(--ease-out);
  }

  .dc-iframe {
    width: 100%;
    flex: 1 1 0;
    border: none;
    background: #ffffff;
  }

  .dc-diff-split {
    width: 100%;
    height: 100%;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }

  .dc-diff-col {
    min-width: 0;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    overflow: hidden;
  }

  .dc-diff-pre {
    flex: 1 1 0;
    margin: 0;
    padding: 12px;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .dc-error {
    margin: auto;
    color: var(--danger);
    font-size: var(--text-sm);
  }

  .dc-pin-composer {
    position: absolute;
    bottom: 20px;
    left: 50%;
    transform: translateX(-50%);
    width: min(380px, calc(100% - 32px));
    padding: 12px;
    background: var(--bg-elevated);
    border: 1px solid var(--roger-amber);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-modal);
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: var(--z-popover);
  }

  .dc-pin-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--roger-amber);
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .dc-pin-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dc-pin-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
</style>
