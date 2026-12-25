<script lang="ts">
  import { untrack } from 'svelte';
  import {
    ArrowLeft,
    Check,
    ExternalLink,
    Folder,
    RotateCw,
    Square,
    Terminal as TerminalIcon
  } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { terminalStore } from '../../stores/terminal.svelte';
  import {
    formatRunStatus,
    formatRunUrlLabel,
    formatShortRunCwd,
    runTargetSourceBadge,
    safeRunHttpUrl
  } from '../../taskRunHelpers';
  import type { OrchTask, TaskTestRun } from '../../types';
  import TerminalView from '../TerminalView.svelte';
  import { Button, EmptyState, Spinner } from '../ui';

  interface Props {
    task: OrchTask;
    run: TaskTestRun | null;
    starting?: boolean;
    stopping?: boolean;
    onBackToCard?: () => void;
    onRestart?: () => void;
    onStop?: () => void;
  }

  let {
    task,
    run,
    starting = false,
    stopping = false,
    onBackToCard,
    onRestart,
    onStop
  }: Props = $props();

  let loading = $state(false);
  let termViewRef = $state<ReturnType<typeof TerminalView> | undefined>();

  const session = $derived(run ? terminalStore.getSession(run.terminal_id) : null);
  const effectiveRun = $derived.by(() => {
    if (!run) return null;
    if (session?.status === 'exited') {
      return {
        ...run,
        status: 'exited',
        exit_code: session.exit_code ?? run.exit_code
      };
    }
    return run;
  });

  const isRunning = $derived(effectiveRun?.status === 'running');
  const statusDisplay = $derived(formatRunStatus(effectiveRun, starting));
  const shortCwd = $derived(formatShortRunCwd(effectiveRun?.cwd, effectiveRun?.cwd_rel));
  const urlHref = $derived(safeRunHttpUrl(effectiveRun?.detected_url));
  const urlLabel = $derived(formatRunUrlLabel(effectiveRun?.detected_url));

  $effect(() => {
    const taskId = task.id;
    const hasRun = Boolean(run);
    if (hasRun || starting) return;
    untrack(() => {
      loading = true;
      void orchestratorStore.loadTaskTestRun(taskId).finally(() => {
        loading = false;
      });
    });
  });

  function handleTerminalKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && isRunning) {
      e.stopPropagation();
    }
  }
</script>

<div class="tr-viewer">
  <div class="tr-subbar">
    <div class="tr-subbar-left">
      {#if effectiveRun}
        <span class="tr-source-pill">{runTargetSourceBadge(effectiveRun.source)}</span>
        <span class="tr-cmd-pill" title={effectiveRun.command}>{effectiveRun.command}</span>
        {#if shortCwd}
          <span class="tr-cwd-pill" title={effectiveRun.cwd}>
            <Folder size={11} aria-hidden="true" />
            <span>{shortCwd}</span>
          </span>
        {/if}
      {:else}
        <span class="tr-cmd-pill">{task.title}</span>
      {/if}
    </div>

    <div class="tr-subbar-right">
      {#if effectiveRun || starting}
        <span
          class="tr-status-pill"
          class:running={statusDisplay.tone === 'running'}
          class:success={statusDisplay.tone === 'success'}
          class:error={statusDisplay.tone === 'error'}
          role="status"
        >
          {#if statusDisplay.tone === 'running' && starting && !effectiveRun}
            <Spinner size={10} />
          {:else if statusDisplay.tone === 'running'}
            <span class="tr-dot running" aria-hidden="true"></span>
          {:else if statusDisplay.tone === 'success'}
            <Check size={11} aria-hidden="true" />
          {/if}
          <span>{statusDisplay.label}</span>
        </span>
      {/if}

      {#if urlHref && urlLabel}
        <button
          type="button"
          class="tr-action-btn accent"
          title={`Open ${urlHref}`}
          onclick={() => store.openExternalUrl(urlHref)}
        >
          <ExternalLink size={11} aria-hidden="true" />
          <span>{urlLabel}</span>
        </button>
      {/if}

      {#if effectiveRun && onRestart && !starting}
        <button
          type="button"
          class="tr-action-btn"
          title="Restart test run"
          onclick={onRestart}
        >
          <RotateCw size={11} aria-hidden="true" />
          <span>Restart</span>
        </button>
      {/if}

      {#if isRunning && onStop}
        <button
          type="button"
          class="tr-action-btn danger"
          disabled={stopping}
          title="Stop running process"
          onclick={onStop}
        >
          <Square size={10} aria-hidden="true" />
          <span>{stopping ? 'Stopping…' : 'Stop'}</span>
        </button>
      {/if}

      {#if onBackToCard}
        <button
          type="button"
          class="tr-action-btn"
          title="Close viewer and keep app running in the background"
          onclick={onBackToCard}
        >
          <ArrowLeft size={11} aria-hidden="true" />
          <span>Back to card</span>
        </button>
      {/if}
    </div>
  </div>

  {#if loading && !effectiveRun}
    <div class="tr-state">
      <Spinner size={14} label="Loading test run…" />
    </div>
  {:else if starting && !effectiveRun}
    <div class="tr-state">
      <Spinner size={14} label="Starting test run…" />
    </div>
  {:else if effectiveRun}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="tr-term-pane" onkeydown={handleTerminalKeydown}>
      <TerminalView
        bind:this={termViewRef}
        sessionId={effectiveRun.terminal_id}
        visible={true}
        autofocus
      />
    </div>
  {:else}
    <div class="tr-state">
      <EmptyState
        compact
        title="No active test run"
        description="Start a run command from the review card to stream live logs here."
      >
        {#snippet icon()}<TerminalIcon size={18} />{/snippet}
        {#snippet actions()}
          {#if onBackToCard}
            <Button size="xs" variant="secondary" onclick={onBackToCard}>
              <ArrowLeft size={11} aria-hidden="true" />
              Back to card
            </Button>
          {/if}
        {/snippet}
      </EmptyState>
    </div>
  {/if}
</div>

<style>
  .tr-viewer {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    min-width: 0;
    height: 100%;
    overflow: hidden;
    background: var(--bg-chat);
  }

  .tr-subbar {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 14px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
    flex-wrap: wrap;
  }

  .tr-subbar-left,
  .tr-subbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .tr-source-pill {
    flex: 0 0 auto;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
  }

  .tr-cmd-pill {
    max-width: 360px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-primary);
  }

  .tr-cwd-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 240px;
    padding: 2px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
  }

  .tr-cwd-pill span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tr-status-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .tr-status-pill.running {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .tr-status-pill.success {
    background: var(--success-soft);
    color: var(--success);
  }

  .tr-status-pill.error {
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

  .tr-action-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .tr-action-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .tr-action-btn.accent {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .tr-action-btn.danger {
    border-color: var(--danger-border);
    background: var(--danger-soft);
    color: var(--danger);
  }

  .tr-action-btn:disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }

  .tr-action-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .tr-term-pane {
    flex: 1;
    min-height: 0;
    min-width: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .tr-state {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
  }
</style>
