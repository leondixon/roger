<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { Minus, Plus, Repeat, Sparkles, Terminal } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import type { OrchLoopConfig } from '../../types';
  import { Button } from '../ui';

  let {
    config,
    onChange,
    onClose
  }: {
    config: OrchLoopConfig | null;
    onChange: (next: OrchLoopConfig | null) => void;
    onClose: () => void;
  } = $props();

  const MIN_ITERATIONS = 1;
  const MAX_ITERATIONS = 25;
  const DEFAULT_ITERATIONS = 5;
  const MIN_TIMEOUT_SECS = 10;
  const MAX_TIMEOUT_SECS = 1800;
  const DEFAULT_TIMEOUT_SECS = 300;

  function clampIterations(value: number): number {
    if (!Number.isFinite(value)) return DEFAULT_ITERATIONS;
    return Math.min(MAX_ITERATIONS, Math.max(MIN_ITERATIONS, Math.round(value)));
  }

  function clampTimeout(value: number): number {
    if (!Number.isFinite(value)) return DEFAULT_TIMEOUT_SECS;
    return Math.min(MAX_TIMEOUT_SECS, Math.max(MIN_TIMEOUT_SECS, Math.round(value)));
  }

  const uid = $props.id();
  const verifyId = `loop-verify-${uid}`;
  const criteriaId = `loop-criteria-${uid}`;
  const itersLabelId = `loop-iters-${uid}`;
  const timeoutId = `loop-timeout-${uid}`;

  let mode = $state<'shell_check' | 'self_check'>(
    untrack(() => (config?.mode === 'self_check' ? 'self_check' : 'shell_check'))
  );
  let verifyCommand = $state(untrack(() => config?.verify_command ?? ''));
  let checkCriteria = $state(untrack(() => config?.check_criteria ?? ''));
  let maxIterations = $state(
    untrack(() => clampIterations(config?.max_iterations ?? DEFAULT_ITERATIONS))
  );
  let timeoutSecs = $state(
    untrack(() => clampTimeout(config?.check_timeout_secs ?? DEFAULT_TIMEOUT_SECS))
  );
  let showValidation = $state(false);
  let verifyInputEl = $state<HTMLInputElement | null>(null);
  let criteriaInputEl = $state<HTMLInputElement | null>(null);

  const isActive = $derived(Boolean(config && config.mode !== 'off'));
  const shellMissingCommand = $derived(mode === 'shell_check' && verifyCommand.trim().length === 0);

  export function focusVerifyCommand(warn = false) {
    if (warn) showValidation = true;
    void tick().then(() => {
      if (mode === 'shell_check') {
        verifyInputEl?.focus();
      } else {
        criteriaInputEl?.focus();
      }
    });
  }

  onMount(() => {
    const offEsc = registerEscapeLayer(`orch-loop-config-${uid}`, () => {
      onClose();
    });
    void tick().then(() => {
      if (mode === 'shell_check') {
        verifyInputEl?.focus();
      } else {
        criteriaInputEl?.focus();
      }
    });
    return () => {
      offEsc();
    };
  });

  function selectMode(nextMode: 'shell_check' | 'self_check') {
    mode = nextMode;
    showValidation = false;
    void tick().then(() => {
      if (nextMode === 'shell_check') {
        verifyInputEl?.focus();
      } else {
        criteriaInputEl?.focus();
      }
    });
  }

  function stepIterations(delta: number) {
    maxIterations = clampIterations(maxIterations + delta);
  }

  function handleTimeoutInput(e: Event) {
    const raw = (e.currentTarget as HTMLInputElement).valueAsNumber;
    if (Number.isFinite(raw)) {
      timeoutSecs = raw;
    }
  }

  function handleTimeoutBlur() {
    timeoutSecs = clampTimeout(timeoutSecs);
  }

  function buildConfig(): OrchLoopConfig {
    const clampedIterations = clampIterations(maxIterations);
    const clampedTimeout = clampTimeout(timeoutSecs);
    return {
      mode,
      max_iterations: clampedIterations,
      verify_command: mode === 'shell_check' ? verifyCommand.trim() || null : null,
      check_criteria: mode === 'self_check' ? checkCriteria.trim() || null : null,
      check_timeout_secs: clampedTimeout
    };
  }

  function handleApply() {
    if (shellMissingCommand) {
      showValidation = true;
      verifyInputEl?.focus();
      return;
    }
    timeoutSecs = clampTimeout(timeoutSecs);
    onChange(buildConfig());
    onClose();
  }

  function handleTurnOff() {
    onChange(null);
    onClose();
  }

  function handleInputKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      handleApply();
    }
  }
</script>

