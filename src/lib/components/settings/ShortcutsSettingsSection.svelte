<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { Command, Keyboard, Plus, Trash2 } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import {
    BUILTIN_SHORTCUTS,
    SHORTCUT_COMMAND_OPTIONS,
    describeShortcutAction,
    eventToAccelerator,
    findShortcutConflict,
    formatAccelerator,
    type ShortcutBinding,
    type ShortcutCommandId
  } from '../../shortcuts';
  import { shortcutsStore } from '../../stores/shortcuts.svelte';
  import Button from '../ui/Button.svelte';
  import IconButton from '../ui/IconButton.svelte';
  import Kbd from '../ui/Kbd.svelte';
  import Switch from '../ui/Switch.svelte';
  import { IS_MAC, type SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingsSelectMenu, { type MenuOption } from './SettingsSelectMenu.svelte';
  import SettingText from './SettingText.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
  }

  let { search, onOpen }: Props = $props();

  const customEntry = $derived(search.entry('shortcuts-custom'));
  const builtinEntry = $derived(search.entry('shortcuts-builtin'));

  const commandOptions: MenuOption[] = SHORTCUT_COMMAND_OPTIONS.map((c) => ({
    id: c.id,
    name: c.label,
    description: c.description
  }));

  // Inline key recording for an existing binding row
  let recordingRowId = $state<string | null>(null);
  let rowHint = $state<string | null>(null);
  let rowRecorderEl = $state<HTMLButtonElement | null>(null);

  // Add new shortcut form state
  let adding = $state(false);
  let newCommand = $state<ShortcutCommandId>('toggle-theme');
  let newKeys = $state<string>('');
  let recordingNew = $state(false);
  let newHint = $state<string | null>(null);
  let newRecorderEl = $state<HTMLButtonElement | null>(null);

  const anyRecording = $derived(recordingRowId !== null || recordingNew);

  $effect(() => {
    if (!anyRecording) return;
    return untrack(() =>
      registerEscapeLayer('settings-shortcuts-recorder', () => {
        recordingRowId = null;
        recordingNew = false;
        rowHint = null;
        newHint = null;
        return true;
      })
    );
  });

  async function startRowRecording(id: string) {
    recordingNew = false;
    newHint = null;
    rowHint = null;
    recordingRowId = id;
    await tick();
    rowRecorderEl?.focus();
  }

  function handleRowRecorderKeydown(e: KeyboardEvent, binding: ShortcutBinding) {
    if (e.key === 'Tab' || e.key === 'Escape') return;
    e.preventDefault();
    e.stopPropagation();

    const { accelerator, error } = eventToAccelerator(e, IS_MAC);
    if (error) {
      rowHint = error;
      return;
    }
    if (!accelerator) return;

    const conflict = findShortcutConflict(accelerator, shortcutsStore.bindings, binding.id);
    if (conflict) {
      const target =
        conflict.kind === 'builtin'
          ? conflict.builtin.label
          : describeShortcutAction(conflict.binding.action);
      rowHint = `${formatAccelerator(accelerator, IS_MAC)} is already used by ${target}.`;
      return;
    }

    shortcutsStore.update(binding.id, { keys: accelerator });
    recordingRowId = null;
    rowHint = null;
  }

  async function openAddForm() {
    recordingRowId = null;
    rowHint = null;
    adding = true;
    newCommand = 'toggle-theme';
    newKeys = '';
    newHint = null;
    recordingNew = true;
    await tick();
    newRecorderEl?.focus();
  }

  function cancelAddForm() {
    adding = false;
    recordingNew = false;
    newHint = null;
  }

  async function startNewRecording() {
    recordingRowId = null;
    rowHint = null;
    newHint = null;
    recordingNew = true;
    await tick();
    newRecorderEl?.focus();
  }

  function handleNewRecorderKeydown(e: KeyboardEvent) {
    if (e.key === 'Tab' || e.key === 'Escape') return;
    e.preventDefault();
    e.stopPropagation();

    const { accelerator, error } = eventToAccelerator(e, IS_MAC);
    if (error) {
      newHint = error;
      return;
    }
    if (!accelerator) return;

    const conflict = findShortcutConflict(accelerator, shortcutsStore.bindings);
    if (conflict) {
      const target =
        conflict.kind === 'builtin'
          ? conflict.builtin.label
          : describeShortcutAction(conflict.binding.action);
      newHint = `${formatAccelerator(accelerator, IS_MAC)} is already used by ${target}.`;
      return;
    }

    newKeys = accelerator;
    recordingNew = false;
    newHint = null;
  }

  function saveNewShortcut() {
    if (!newKeys) {
      newHint = 'Press a key combination first.';
      return;
    }
    const conflict = findShortcutConflict(newKeys, shortcutsStore.bindings);
    if (conflict) {
      const target =
        conflict.kind === 'builtin'
          ? conflict.builtin.label
          : describeShortcutAction(conflict.binding.action);
      newHint = `${formatAccelerator(newKeys, IS_MAC)} is already used by ${target}.`;
      return;
    }

    shortcutsStore.add({ keys: newKeys, action: { type: 'command', command: newCommand } });
    adding = false;
    recordingNew = false;
    newKeys = '';
    newHint = null;
  }
