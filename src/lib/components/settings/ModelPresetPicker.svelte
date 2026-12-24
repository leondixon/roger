<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { Check, ChevronDown, Plus, Trash2 } from 'lucide-svelte';
  import Popover from '../ui/Popover.svelte';
  import Button from '../ui/Button.svelte';
  import TextInput from './TextInput.svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import type { TierChoices } from '../../engineSetup';
  import { findMatchingPreset, type ResolvedPreset } from '../../modelPresets';
  import type { ModelPreset } from '../../types';

  interface Props {
    id: string;
    labelId: string;
    choices: TierChoices;
    builtinPresets: ResolvedPreset[];
    customPresets: ResolvedPreset[];
    disabled?: boolean;
    onSelect: (preset: ResolvedPreset) => void;
    onCreate: (name: string) => Promise<ModelPreset | null> | ModelPreset | null;
    onUpdate: (id: string) => Promise<boolean> | boolean;
    onDelete: (id: string) => Promise<boolean> | boolean;
  }

  let {
    id,
    labelId,
    choices,
    builtinPresets,
    customPresets,
    disabled = false,
    onSelect,
    onCreate,
    onUpdate,
    onDelete
  }: Props = $props();

  let open = $state(false);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let nameInputEl = $state<HTMLInputElement | null>(null);
  let createBtnEl = $state<HTMLButtonElement | null>(null);
  let selectedCustomId = $state<string | null>(null);
  let creating = $state(false);
  let draftName = $state('');
  let confirmDeleteId = $state<string | null>(null);
  let busy = $state(false);

  const allPresets = $derived([...builtinPresets, ...customPresets]);
  const matchedPreset = $derived(findMatchingPreset(choices, allPresets, selectedCustomId));
  const modifiedCustom = $derived(
    !matchedPreset && selectedCustomId
      ? customPresets.find((p) => p.id === selectedCustomId) ?? null
      : null
  );

  $effect(() => {
    if (matchedPreset && !matchedPreset.builtin) {
      if (selectedCustomId !== matchedPreset.id) selectedCustomId = matchedPreset.id;
    } else if (matchedPreset?.builtin) {
      if (selectedCustomId !== null) selectedCustomId = null;
    } else if (selectedCustomId && !customPresets.some((p) => p.id === selectedCustomId)) {
      selectedCustomId = null;
    }
  });

  $effect(() => {
    if (!open || !creating) return;
    // why: Popover registers a capture-phase Escape layer on window, so create mode needs a higher layer to cancel without closing the popover or modal.
    const layerKey = `${id}-create`;
    return untrack(() =>
      registerEscapeLayer(layerKey, () => {
        cancelCreate(true);
        return true;
      })
    );
  });

  function resetPopoverState() {
    creating = false;
    draftName = '';
    confirmDeleteId = null;
  }

  function close(restoreFocus = false) {
    if (!open) return;
    open = false;
    resetPopoverState();
    if (restoreFocus) triggerEl?.focus();
  }

  function choose(preset: ResolvedPreset) {
    selectedCustomId = preset.builtin ? null : preset.id;
    close(true);
    onSelect(preset);
  }

  async function startCreate() {
    confirmDeleteId = null;
    draftName = '';
    creating = true;
    await tick();
    nameInputEl?.focus();
  }

  function cancelCreate(restoreFocus = false) {
    creating = false;
    draftName = '';
    if (restoreFocus) {
      void tick().then(() => {
        if (open) createBtnEl?.focus();
      });
    }
  }

  function handleCreateKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      cancelCreate(true);
    }
  }

  async function handleCreateSubmit(e: SubmitEvent) {
    e.preventDefault();
    const trimmed = draftName.trim();
    if (!trimmed || busy) return;
    busy = true;
    try {
      const created = await onCreate(trimmed);
      if (created) {
        selectedCustomId = created.id;
        close(true);
      }
    } finally {
      busy = false;
    }
  }

  async function handleUpdate(presetId: string) {
    if (busy) return;
    busy = true;
    try {
      const updated = await onUpdate(presetId);
      if (updated) {
        close(true);
      }
    } finally {
      busy = false;
    }
  }

  async function handleDelete(presetId: string) {
    if (busy) return;
    busy = true;
    try {
      const deleted = await onDelete(presetId);
      if (deleted) {
        confirmDeleteId = null;
        if (selectedCustomId === presetId) selectedCustomId = null;
      }
    } finally {
      busy = false;
    }
  }
