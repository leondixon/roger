<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import {
    Check,
    Folder,
    Play,
    RotateCw,
    Square,
    Terminal as TerminalIcon,
    X
  } from 'lucide-svelte';
  import { api } from '../../api';
  import { highlightDiffLine } from '../../highlight';
  import {
    buildManualRunCommand,
    formatCwdShort,
    formatCwdSourceLabel,
    formatScriptExitStatus,
    resolveShellInterpreter
  } from '../../orchestratorShellScript';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { terminalStore } from '../../stores/terminal.svelte';
  import type { OrchArtifact } from '../../types';
  import TerminalView from '../TerminalView.svelte';
  import { Banner, Button, CopyButton, IconButton, SegmentedControl, Spinner } from '../ui';

  export interface ShellRunState {
    sessionId: string | null;
    starting: boolean;
    running: boolean;
    exitCode: number | null;
  }

  interface Props {
    artifact: OrchArtifact;
    content: string;
    displayPath: string;
    diskPath?: string | null;
    truncated?: boolean;
    onBackToCard?: () => void;
    onRunStateChange?: (state: ShellRunState) => void;
  }

  let {
    artifact,
    content,
    displayPath,
    diskPath = null,
    truncated = false,
    onBackToCard,
    onRunStateChange
  }: Props = $props();

  type ViewTab = 'script' | 'terminal';

  let activeTab = $state<ViewTab>('script');
  let sessionId = $state<string | null>(null);
  let starting = $state(false);
  let startError = $state<string | null>(null);
  let resolvedCwd = $state<string | null>(null);
  let cwdSource = $state<string | null>(null);
  let runInterpreter = $state<string | null>(null);
  let termViewRef = $state<ReturnType<typeof TerminalView> | undefined>();
  let runSeq = 0;

  const session = $derived(sessionId ? terminalStore.getSession(sessionId) : null);
  const isRunning = $derived(session?.status === 'running');
  const exitCode = $derived(session?.exit_code ?? null);
  const hasTerminalSession = $derived(Boolean(sessionId || starting || startError));

  const interpreter = $derived(
    runInterpreter ?? resolveShellInterpreter(content, diskPath ?? artifact.path ?? artifact.title)
  );
  const manualCommand = $derived(buildManualRunCommand(diskPath ?? artifact.path, interpreter));
  const rawLines = $derived(content.replace(/\r\n/g, '\n').split('\n'));
  const highlightedLines = $derived(rawLines.map((line) => highlightDiffLine(line, 'bash')));
  const exitStatus = $derived(
    starting
      ? { tone: 'running' as const, label: 'Starting…' }
      : formatScriptExitStatus(session?.status, exitCode)
  );
  const displayCwd = $derived(formatCwdShort(session?.cwd ?? resolvedCwd));
  const fullCwd = $derived(session?.cwd ?? resolvedCwd ?? '');

  // Track artifact switches: tear down previous artifact's PTY cleanly and reset local view state.
  let lastArtifactId = untrack(() => artifact.id);
  $effect(() => {
    const nextId = artifact.id;
    if (nextId === lastArtifactId) return;
    lastArtifactId = nextId;
    untrack(() => {
      const prevSid = sessionId;
      runSeq++;
      sessionId = null;
      starting = false;
      startError = null;
      resolvedCwd = null;
      cwdSource = null;
      runInterpreter = null;
      activeTab = 'script';
      if (prevSid) {
        void terminalStore.closeSession(prevSid);
      }
    });
  });

  // Notify parent inspector header of run state changes.
  $effect(() => {
    onRunStateChange?.({
      sessionId,
      starting,
      running: isRunning,
      exitCode
    });
  });

  // Record exit code on the orchestrator store so returning to the Decision Card reflects clean runs.
  $effect(() => {
    if (session?.status === 'exited' && exitCode !== null) {
      orchestratorStore.recordArtifactScriptExit(artifact.id, exitCode);
    }
  });

  // Bubble-phase guard: while the script is running and xterm has focus, let xterm process Escape
  // first and then stop it from bubbling to App.svelte's global Escape-closes-modal handler.
  function handleTerminalKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && isRunning) {
      e.stopPropagation();
    }
  }

  onDestroy(() => {
    const sid = sessionId;
    sessionId = null;
    if (sid) {
      void terminalStore.closeSession(sid);
    }
  });

  export async function runInTerminal(opts?: { reuseCwd?: boolean }) {
    if (starting) return;
    const seq = ++runSeq;
    const prevSid = sessionId;
    starting = true;
    startError = null;
    activeTab = 'terminal';

    if (prevSid) {
      sessionId = null;
      void terminalStore.closeSession(prevSid);
    }

    try {
      const res = await api.runOrchestratorArtifactInTerminal(artifact.id, {
        cwd: opts?.reuseCwd && resolvedCwd ? resolvedCwd : undefined,
        skip_helium: Boolean(opts?.reuseCwd && resolvedCwd),
        cols: 100,
        rows: 28
      });
      if (seq !== runSeq) {
        void terminalStore.closeSession(res.session.id);
        return;
      }
      terminalStore.registerSession(res.session);
      sessionId = res.session.id;
      resolvedCwd = res.session.cwd;
      cwdSource = res.cwd_source;
      runInterpreter = res.interpreter;
    } catch (e: unknown) {
      if (seq !== runSeq) return;
      startError = e instanceof Error ? e.message : 'Failed to start embedded terminal';
    } finally {
      if (seq === runSeq) {
        starting = false;
      }
    }
  }

  function stopScript() {
    if (!sessionId || !isRunning) return;
    // Send Ctrl+C first so scripts with traps clean up gracefully, then terminate if needed.
    terminalStore.sendInput(sessionId, '\x03');
  }

  function killAndCloseTerminal() {
    runSeq++;
    const sid = sessionId;
    sessionId = null;
    starting = false;
    startError = null;
    activeTab = 'script';
    if (sid) {
      void terminalStore.closeSession(sid);
    }
  }

  const tabOptions = $derived([
    { value: 'script' as const, label: 'Script source' },
    {
      value: 'terminal' as const,
      label: 'Terminal',
      badge: starting
        ? '…'
        : isRunning
          ? '●'
          : exitCode === 0
            ? '✓'
            : exitCode !== null
              ? `!`
              : undefined
    }
  ]);