</script>

<SettingsSection id="shortcuts" {search} {onOpen}>
  {#if search.show('shortcuts-custom')}
    <SettingsCard>
      {#snippet icon()}<Keyboard size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText label={customEntry.label} {search} />
      {/snippet}
      {#snippet actions()}
        {#if !adding}
          <Button variant="secondary" size="sm" onclick={() => void openAddForm()}>
            <Plus size={13} aria-hidden="true" />
            Add shortcut
          </Button>
        {/if}
      {/snippet}

      <p class="card-detail">
        Give app actions your own shortcuts. Click any shortcut to rebind it.
      </p>

      {#if shortcutsStore.bindings.length === 0}
        <p class="empty-note">No custom shortcuts yet. Click “Add shortcut” to create one.</p>
      {:else}
        <ul class="shortcut-list" role="list">
          {#each shortcutsStore.bindings as binding (binding.id)}
            {@const isRecording = recordingRowId === binding.id}
            {@const actionLabel = describeShortcutAction(binding.action)}
            <li class="shortcut-row" class:disabled={!binding.enabled}>
              <div class="shortcut-action">
                <span class="action-icon" aria-hidden="true">
                  <Command size={13} />
                </span>

                <span id={`shortcut-target-label-${binding.id}`} class="sr-only">
                  Action for shortcut
                </span>

                <SettingsSelectMenu
                  id={`shortcut-cmd-${binding.id}`}
                  labelId={`shortcut-target-label-${binding.id}`}
                  options={commandOptions}
                  value={binding.action.command}
                  onSelect={(cmd) =>
                    shortcutsStore.update(binding.id, {
                      action: { type: 'command', command: cmd as ShortcutCommandId }
                    })}
                />
              </div>

              <div class="shortcut-controls">
                {#if isRecording}
                  <button
                    bind:this={rowRecorderEl}
                    type="button"
                    class="shortcut-recorder"
                    aria-label={`Record new shortcut for ${actionLabel}`}
                    onkeydown={(e) => handleRowRecorderKeydown(e, binding)}
                    onblur={() => {
                      recordingRowId = null;
                      rowHint = null;
                    }}
                  >
                    Press keys… <span class="rec-esc"><Kbd size="xs">Esc</Kbd></span>
                  </button>
                {:else}
                  <button
                    type="button"
                    class="key-trigger"
                    aria-label={`Change shortcut for ${actionLabel} (currently ${formatAccelerator(binding.keys, IS_MAC)})`}
                    title="Click to rebind"
                    onclick={() => void startRowRecording(binding.id)}
                  >
                    <Kbd>{formatAccelerator(binding.keys, IS_MAC)}</Kbd>
                  </button>
                {/if}

                <Switch
                  id={`shortcut-enabled-${binding.id}`}
                  ariaLabel={`Enable shortcut for ${actionLabel}`}
                  checked={binding.enabled}
                  onChange={(enabled) => shortcutsStore.update(binding.id, { enabled })}
                />

                <IconButton
                  ariaLabel={`Delete shortcut for ${actionLabel}`}
                  size="sm"
                  onclick={() => shortcutsStore.remove(binding.id)}
                >
                  <Trash2 size={13} aria-hidden="true" />
                </IconButton>
              </div>
            </li>
          {/each}
        </ul>
      {/if}

      {#if rowHint}
        <p class="hint-warn" role="status" aria-live="polite">{rowHint}</p>
      {/if}

      {#if adding}
        <div class="add-panel">
          <div class="add-row">
            <span id="new-shortcut-target-label" class="add-label">
              Action
            </span>
            <SettingsSelectMenu
              id="new-shortcut-command"
              labelId="new-shortcut-target-label"
              options={commandOptions}
              value={newCommand}
              onSelect={(v) => (newCommand = v as ShortcutCommandId)}
            />
          </div>

          <div class="add-row">
            <span id="new-shortcut-keys-label" class="add-label">Shortcut</span>
            {#if recordingNew}
              <button
                bind:this={newRecorderEl}
                type="button"
                class="shortcut-recorder"
                aria-labelledby="new-shortcut-keys-label"
                onkeydown={handleNewRecorderKeydown}
                onblur={() => {
                  recordingNew = false;
                }}
              >
                Press shortcut… <span class="rec-esc"><Kbd size="xs">Esc</Kbd> to cancel</span>
              </button>
            {:else}
              <button
                type="button"
                class="key-trigger"
                aria-labelledby="new-shortcut-keys-label"
                onclick={() => void startNewRecording()}
              >
                {#if newKeys}
                  <Kbd>{formatAccelerator(newKeys, IS_MAC)}</Kbd>
                {:else}
                  <span class="key-placeholder">Click to record…</span>
                {/if}
              </button>
            {/if}
          </div>

          {#if newHint}
            <p class="hint-warn" role="status" aria-live="polite">{newHint}</p>
          {/if}

          <div class="add-actions">
            <Button variant="ghost" size="sm" onclick={cancelAddForm}>Cancel</Button>
            <Button variant="primary" size="sm" disabled={!newKeys} onclick={saveNewShortcut}>
              Save shortcut
            </Button>
          </div>
        </div>
      {/if}
    </SettingsCard>
  {/if}

  {#if search.show('shortcuts-builtin')}
    <SettingsCard>
      {#snippet icon()}<Command size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <SettingText label={builtinEntry.label} {search} />
      {/snippet}

      <p class="card-detail">
        Standard app shortcuts available throughout Roger.
      </p>

      <ul class="builtin-list" role="list">
        {#each BUILTIN_SHORTCUTS as item (item.id)}
          <li class="builtin-row">
            <div class="builtin-copy">
              <span class="builtin-label">{item.label}</span>
              <span class="builtin-desc">{item.description}</span>
            </div>
            <Kbd>{formatAccelerator(item.keys, IS_MAC)}</Kbd>
          </li>
        {/each}
      </ul>
    </SettingsCard>
  {/if}
</SettingsSection>

<style>
  .shortcut-list,
  .builtin-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .shortcut-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 8px;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    flex-wrap: wrap;
  }

  .shortcut-row.disabled {
    opacity: 0.55;
  }

  .shortcut-action {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1 1 200px;
  }

  .action-icon {
    display: inline-flex;
    color: var(--text-tertiary);
    flex: none;
  }

  .shortcut-controls {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .key-trigger {
    display: inline-flex;
    align-items: center;
    padding: 2px 4px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    background: transparent;
    cursor: pointer;
    transition: background-color var(--dur-fast) ease, border-color var(--dur-fast) ease;
  }

  .key-trigger:hover {
    background: var(--bg-surface-hover);
    border-color: var(--border-subtle);
  }

  .key-trigger:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .key-placeholder {
    font-size: 12px;
    color: var(--text-tertiary);
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    border: 1px dashed var(--border-medium);
  }

  .shortcut-recorder {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--focus-ring);
    background: var(--bg-elevated);
    color: var(--text-strong);
    font-size: 12px;
    font-weight: 500;
    cursor: pointer;
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--focus-ring) 25%, transparent);
  }

  .shortcut-recorder:focus-visible {
    outline: none;
  }

  .rec-esc {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-tertiary);
    font-weight: 400;
  }

  .empty-note {
    margin: 2px 0;
    font-size: 12.5px;
    color: var(--text-tertiary);
  }

  .hint-warn {
    margin: 0;
    font-size: 12px;
    color: var(--status-warn, #d99b52);
  }

  .add-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--border-medium);
  }

  .add-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .add-label {
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text-secondary);
  }

  .add-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 2px;
  }

  .builtin-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 8px;
    border-radius: var(--radius-sm);
  }

  .builtin-row:not(:last-child) {
    border-bottom: 1px solid var(--border-subtle);
    border-radius: 0;
  }

  .builtin-copy {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .builtin-label {
    font-size: 13px;
    color: var(--text-primary);
    font-weight: 500;
  }

  .builtin-desc {
    font-size: 11.5px;
    color: var(--text-tertiary);
  }
</style>
