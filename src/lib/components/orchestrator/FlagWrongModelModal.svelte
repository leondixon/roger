<script lang="ts">
  import { untrack } from 'svelte';
  import { Flag } from 'lucide-svelte';
  import {
    buildUnifiedModelFamilies,
    formatCompactTaskModelLabel,
    formatTaskModelLabel,
    STAGE2_ORCHESTRATOR_NEON_MODEL
  } from '../../models';
  import { encodeBuildTeam } from '../../buildTeam';
  import {
    canSwitchThreadModel,
    defaultSwitchActiveThread,
    formatRoutingTierLabel,
    inferTaskRoutingTier,
    pickDefaultExpectedTier,
    resolveConfiguredTierOptions,
    ROUTING_REASON_PRESETS
  } from '../../orchestratorRoutingFeedback';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    CreateOrchRoutingFeedbackResponse,
    OrchModelTier,
    OrchTask
  } from '../../types';
  import Modal from '../Modal.svelte';
  import { Button } from '../ui';
  import { stripStatusRefs } from '../../markdownInline';

  interface Props {
    task: OrchTask | null;
    onClose: () => void;
    onSubmitted?: (res: CreateOrchRoutingFeedbackResponse) => void;
  }

  let { task, onClose, onSubmitted }: Props = $props();

  let modalRef = $state<ReturnType<typeof Modal> | undefined>();
  let selectedTier = $state<OrchModelTier>('sub');
  let showSpecificPicker = $state(false);
  let specificModelValue = $state('');
  let reason = $state('');
  let switchNow = $state(false);
  let submitting = $state(false);

  const tierOptions = $derived(
    resolveConfiguredTierOptions(store.settings, store.providerModels)
  );

  const actualTier = $derived(task ? inferTaskRoutingTier(task, store.settings) : null);
  const actualModelDisplay = $derived(
    task ? formatCompactTaskModelLabel(task.model, store.providerModels) : null
  );
  const projectName = $derived(
    task?.project_id
      ? (store.projects.find((p) => p.id === task.project_id)?.name ?? null)
      : null
  );
  const promptPreview = $derived.by(() => {
    if (!task) return '';
    const g = stripStatusRefs(task.goal || '').trim();
    return g || task.title;
  });

  interface SpecificModelChoice {
    value: string; // "agentId::modelId"
    agentId: string;
    modelId: string;
    label: string;
  }

  const specificModelChoices = $derived.by((): SpecificModelChoice[] => {
    const families = buildUnifiedModelFamilies(
      store.providerModels,
      store.agents,
      store.integrations
    );
    const out: SpecificModelChoice[] = [];
    const seen = new Set<string>();
    const add = (agentId: string, modelId: string, label: string) => {
      const key = `${agentId}::${modelId.toLowerCase()}`;
      if (seen.has(key)) return;
      seen.add(key);
      out.push({ value: `${agentId}::${modelId}`, agentId, modelId, label });
    };
    add('agy', STAGE2_ORCHESTRATOR_NEON_MODEL, 'Orchestrator (Neon)');
    const opus = families.find((f) => f.agentId === 'claude' && /\bopus\b/i.test(f.label));
    for (const v of opus?.supportedEfforts ?? []) {
      const modelId = encodeBuildTeam(`opus-${v.id}`, 'sonnet-high');
      add('claude', modelId, `${formatTaskModelLabel(modelId)} (${v.label})`);
    }
    for (const fam of families) {
      const agentId = fam.agentId || 'agy';
      if (fam.supportedEfforts.length > 0) {
        for (const v of fam.supportedEfforts) {
          add(agentId, v.modelId, `${fam.label} (${v.label})`);
        }
      } else {
        add(agentId, fam.fallbackModelId, fam.label);
      }
    }
    return out;
  });

  const selectedSpecificChoice = $derived(
    showSpecificPicker && specificModelValue
      ? (specificModelChoices.find((c) => c.value === specificModelValue) ?? null)
      : null
  );

  const selectedTierOption = $derived(
    tierOptions.find((t) => t.tier === selectedTier) ?? tierOptions[0]
  );

  const targetModelLabel = $derived.by(() => {
    if (selectedSpecificChoice) {
      return (
        formatCompactTaskModelLabel(selectedSpecificChoice.modelId, store.providerModels)?.label ||
        selectedSpecificChoice.label
      );
    }
    return selectedTierOption?.compactModelLabel || selectedTier;
  });

  const canSwitch = $derived(task ? canSwitchThreadModel(task.status) : false);
  const isRunning = $derived(task?.status === 'running');

  const isSameAsCurrent = $derived.by(() => {
    if (!task) return true;
    if (selectedSpecificChoice) {
      return (
        selectedSpecificChoice.modelId.toLowerCase() === (task.model || '').trim().toLowerCase()
      );
    }
    return Boolean(actualTier && selectedTier === actualTier);
  });

  let lastInitTaskId: string | null = null;
  $effect(() => {
    const t = task;
    if (!t) {
      lastInitTaskId = null;
      return;
    }
    if (t.id === lastInitTaskId) return;
    lastInitTaskId = t.id;
    untrack(() => {
      const inferred = inferTaskRoutingTier(t, store.settings);
      selectedTier = pickDefaultExpectedTier(inferred);
      showSpecificPicker = false;
      specificModelValue = '';
      reason = '';
      switchNow = defaultSwitchActiveThread(t.status);
      submitting = false;
    });
  });

  function selectTier(tier: OrchModelTier) {
    selectedTier = tier;
    if (showSpecificPicker && specificModelValue) {
      specificModelValue = '';
    }
  }

  function applyReasonPreset(presetReason: string) {
    if (reason.trim() === presetReason) {
      reason = '';
    } else {
      reason = presetReason;
    }
  }

  async function submitFeedback() {
    if (!task || submitting || isSameAsCurrent) return;
    submitting = true;
    try {
      const payload = selectedSpecificChoice
        ? {
            expected_model: selectedSpecificChoice.modelId,
            expected_agent_id: selectedSpecificChoice.agentId,
            reason: reason.trim(),
            switch_active_thread: canSwitch && switchNow
          }
        : {
            expected_tier: selectedTier,
            reason: reason.trim(),
            switch_active_thread: canSwitch && switchNow
          };

      const res = await orchestratorStore.submitRoutingFeedback(task.id, payload);
      if (res.switched) {
        const label =
          formatTaskModelLabel(res.task.model, store.providerModels) || targetModelLabel;
        store.showToast(`Saved routing feedback & switched thread to ${label}`, {
          variant: 'success'
        });
      } else {
        store.showToast('Saved routing feedback — Roger will apply this to future threads', {
          variant: 'success'
        });
      }
      onSubmitted?.(res);
      onClose();
    } catch (e: unknown) {
      store.showErrorToast(
        e instanceof Error ? e.message : 'Failed to save model routing feedback'
      );
    } finally {
      submitting = false;
    }
  }

  function handleFormKeydown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key === 'Enter' && !submitting && !isSameAsCurrent) {
      e.preventDefault();
      void submitFeedback();
    }
  }