</script>

<div class="sh-viewer">
  {#if hasTerminalSession}
    <div class="sh-subbar">
      <div class="sh-subbar-left">
        <SegmentedControl
          size="xs"
          role="group"
          ariaLabel="Switch between script source and embedded terminal"
          options={tabOptions}
          value={activeTab}
          onChange={(next) => {
            activeTab = next;
            if (next === 'terminal') {
              requestAnimationFrame(() => termViewRef?.focus());
            }
          }}
        />
        {#if displayCwd}
          <span
            class="sh-cwd-pill"
            title={`${formatCwdSourceLabel(cwdSource)}: ${fullCwd}`}
          >
            <Folder size={11} aria-hidden="true" />
            <span>{displayCwd}</span>
          </span>
        {/if}
      </div>

      <div class="sh-subbar-right">
        {#if !startError}
          <span
            class="sh-status-pill"
            class:running={exitStatus.tone === 'running'}
            class:success={exitStatus.tone === 'success'}
            class:error={exitStatus.tone === 'error'}
            role="status"
          >
            {#if exitStatus.tone === 'running'}
              <Spinner size={10} />
            {/if}
            <span>{exitStatus.label}</span>
          </span>
        {/if}

        {#if isRunning}
          <button
            type="button"
            class="sh-action-btn danger"
            title="Send Ctrl+C to stop running script"
            onclick={stopScript}
          >
            <Square size={11} aria-hidden="true" />
            <span>Stop</span>
          </button>
        {:else if !starting}
          <button
            type="button"
            class="sh-action-btn"
            title="Run script again in a fresh terminal"
            onclick={() => void runInTerminal({ reuseCwd: true })}
          >
            <RotateCw size={11} aria-hidden="true" />
            <span>Re-run</span>
          </button>
        {/if}

        {#if !isRunning && !starting && exitCode === 0 && onBackToCard}
          <button
            type="button"
            class="sh-action-btn success"
            title="Return to Decision Card to confirm your choice"
            onclick={onBackToCard}
          >
            <Check size={12} aria-hidden="true" />
            <span>Done — back to card</span>
          </button>
        {/if}

        <IconButton
          size="xs"
          ariaLabel="Close embedded terminal"
          title="Close terminal"
          onclick={killAndCloseTerminal}
        >
          <X size={12} />
        </IconButton>
      </div>
    </div>
  {/if}

  <div class="sh-panes">
    <!-- Script Source Pane -->
    <div class="sh-source-pane" class:is-hidden={hasTerminalSession && activeTab !== 'script'}>
      <div class="sh-source-meta">
        <div class="sh-source-meta-left">
          <span class="sh-lang-tag">
            <TerminalIcon size={11} aria-hidden="true" />
            <span>Shell ({interpreter})</span>
          </span>
          <span class="sh-meta-path" title={displayPath}>{displayPath}</span>
          <span class="sh-meta-count">{rawLines.length} {rawLines.length === 1 ? 'line' : 'lines'}</span>
        </div>

        <div class="sh-source-meta-right">
          {#if !hasTerminalSession}
            <span class="sh-safety-note">Click Run in Terminal to execute — never auto-runs</span>
          {/if}
          {#if manualCommand}
            <CopyButton
              text={manualCommand}
              ariaLabel="Copy command"
              title={manualCommand}
              label="Copy command"
            />
          {/if}
        </div>
      </div>

      {#if truncated}
        <div class="sh-notice">Preview truncated to the first 512 KB of the script.</div>
      {/if}

      <div class="sh-code-wrap" role="region" aria-label={`Shell script: ${artifact.title}`}>
        {#each highlightedLines as html, idx (idx)}
          <div class="sh-code-line">
            <span class="sh-ln" aria-hidden="true">{idx + 1}</span>
            <code class="sh-lc selectable">{@html html || '&nbsp;'}</code>
          </div>
        {/each}
      </div>
    </div>

    <!-- Embedded Terminal Pane (kept mounted once started so tab toggles never drop PTY output) -->
    {#if hasTerminalSession}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="sh-terminal-pane"
        class:is-hidden={activeTab !== 'terminal'}
        onkeydown={handleTerminalKeydown}
      >
        {#if startError}
          <div class="sh-term-state">
            <Banner tone="error" compact title="Couldn’t start terminal">
              {startError}
              {#snippet actions()}
                <Button size="xs" variant="secondary" onclick={() => void runInTerminal()}>
                  <Play size={11} aria-hidden="true" />
                  Try again
                </Button>
              {/snippet}
            </Banner>
          </div>
        {:else if starting && !sessionId}
          <div class="sh-term-state">
            <Spinner size={14} label="Starting interactive terminal…" />
          </div>
        {:else if sessionId}
          <div class="sh-xterm-stage">
            <TerminalView
              bind:this={termViewRef}
              {sessionId}
              visible={activeTab === 'terminal'}
              autofocus
            />
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .sh-viewer {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    min-width: 0;
    height: 100%;
    overflow: hidden;
    background: var(--bg-chat);
  }

  .sh-subbar {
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

  .sh-subbar-left,
  .sh-subbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .sh-cwd-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 260px;
    padding: 2px 8px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
  }

  .sh-cwd-pill span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sh-status-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .sh-status-pill.running {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .sh-status-pill.success {
    background: var(--success-soft);
    color: var(--success);
  }

  .sh-status-pill.error {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .sh-action-btn {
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

  .sh-action-btn:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-medium);
    color: var(--text-strong);
  }

  .sh-action-btn.success {
    border-color: var(--success-border);
    background: var(--success-soft);
    color: var(--success);
  }

  .sh-action-btn.success:hover {
    border-color: var(--success);
    background: color-mix(in srgb, var(--success-soft) 140%, transparent);
  }

  .sh-action-btn.danger {
    border-color: var(--danger-border);
    background: var(--danger-soft);
    color: var(--danger);
  }

  .sh-action-btn.danger:hover {
    border-color: var(--danger);
  }

  .sh-action-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .sh-panes {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .is-hidden {
    display: none !important;
  }

  .sh-source-pane {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .sh-source-meta {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 18px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-chat);
    flex-wrap: wrap;
  }

  .sh-source-meta-left,
  .sh-source-meta-right {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .sh-lang-tag {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
    flex-shrink: 0;
  }

  .sh-meta-path {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 460px;
  }

  .sh-meta-count {
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .sh-safety-note {
    font-size: var(--text-2xs);
    color: var(--text-muted);
  }

  .sh-notice {
    flex: 0 0 auto;
    padding: 6px 18px;
    font-size: var(--text-xs);
    color: var(--text-muted);
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border-subtle);
  }

  .sh-code-wrap {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 12px 0 28px;
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.6;
  }

  .sh-code-line {
    display: flex;
    padding: 0 20px;
    min-width: max-content;
  }

  .sh-code-line:hover {
    background: var(--bg-surface);
  }

  .sh-ln {
    width: 38px;
    flex-shrink: 0;
    padding-right: 14px;
    text-align: right;
    color: var(--text-muted);
    opacity: 0.55;
    user-select: none;
    font-variant-numeric: tabular-nums;
  }

  .sh-lc {
    white-space: pre;
    color: var(--text-primary);
    font-family: inherit;
  }

  /* Syntax highlight colors matching MessageMarkdown / FileContentView */
  .sh-code-wrap :global(:is(.hljs-keyword, .hljs-selector-tag, .hljs-literal, .hljs-section)) {
    color: #569cd6;
  }
  .sh-code-wrap :global(:is(.hljs-string, .hljs-regexp, .hljs-addition, .hljs-attribute)) {
    color: #ce9178;
  }
  .sh-code-wrap :global(:is(.hljs-number, .hljs-symbol, .hljs-bullet)) {
    color: #b5cea8;
  }
  .sh-code-wrap :global(:is(.hljs-comment, .hljs-quote)) {
    color: #6a9955;
    font-style: italic;
  }
  .sh-code-wrap :global(:is(.hljs-title, .hljs-title.function_, .hljs-function)) {
    color: #dcdcaa;
  }
  .sh-code-wrap :global(:is(.hljs-type, .hljs-built_in, .hljs-class, .hljs-title.class_)) {
    color: #4ec9b0;
  }
  .sh-code-wrap :global(:is(.hljs-variable, .hljs-attr, .hljs-params, .hljs-property)) {
    color: #9cdcfe;
  }
  .sh-code-wrap :global(:is(.hljs-meta, .hljs-doctag, .hljs-tag, .hljs-name)) {
    color: #c586c0;
  }

  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-keyword, .hljs-selector-tag, .hljs-literal, .hljs-section)) {
    color: #cf222e;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-string, .hljs-regexp, .hljs-addition, .hljs-attribute)) {
    color: #0a3069;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-number, .hljs-symbol, .hljs-bullet)) {
    color: #0550ae;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-comment, .hljs-quote)) {
    color: #6e7781;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-title, .hljs-title.function_, .hljs-function)) {
    color: #8250df;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-type, .hljs-built_in, .hljs-class, .hljs-title.class_)) {
    color: #953800;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-variable, .hljs-attr, .hljs-params, .hljs-property)) {
    color: #0550ae;
  }
  :global(:root[data-theme='light']) .sh-code-wrap :global(:is(.hljs-meta, .hljs-doctag, .hljs-tag, .hljs-name)) {
    color: #116329;
  }

  .sh-terminal-pane {
    flex: 1;
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .sh-term-state {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
  }

  .sh-xterm-stage {
    flex: 1;
    min-height: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
  }
</style>