</script>

<button
  bind:this={triggerEl}
  type="button"
  id={`${id}-trigger`}
  class="preset-trigger"
  {disabled}
  aria-haspopup="dialog"
  aria-expanded={open}
  aria-controls={open ? `${id}-popover` : undefined}
  aria-labelledby={`${labelId} ${id}-trigger`}
  onclick={() => (open ? close() : (open = true))}
>
  <span class="preset-trigger-content">
    {#if matchedPreset}
      <span class="preset-trigger-text">{matchedPreset.name}</span>
    {:else if modifiedCustom}
      <span class="preset-trigger-text">{modifiedCustom.name}</span>
      <span class="preset-modified-tag">modified</span>
    {:else}
      <span class="preset-trigger-text">Custom</span>
    {/if}
  </span>
  {#if !disabled}<ChevronDown size={13} aria-hidden="true" />{/if}
</button>

<Popover
  {open}
  anchorEl={triggerEl}
  onClose={close}
  id={`${id}-popover`}
  role="dialog"
  ariaLabelledBy={labelId}
  align="end"
  offset={4}
  minWidth="280px"
  maxWidth="min(340px, calc(100vw - 16px))"
>
  {#if builtinPresets.length > 0}
    <div class="preset-section">
      <div class="preset-section-heading">Built-in</div>
      {#each builtinPresets as preset (preset.id)}
        {@const selected = matchedPreset?.id === preset.id}
        <button
          type="button"
          class="preset-option"
          class:selected
          aria-pressed={selected}
          disabled={busy}
          onclick={() => choose(preset)}
        >
          <span class="preset-check" aria-hidden="true">
            {#if selected}<Check size={13} />{/if}
          </span>
          <span class="preset-option-text">
            <span class="preset-option-name">{preset.name}</span>
            {#if preset.summary}
              <span class="preset-option-summary">{preset.summary}</span>
            {/if}
          </span>
        </button>
      {/each}
    </div>
  {/if}

  {#if customPresets.length > 0}
    <div class="preset-section" class:has-divider={builtinPresets.length > 0}>
      <div class="preset-section-heading">Custom</div>
      {#each customPresets as preset (preset.id)}
        {@const selected = matchedPreset?.id === preset.id}
        <div class="preset-custom-row">
          {#if confirmDeleteId === preset.id}
            <div class="preset-confirm-delete">
              <span class="preset-confirm-text">Delete "{preset.name}"?</span>
              <div class="preset-confirm-actions">
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={busy}
                  onclick={() => (confirmDeleteId = null)}
                >
                  Cancel
                </Button>
                <Button
                  variant="danger"
                  size="xs"
                  loading={busy}
                  onclick={() => void handleDelete(preset.id)}
                >
                  Delete
                </Button>
              </div>
            </div>
          {:else}
            <button
              type="button"
              class="preset-option"
              class:selected
              aria-pressed={selected}
              disabled={busy}
              onclick={() => choose(preset)}
            >
              <span class="preset-check" aria-hidden="true">
                {#if selected}<Check size={13} />{/if}
              </span>
              <span class="preset-option-text">
                <span class="preset-option-name">{preset.name}</span>
                {#if preset.summary}
                  <span class="preset-option-summary">{preset.summary}</span>
                {/if}
              </span>
            </button>
            <button
              type="button"
              class="preset-delete-btn"
              aria-label={`Delete preset ${preset.name}`}
              title="Delete preset"
              disabled={busy}
              onclick={() => (confirmDeleteId = preset.id)}
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  <div class="preset-footer">
    {#if modifiedCustom && !creating}
      <button
        type="button"
        class="preset-action-btn primary-action"
        disabled={busy}
        onclick={() => void handleUpdate(modifiedCustom.id)}
      >
        <Check size={13} aria-hidden="true" />
        <span class="preset-action-text">Update "{modifiedCustom.name}"</span>
      </button>
    {/if}

    {#if creating}
      <form class="preset-create-form" onsubmit={handleCreateSubmit}>
        <TextInput
          fluid
          bind:value={draftName}
          bind:el={nameInputEl}
          placeholder="Preset name"
          aria-label="Preset name"
          disabled={busy}
          onkeydown={handleCreateKeydown}
        />
        <div class="preset-create-actions">
          <Button variant="ghost" size="xs" disabled={busy} onclick={() => cancelCreate(true)}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="xs"
            type="submit"
            disabled={!draftName.trim() || busy}
            loading={busy}
          >
            Save
          </Button>
        </div>
      </form>
    {:else}
      <button
        bind:this={createBtnEl}
        type="button"
        class="preset-action-btn"
        disabled={busy}
        onclick={() => void startCreate()}
      >
        <Plus size={13} aria-hidden="true" />
        <span>{modifiedCustom ? 'Save as new preset…' : 'Create preset…'}</span>
      </button>
    {/if}
  </div>
</Popover>

<style>
  .preset-trigger {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 240px;
    max-width: 100%;
    height: 30px;
    padding: 0 8px 0 10px;
    border-radius: 7px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    font-size: 12.5px;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease;
  }

  .preset-trigger:disabled {
    color: var(--text-muted);
    cursor: default;
  }

  .preset-trigger:hover:not(:disabled),
  .preset-trigger[aria-expanded='true'] {
    background: color-mix(in srgb, var(--text-primary) 5%, var(--bg-elevated));
    border-color: var(--border-medium);
  }

  .preset-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .preset-trigger :global(svg) {
    flex: none;
    color: var(--text-muted);
  }

  .preset-trigger-content {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .preset-trigger-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .preset-modified-tag {
    flex: none;
    padding: 1px 5px;
    border-radius: var(--radius-sm);
    background: var(--bg-track);
    color: var(--text-muted);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 14px;
  }

  .preset-section {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .preset-section.has-divider {
    margin-top: 4px;
    padding-top: 4px;
    border-top: 1px solid var(--border-subtle);
  }

  .preset-section-heading {
    padding: 4px 8px 3px 26px;
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 500;
    letter-spacing: 0.03em;
    text-transform: uppercase;
  }

  .preset-custom-row {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .preset-option {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    gap: 6px;
    padding: 6px 8px 6px 4px;
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    user-select: none;
  }

  .preset-option:hover:not(:disabled),
  .preset-option.selected {
    background: var(--bg-surface-hover);
  }

  .preset-option:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .preset-option:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .preset-check {
    flex: none;
    width: 16px;
    height: 18px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--accent-text);
  }

  .preset-option-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .preset-option-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-primary);
    line-height: 18px;
  }

  .preset-option-summary {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--text-secondary);
  }

  .preset-delete-btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    margin-right: 2px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .preset-delete-btn:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .preset-delete-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .preset-delete-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .preset-confirm-delete {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    border: 1px solid var(--danger-border);
    border-radius: var(--radius-md);
    background: var(--danger-soft);
  }

  .preset-confirm-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-primary);
    font-size: 12px;
    font-weight: 500;
  }

  .preset-confirm-actions {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .preset-footer {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 4px;
    padding-top: 4px;
    border-top: 1px solid var(--border-subtle);
  }

  .preset-action-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-secondary);
    font-size: 12.5px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
  }

  .preset-action-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .preset-action-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .preset-action-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .preset-action-btn.primary-action {
    color: var(--accent-text);
  }

  .preset-action-btn.primary-action:hover:not(:disabled) {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .preset-action-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .preset-create-form {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 4px;
  }

  .preset-create-actions {
    display: flex;
    justify-content: flex-end;
    gap: 4px;
  }

  @media (prefers-reduced-motion: reduce) {
    .preset-trigger {
      transition: none;
    }
  }
</style>
