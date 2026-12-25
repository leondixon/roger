<script lang="ts">
  import { untrack } from 'svelte';
  import {
    Check,
    ChevronDown,
    ExternalLink,
    Folder,
    Play,
    RotateCw,
    Square,
    Terminal,
    X
  } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import { terminalStore } from '../../stores/terminal.svelte';
  import {
    formatRunStatus,
    formatRunUrlLabel,
    needsRunConfirmation,
    pickPrimaryRunTarget,
    runTargetConfirmHeading,
    runTargetSourceBadge,
    safeRunHttpUrl
  } from '../../taskRunHelpers';
  import type { OrchTask, ResolvedRunTarget, TaskTestRun } from '../../types';
  import { Banner, Button, IconButton, Spinner } from '../ui';

  interface Props {
    task: OrchTask;
    targets: ResolvedRunTarget[];
    activeRun: TaskTestRun | null;
    starting?: boolean;
    startError?: string | null;
    confirmTarget?: ResolvedRunTarget | null;
    variant: 'pill' | 'strip';
    onTriggerTarget: (target: ResolvedRunTarget) => void;
    onConfirmRun: (opts: { target: ResolvedRunTarget; command: string; remember: boolean }) => void;
    onCancelConfirm: () => void;
    onOpenLogs?: () => void;
    onRestart?: () => void;
    onStop?: () => void;
    onDismiss?: () => void;
    onDismissError?: () => void;
  }

  let {
    task,
    targets,
    activeRun,
    starting = false,
    startError = null,
    confirmTarget = null,
    variant,
    onTriggerTarget,
    onConfirmRun,
    onCancelConfirm,
    onOpenLogs,
    onRestart,
    onStop,
    onDismiss,
    onDismissError
  }: Props = $props();

  let menuOpen = $state(false);
  let menuWrapEl = $state<HTMLDivElement | null>(null);
  let editableCommand = $state('');
  let rememberForProject = $state(false);

  const primaryTarget = $derived(pickPrimaryRunTarget(targets));
  const hasMultipleTargets = $derived(targets.length > 1);
  const liveSession = $derived(
    activeRun ? terminalStore.getSession(activeRun.terminal_id) : null
  );
  const effectiveRun = $derived.by(() => {
    if (!activeRun) return null;
    if (liveSession?.status === 'exited') {
      return {
        ...activeRun,
        status: 'exited',
        exit_code: liveSession.exit_code ?? activeRun.exit_code
      };
    }
    return activeRun;
  });
  const isRunning = $derived(effectiveRun?.status === 'running');
  const statusDisplay = $derived(formatRunStatus(effectiveRun, starting));
  const urlHref = $derived(safeRunHttpUrl(effectiveRun?.detected_url));
  const urlLabel = $derived(formatRunUrlLabel(effectiveRun?.detected_url));

  let lastConfirmKey: string | null = null;
  $effect(() => {
    const key = confirmTarget ? `${task.id}:${confirmTarget.id}:${confirmTarget.command}` : null;
    if (key === lastConfirmKey) return;
    lastConfirmKey = key;
    untrack(() => {
      editableCommand = confirmTarget?.command ?? '';
      rememberForProject = false;
    });
  });

  $effect(() => {
    if (!menuOpen) return;
    const handlePointerDown = (e: PointerEvent) => {
      if (menuWrapEl && !menuWrapEl.contains(e.target as Node)) {
        menuOpen = false;
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        menuOpen = false;
      }
    };
    window.addEventListener('pointerdown', handlePointerDown, true);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      window.removeEventListener('pointerdown', handlePointerDown, true);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  });

  function selectTarget(target: ResolvedRunTarget) {
    menuOpen = false;
    onTriggerTarget(target);
  }

  function submitConfirm() {
    if (!confirmTarget || starting) return;
    const trimmed = editableCommand.trim();
    if (!trimmed) return;
    onConfirmRun({
      target: confirmTarget,
      command: trimmed,
      remember: Boolean(task.project_id) && rememberForProject
    });
  }

  function handleConfirmKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      submitConfirm();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onCancelConfirm();
    }
  }
</script>