</script>

<Modal
  bind:this={modalRef}
  open={task !== null}
  {onClose}
  title="Flag wrong model"
  subtitle="Saves context so Roger routes similar prompts better next time."
  maxWidth="472px"
  dirty={reason.trim().length > 0}
  {submitting}
>
  {#if task}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="flag-form" onkeydown={handleFormKeydown}>
      <section class="ctx-strip" aria-label="Thread context">
        <div class="ctx-strip-title" title={task.title}>{task.title}</div>
        <div class="ctx-strip-meta">
          <span class="meta-pill" title={actualModelDisplay?.fullLabel || task.model}>
            Used: {actualModelDisplay?.label || task.model}
            {#if actualTier}
              <span class="meta-sep" aria-hidden="true">·</span>
              <span>{formatRoutingTierLabel(actualTier)}</span>
            {/if}
          </span>
          {#if projectName}
            <span class="meta-pill">{projectName}</span>
          {/if}
        </div>
        <p class="ctx-strip-prompt" title={promptPreview}>“{promptPreview}”</p>
      </section>

      <div class="field-group">
        <div class="field-label">
          <span>Which model tier should Roger have used?</span>
          <button
            type="button"
            class="subtle-link"
            onclick={() => {
              showSpecificPicker = !showSpecificPicker;
              if (!showSpecificPicker) specificModelValue = '';
            }}
          >
            {showSpecificPicker ? 'Use tier default' : 'Pick specific model ▸'}
          </button>
        </div>

        <div class="tier-grid" role="radiogroup" aria-label="Expected routing tier">
          {#each tierOptions as opt (opt.tier)}
            {@const isCurrent = actualTier === opt.tier}
            {@const isSelected = !selectedSpecificChoice && selectedTier === opt.tier}
            <button
              type="button"
              role="radio"
              aria-checked={isSelected}
              class="tier-card"
              class:selected={isSelected}
              class:current={isCurrent}
              disabled={isCurrent || submitting}
              onclick={() => selectTier(opt.tier)}
            >
              <span class="tier-name">
                <span>{opt.title}</span>
                {#if isCurrent}
                  <span class="current-tag">Used</span>
                {/if}
              </span>
              <span class="tier-model" title={opt.fullModelLabel}>{opt.compactModelLabel}</span>
              <span class="tier-desc">{opt.description}</span>
            </button>
          {/each}
        </div>

        {#if showSpecificPicker}
          <select
            class="specific-select"
            aria-label="Specific model override"
            bind:value={specificModelValue}
            disabled={submitting}
          >
            <option value="">Use selected tier default ({selectedTierOption?.compactModelLabel})</option>
            {#each specificModelChoices as choice (choice.value)}
              <option value={choice.value}>{choice.label}</option>
            {/each}
          </select>
        {/if}
      </div>

      <div class="field-group">
        <label class="field-label" for="flag-wrong-model-reason">
          <span>Why? <span class="field-opt">(optional)</span></span>
        </label>
        <div class="chip-row">
          {#each ROUTING_REASON_PRESETS as preset (preset.id)}
            <button
              type="button"
              class="reason-chip"
              class:active={reason.trim() === preset.reason}
              disabled={submitting}
              onclick={() => applyReasonPreset(preset.reason)}
            >
              {preset.label}
            </button>
          {/each}
        </div>
        <textarea
          id="flag-wrong-model-reason"
          class="reason-input"
          rows="2"
          placeholder="Optional note explaining why this model fits better…"
          bind:value={reason}
          disabled={submitting}
        ></textarea>
      </div>

      {#if canSwitch}
        <label class="switch-row">
          <input type="checkbox" bind:checked={switchNow} disabled={submitting} />
          <span class="switch-copy">
            <span>
              Switch this thread to <strong>{targetModelLabel}</strong> now
            </span>
            <span class="switch-sub">
              {#if isRunning}
                Stops the in-flight turn and restarts it on the selected model.
              {:else}
                Updates this thread so its next turn runs on the selected model.
              {/if}
            </span>
          </span>
        </label>
      {/if}
    </div>
  {/if}

  {#snippet footer()}
    <Button
      variant="ghost"
      size="sm"
      disabled={submitting}
      onclick={() => modalRef?.requestClose()}
    >
      Cancel
    </Button>
    <Button
      variant="primary"
      size="sm"
      loading={submitting}
      disabled={submitting || isSameAsCurrent}
      onclick={() => void submitFeedback()}
    >
      {#if !submitting}
        <Flag size={12} aria-hidden="true" />
      {/if}
      <span>{submitting ? 'Saving…' : 'Save routing feedback'}</span>
    </Button>
  {/snippet}
</Modal>

<style>
  .flag-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ctx-strip {
    padding: 10px 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ctx-strip-title {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-strong);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ctx-strip-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .meta-pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 7px;
    border-radius: 5px;
    border: 1px solid var(--border-subtle);
    background: var(--sidebar-slot-bg);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .meta-sep {
    color: var(--text-muted);
  }

  .ctx-strip-prompt {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--text-secondary);
    line-height: 1.4;
    display: -webkit-box;
    line-clamp: 2;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .field-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .field-label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-secondary);
  }

  .field-opt {
    font-weight: 400;
    color: var(--text-muted);
  }

  .subtle-link {
    border: none;
    background: transparent;
    color: var(--accent-text);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    padding: 0;
    cursor: pointer;
  }

  .subtle-link:hover {
    text-decoration: underline;
  }

  .subtle-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
    border-radius: 3px;
  }

  .tier-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 7px;
  }

  .tier-card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 9px 10px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    text-align: left;
    font: inherit;
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .tier-card:hover:not(:disabled) {
    border-color: var(--border-medium);
    background: var(--bg-surface-hover);
  }

  .tier-card:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .tier-card.selected {
    border-color: var(--accent-border);
    background: var(--accent-soft);
  }

  .tier-card.current {
    opacity: 0.54;
    cursor: not-allowed;
  }

  .tier-card:last-child:nth-child(odd) {
    grid-column: 1 / -1;
  }

  .tier-name {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-strong);
  }

  .current-tag {
    margin-left: auto;
    font-size: 9px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .tier-model {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 100%;
  }

  .tier-desc {
    margin-top: 2px;
    font-size: var(--text-2xs);
    color: var(--text-muted);
    line-height: 1.3;
  }

  .specific-select {
    width: 100%;
    height: 32px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-medium);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
  }

  .specific-select:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .chip-row {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .reason-chip {
    height: 24px;
    padding: 0 9px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
    transition:
      border-color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .reason-chip:hover:not(:disabled) {
    border-color: var(--border-medium);
    color: var(--text-primary);
  }

  .reason-chip:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .reason-chip.active {
    border-color: var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .reason-input {
    width: 100%;
    min-height: 56px;
    resize: vertical;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    line-height: 1.45;
  }

  .reason-input::placeholder {
    color: var(--text-muted);
  }

  .reason-input:focus {
    outline: none;
    border-color: var(--accent-border);
  }

  .switch-row {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 9px 11px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    cursor: pointer;
    font-size: var(--text-sm);
    color: var(--text-primary);
  }

  .switch-row input {
    margin-top: 2px;
    accent-color: var(--accent-color);
    flex: 0 0 auto;
  }

  .switch-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .switch-sub {
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  @media (max-width: 480px) {
    .tier-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