<div class="loop-popover" role="dialog" aria-label="Loop runner settings">
  <div class="loop-head">
    <span class="loop-title">
      <Repeat size={12} aria-hidden="true" />
      <span>Loop runner</span>
    </span>
    {#if isActive}
      <Button size="xs" variant="ghost" onclick={handleTurnOff}>Turn off</Button>
    {/if}
  </div>

  <div class="loop-mode-group" role="group" aria-label="Check mode">
    <button
      type="button"
      class="loop-mode-btn"
      class:active={mode === 'shell_check'}
      aria-pressed={mode === 'shell_check'}
      onclick={() => selectMode('shell_check')}
    >
      <Terminal size={11} aria-hidden="true" />
      <span>Shell check</span>
    </button>
    <button
      type="button"
      class="loop-mode-btn"
      class:active={mode === 'self_check'}
      aria-pressed={mode === 'self_check'}
      onclick={() => selectMode('self_check')}
    >
      <Sparkles size={11} aria-hidden="true" />
      <span>Self-check</span>
    </button>
  </div>

  {#if mode === 'shell_check'}
    <div class="loop-field">
      <label class="loop-label" for={verifyId}>Verify command</label>
      <input
        id={verifyId}
        bind:this={verifyInputEl}
        bind:value={verifyCommand}
        type="text"
        class="loop-input mono"
        class:invalid={showValidation && shellMissingCommand}
        placeholder="e.g. bun test && bun run lint"
        spellcheck="false"
        autocomplete="off"
        oninput={() => {
          if (verifyCommand.trim()) showValidation = false;
        }}
        onkeydown={handleInputKeydown}
      />
      {#if shellMissingCommand}
        <p class="loop-hint" class:warn={showValidation} role={showValidation ? 'alert' : undefined}>
          Enter a shell command that exits 0 when checks pass.
        </p>
      {/if}
    </div>
  {:else}
    <div class="loop-field">
      <label class="loop-label" for={criteriaId}>Check criteria (optional)</label>
      <input
        id={criteriaId}
        bind:this={criteriaInputEl}
        bind:value={checkCriteria}
        type="text"
        class="loop-input"
        placeholder="e.g. All visual tests pass with zero warnings"
        onkeydown={handleInputKeydown}
      />
    </div>
  {/if}

  <div class="loop-num-row">
    <div class="loop-field">
      <span id={itersLabelId} class="loop-label">Max iterations</span>
      <div class="loop-stepper" role="group" aria-labelledby={itersLabelId}>
        <button
          type="button"
          class="loop-step-btn"
          aria-label="Decrease max iterations"
          disabled={maxIterations <= MIN_ITERATIONS}
          onclick={() => stepIterations(-1)}
        >
          <Minus size={11} aria-hidden="true" />
        </button>
        <span class="loop-step-val" aria-live="polite">{maxIterations}</span>
        <button
          type="button"
          class="loop-step-btn"
          aria-label="Increase max iterations"
          disabled={maxIterations >= MAX_ITERATIONS}
          onclick={() => stepIterations(1)}
        >
          <Plus size={11} aria-hidden="true" />
        </button>
      </div>
    </div>

    <div class="loop-field">
      <label class="loop-label" for={timeoutId}>Timeout (s)</label>
      <input
        id={timeoutId}
        type="number"
        class="loop-input loop-timeout-input mono"
        min={MIN_TIMEOUT_SECS}
        max={MAX_TIMEOUT_SECS}
        step={10}
        value={timeoutSecs}
        oninput={handleTimeoutInput}
        onblur={handleTimeoutBlur}
        onkeydown={handleInputKeydown}
      />
    </div>
  </div>

  <div class="loop-foot">
    <Button size="xs" variant="ghost" onclick={onClose}>Cancel</Button>
    <Button
      size="xs"
      variant="primary"
      disabled={shellMissingCommand}
      onclick={handleApply}
    >
      {isActive ? 'Done' : 'Apply'}
    </Button>
  </div>
</div>

<style>
  .loop-popover {
    width: 296px;
    padding: 10px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .loop-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .loop-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text-strong);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .loop-mode-group {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
  }

  .loop-mode-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    height: 24px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: 4px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .loop-mode-btn:hover {
    color: var(--text-primary);
  }

  .loop-mode-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .loop-mode-btn:focus-visible,
  .loop-step-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .loop-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .loop-label {
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 500;
  }

  .loop-input {
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-xs);
    box-sizing: border-box;
    outline: none;
    transition: border-color var(--dur-fast) var(--ease-out);
  }

  .loop-input.mono {
    font-family: var(--font-mono);
  }

  .loop-input::placeholder {
    color: var(--text-muted);
  }

  .loop-input:focus {
    border-color: var(--accent-border);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .loop-input.invalid {
    border-color: var(--warning-border);
  }

  .loop-hint {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-2xs);
    line-height: 1.35;
  }

  .loop-hint.warn {
    color: var(--warning);
  }

  .loop-num-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    align-items: end;
  }

  .loop-stepper {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 28px;
    padding: 2px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    box-sizing: border-box;
  }

  .loop-step-btn {
    width: 22px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .loop-step-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .loop-step-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .loop-step-val {
    color: var(--text-strong);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .loop-timeout-input {
    font-variant-numeric: tabular-nums;
  }

  .loop-foot {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
    padding-top: 2px;
    border-top: 1px solid var(--border-subtle);
  }
</style>