{#snippet splitPillControl(target: ResolvedRunTarget)}
  <div class="tr-split-wrap" bind:this={menuWrapEl}>
    <div class="tr-split" class:has-menu={hasMultipleTargets}>
      <button
        type="button"
        class="tr-split-main"
        title={`${target.label} (${runTargetSourceBadge(target.source)}): ${target.command}`}
        onclick={() => selectTarget(target)}
      >
        <Play size={12} aria-hidden="true" />
        <span class="tr-split-label">Run to test</span>
      </button>
      {#if hasMultipleTargets}
        <button
          type="button"
          class="tr-split-caret"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          aria-label="Choose run target"
          title="Choose run target"
          onclick={() => (menuOpen = !menuOpen)}
        >
          <ChevronDown size={11} aria-hidden="true" />
        </button>
      {/if}
    </div>

    {#if menuOpen && hasMultipleTargets}
      <div class="tr-menu" role="menu" aria-label="Run targets">
        {#each targets as item (item.id)}
          <button
            type="button"
            role="menuitem"
            class="tr-menu-item"
            title={item.cwd_rel ? `${item.command} (in ${item.cwd_rel})` : item.command}
            onclick={() => selectTarget(item)}
          >
            <span class="tr-menu-top">
              <span class="tr-menu-label">{item.label}</span>
              <span class="tr-source-tag" class:trusted={item.trusted}>
                {runTargetSourceBadge(item.source)}
              </span>
            </span>
            <span class="tr-menu-cmd">
              {item.command}{#if item.cwd_rel} · {item.cwd_rel}{/if}
            </span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/snippet}

{#if variant === 'pill'}
  {#if primaryTarget && !effectiveRun && !starting && !confirmTarget}
    {@render splitPillControl(primaryTarget)}
  {/if}
{:else if confirmTarget}
  <section class="tr-confirm" aria-label="Confirm run command">
    <div class="tr-confirm-head">
      <div class="tr-confirm-meta">
        <span class="tr-source-badge">{runTargetConfirmHeading(confirmTarget.source)}</span>
        <span class="tr-confirm-label">{confirmTarget.label}</span>
        {#if confirmTarget.cwd_rel}
          <span class="tr-cwd-chip" title={`Working directory: ${confirmTarget.cwd_rel}`}>
            <Folder size={10} aria-hidden="true" />
            <span>{confirmTarget.cwd_rel}</span>
          </span>
        {/if}
      </div>
      {#if !needsRunConfirmation(confirmTarget)}
        <span class="tr-trusted-note">Trusted repo command</span>
      {/if}
    </div>

    <div class="tr-confirm-row">
      <input
        type="text"
        class="tr-cmd-input"
        aria-label="Command to run"
        spellcheck="false"
        bind:value={editableCommand}
        disabled={starting}
        onkeydown={handleConfirmKeydown}
      />
    </div>

    <div class="tr-confirm-foot">
      {#if task.project_id}
        <label class="tr-remember">
          <input type="checkbox" bind:checked={rememberForProject} disabled={starting} />
          <span>Save to repo settings (one-click next time)</span>
        </label>
      {:else}
        <span></span>
      {/if}

      <div class="tr-confirm-actions">
        <Button size="xs" variant="ghost" disabled={starting} onclick={onCancelConfirm}>
          Cancel
        </Button>
        <Button
          size="xs"
          variant="primary"
          loading={starting}
          disabled={starting || !editableCommand.trim()}
          onclick={submitConfirm}
        >
          <Play size={11} aria-hidden="true" />
          Run now
        </Button>
      </div>
    </div>
  </section>
{:else if startError}
  <div class="tr-error-wrap">
    <Banner tone="error" compact role="alert" onDismiss={onDismissError}>
      {startError}
      {#snippet actions()}
        {#if primaryTarget}
          <Button size="xs" variant="secondary" onclick={() => selectTarget(primaryTarget)}>
            Retry
          </Button>
        {/if}
      {/snippet}
    </Banner>
  </div>
{:else if starting || effectiveRun}
  <div class="tr-strip" role="status">
    <div class="tr-strip-left">
      <span
        class="tr-status"
        class:running={statusDisplay.tone === 'running'}
        class:success={statusDisplay.tone === 'success'}
        class:error={statusDisplay.tone === 'error'}
      >
        {#if statusDisplay.tone === 'running' && starting && !effectiveRun}
          <Spinner size={10} />
        {:else if statusDisplay.tone === 'running'}
          <span class="tr-dot running" aria-hidden="true"></span>
        {:else if statusDisplay.tone === 'success'}
          <Check size={11} aria-hidden="true" />
        {:else}
          <span class="tr-dot error" aria-hidden="true"></span>
        {/if}
        <span>{statusDisplay.label}</span>
      </span>

      <span
        class="tr-run-name"
        title={effectiveRun ? `${effectiveRun.command} (${effectiveRun.cwd})` : 'Starting test run'}
      >
        {effectiveRun?.label ?? primaryTarget?.label ?? 'Test run'}
      </span>

      {#if urlHref && urlLabel}
        <button
          type="button"
          class="tr-url-btn"
          title={`Open ${urlHref}`}
          onclick={() => store.openExternalUrl(urlHref)}
        >
          <ExternalLink size={11} aria-hidden="true" />
          <span>{urlLabel}</span>
        </button>
      {/if}
    </div>

    <div class="tr-strip-actions">
      {#if effectiveRun && onOpenLogs}
        <button type="button" class="tr-strip-btn" title="Open live terminal logs" onclick={onOpenLogs}>
          <Terminal size={11} aria-hidden="true" />
          <span>Logs</span>
        </button>
      {/if}
      {#if onRestart && !starting}
        <button type="button" class="tr-strip-btn" title="Restart test run" onclick={onRestart}>
          <RotateCw size={11} aria-hidden="true" />
          <span>Restart</span>
        </button>
      {/if}
      {#if isRunning && onStop}
        <button
          type="button"
          class="tr-strip-btn danger"
          title="Stop running process"
          onclick={onStop}
        >
          <Square size={10} aria-hidden="true" />
          <span>Stop</span>
        </button>
      {:else if !isRunning && !starting && onDismiss}
        <IconButton
          size="xs"
          ariaLabel="Dismiss run status"
          title="Dismiss"
          onclick={onDismiss}
        >
          <X size={11} />
        </IconButton>
      {/if}
    </div>
  </div>
{:else if primaryTarget}
  <div class="tr-standalone">
    {@render splitPillControl(primaryTarget)}
  </div>
{/if}

<style>
  .tr-split-wrap {
    position: relative;
    display: inline-flex;
    flex: 0 0 auto;
  }

  .tr-split {
    display: inline-flex;
    align-items: stretch;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    overflow: hidden;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .tr-split:hover {
    border-color: var(--accent-border);
    background: var(--bg-surface-hover);
  }

  .tr-split-main,
  .tr-split-caret {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    border: 0;
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .tr-split-main {
    padding: 4px 9px;
  }

  .tr-split.has-menu .tr-split-main {
    padding-right: 7px;
  }

  .tr-split-caret {
    padding: 4px 6px;
    border-left: 1px solid var(--border-subtle);
    color: var(--text-muted);
  }

  .tr-split-main:hover,
  .tr-split-caret:hover {
    color: var(--text-strong);
    background: var(--bg-surface-hover);
  }

  .tr-split-main:focus-visible,
  .tr-split-caret:focus-visible,
  .tr-menu-item:focus-visible,
  .tr-url-btn:focus-visible,
  .tr-strip-btn:focus-visible,
  .tr-cmd-input:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .tr-split-label {
    white-space: nowrap;
  }

  .tr-menu {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 40;
    min-width: 260px;
    max-width: 360px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.28);
  }

  .tr-menu-item {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    padding: 6px 8px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    font: inherit;
    cursor: pointer;
  }

  .tr-menu-item:hover {
    background: var(--bg-surface-hover);
  }

  .tr-menu-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .tr-menu-label {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tr-source-tag {
    flex: 0 0 auto;
    padding: 1px 5px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
  }

  .tr-source-tag.trusted {
    border-color: var(--success-border);
    background: var(--success-soft);
    color: var(--success);
  }

  .tr-menu-cmd {
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tr-standalone {
    display: flex;
    align-items: center;
  }

  .tr-confirm {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 9px 11px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
  }

  .tr-confirm-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .tr-confirm-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .tr-source-badge {
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: var(--text-2xs);
    font-weight: 600;
  }

  .tr-confirm-label {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-primary);
  }

  .tr-cwd-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
  }

  .tr-trusted-note {
    font-size: var(--text-2xs);
    color: var(--success);
  }

  .tr-confirm-row {
    display: flex;
    align-items: center;
  }

  .tr-cmd-input {
    width: 100%;
    padding: 5px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .tr-confirm-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .tr-remember {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    color: var(--text-secondary);
    cursor: pointer;
    user-select: none;
  }

  .tr-confirm-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .tr-error-wrap {
    display: block;
  }

  .tr-strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 10px;
    min-height: 32px;
    padding: 4px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .tr-strip-left,
  .tr-strip-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .tr-strip-actions {
    margin-left: auto;
  }

  .tr-status {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 1px 7px;
    border-radius: 999px;
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 500;
    flex-shrink: 0;
  }

  .tr-status.running {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .tr-status.success {
    background: var(--success-soft);
    color: var(--success);
  }

  .tr-status.error {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .tr-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .tr-dot.running {
    background: var(--success);
  }

  .tr-dot.error {
    background: var(--danger);
  }

  .tr-run-name {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 240px;
  }

  .tr-url-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border: 1px solid var(--accent-border);
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
    color: var(--accent-text);
    font: inherit;
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    flex-shrink: 0;
  }

  .tr-url-btn:hover {
    color: var(--text-strong);
  }

  .tr-strip-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 7px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-2xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .tr-strip-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .tr-strip-btn.danger {
    border-color: var(--danger-border);
    background: var(--danger-soft);
    color: var(--danger);
  }

  .tr-strip-btn.danger:hover {
    border-color: var(--danger);
  }
</style>
