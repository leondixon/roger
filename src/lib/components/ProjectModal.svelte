<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { registerEscapeLayer } from '../escapeStack';
  import {
    AlertTriangle,
    ArrowUp,
    ChevronDown,
    ChevronRight,
    FolderOpen,
    GitFork,
    Plus,
    Trash2,
    Upload
  } from 'lucide-svelte';
  import { BOT_SWATCHES } from '../colors';
  import { linearWorkspaceTeamKeys } from '../linearIssueLinks';
  import { store } from '../stores/app.svelte';
  import {
    matchingLinearTeamKey,
    normalizeTicketPrefix,
    suggestTicketPrefix,
    TICKET_PREFIX_RE,
    validateTicketPrefix
  } from '../ticketPrefix';
  import type { RunCommandSpec } from '../types';
  import Modal from './Modal.svelte';
  import Switch from './ui/Switch.svelte';

  interface RunCommandDraft {
    key: number;
    id: string;
    label: string;
    command: string;
    cwd_rel: string;
    url: string;
  }

  const MAX_RUN_COMMANDS = 8;
  let nextRunCmdKey = 1;

  function toRunCommandDrafts(specs?: RunCommandSpec[]): RunCommandDraft[] {
    return (specs ?? []).map((spec) => ({
      key: nextRunCmdKey++,
      id: spec.id,
      label: spec.label ?? '',
      command: spec.command ?? '',
      cwd_rel: spec.cwd_rel ?? '',
      url: spec.url ?? ''
    }));
  }

  function serializeRunCommands(list: RunCommandDraft[]): string {
    return JSON.stringify(
      list.map(({ id, label, command, cwd_rel, url }) => ({
        id,
        label,
        command,
        cwd_rel,
        url
      }))
    );
  }

  let modalRef = $state<ReturnType<typeof Modal> | null>(null);
  let swatchesEl = $state<HTMLDivElement | null>(null);
  let removeTriggerEl = $state<HTMLButtonElement | null>(null);
  let cancelRemoveEl = $state<HTMLButtonElement | null>(null);

  const editing = $derived(store.editingProject);

  const initialRunCommands = toRunCommandDrafts(store.editingProject?.run_commands);
  const initialRunCommandsSignature = serializeRunCommands(initialRunCommands);

  const initial = {
    name: store.editingProject?.name ?? '',
    ticket_prefix: store.editingProject?.ticket_prefix ?? '',
    path: store.editingProject?.path ?? '',
    description: store.editingProject?.description ?? '',
    linear_team_keys: (store.editingProject?.linear_team_keys ?? []).join(', '),
    color: store.editingProject?.color ?? '#1884fc',
    default_use_worktree: store.editingProject?.default_use_worktree ?? true,
    auto_push_on_merge: store.editingProject?.auto_push_on_merge ?? true
  };

  let name = $state(initial.name);
  let ticketPrefix = $state(initial.ticket_prefix);
  let prefixTouched = $state(Boolean(store.editingProject));
  let path = $state(initial.path);
  let description = $state(initial.description);
  let linearTeamKeysInput = $state(initial.linear_team_keys);
  let color = $state(initial.color);
  let defaultUseWorktree = $state(initial.default_use_worktree);
  let autoPushOnMerge = $state(initial.auto_push_on_merge);
  let runCommands = $state<RunCommandDraft[]>(initialRunCommands);
  let expandedRunCmdKeys = $state<number[]>(
    initialRunCommands
      .filter((cmd) => Boolean(cmd.cwd_rel.trim() || cmd.url.trim()))
      .map((cmd) => cmd.key)
  );
  let saving = $state(false);
  let deleting = $state(false);
  let confirmingRemove = $state(false);

  const usedPrefixes = $derived(
    new Set(
      store.projects
        .filter((p) => p.id !== editing?.id)
        .map((p) => (p.ticket_prefix ?? '').toUpperCase())
        .filter(Boolean)
    )
  );
  const currentLinearKeys = $derived(parseTeamKeys(linearTeamKeysInput));
  const workspaceTeamKeys = $derived(linearWorkspaceTeamKeys());
  const avoidLinearKeys = $derived(
    new Set([
      ...currentLinearKeys,
      ...workspaceTeamKeys,
      ...store.projects.flatMap((p) => p.linear_team_keys ?? [])
    ])
  );
  const normalizedPrefix = $derived(normalizeTicketPrefix(ticketPrefix));
  const prefixPreview = $derived(
    TICKET_PREFIX_RE.test(normalizedPrefix) ? `${normalizedPrefix}-42` : null
  );
  const prefixValidationError = $derived(
    validateTicketPrefix(ticketPrefix, store.projects, editing?.id ?? null)
  );
  const showPrefixError = $derived(
    Boolean(prefixValidationError && (editing || prefixTouched || ticketPrefix.length > 0))
  );
  const linearKeyWarning = $derived(
    !prefixValidationError && normalizedPrefix
      ? matchingLinearTeamKey(normalizedPrefix, store.projects, currentLinearKeys, workspaceTeamKeys)
      : null
  );
  const canSubmit = $derived(
    Boolean(name.trim() && !prefixValidationError && !saving && !deleting)
  );
  const dirty = $derived(
    name !== initial.name ||
      normalizedPrefix !== initial.ticket_prefix ||
      path !== initial.path ||
      description !== initial.description ||
      linearTeamKeysInput !== initial.linear_team_keys ||
      color !== initial.color ||
      defaultUseWorktree !== initial.default_use_worktree ||
      autoPushOnMerge !== initial.auto_push_on_merge ||
      serializeRunCommands(runCommands) !== initialRunCommandsSignature
  );

  function syncSuggestedPrefix() {
    if (editing || prefixTouched) return;
    ticketPrefix = name.trim() ? suggestTicketPrefix(name, usedPrefixes, avoidLinearKeys) : '';
  }

  function handlePrefixInput(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    prefixTouched = true;
    const cleaned = input.value.toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 6);
    ticketPrefix = cleaned;
    input.value = cleaned;
  }

  $effect(() => {
    void name;
    void usedPrefixes;
    void avoidLinearKeys;
    if (!editing && !prefixTouched) {
      ticketPrefix = name.trim() ? suggestTicketPrefix(name, usedPrefixes, avoidLinearKeys) : '';
    }
  });

  async function addRunCommand() {
    if (runCommands.length >= MAX_RUN_COMMANDS) return;
    const key = nextRunCmdKey++;
    runCommands = [
      ...runCommands,
      { key, id: '', label: '', command: '', cwd_rel: '', url: '' }
    ];
    await tick();
    document.getElementById(`proj-run-cmd-${key}`)?.focus();
  }

  function removeRunCommand(key: number) {
    runCommands = runCommands.filter((cmd) => cmd.key !== key);
    expandedRunCmdKeys = expandedRunCmdKeys.filter((k) => k !== key);
  }

  function moveRunCommandUp(idx: number) {
    if (idx <= 0 || idx >= runCommands.length) return;
    const next = [...runCommands];
    const [item] = next.splice(idx, 1);
    next.splice(idx - 1, 0, item);
    runCommands = next;
  }

  function toggleRunCommandOptions(key: number) {
    if (expandedRunCmdKeys.includes(key)) {
      expandedRunCmdKeys = expandedRunCmdKeys.filter((k) => k !== key);
    } else {
      expandedRunCmdKeys = [...expandedRunCmdKeys, key];
    }
  }

  function parseTeamKeys(raw: string): string[] {
    const seen = new Set<string>();
    const out: string[] = [];
    for (const part of raw.split(/[\s,]+/)) {
      const key = part.trim().toUpperCase();
      if (!key || seen.has(key)) continue;
      seen.add(key);
      out.push(key);
    }
    return out;
  }

  function closeModal() {
    store.projectModalOpen = false;
    store.editingProject = null;
  }

  async function pickFolder() {
    if (!window.rogerDesktop?.pickDirectory) return;
    try {
      const picked = await window.rogerDesktop.pickDirectory();
      if (picked) {
        path = picked;
        if (!name.trim()) {
          const base = picked.split(/[\\/]/).filter(Boolean).pop();
          if (base) {
            name = base;
            syncSuggestedPrefix();
          }
        }
      }
    } catch (err: any) {
      store.showToast(err?.message || 'Could not open folder picker', { variant: 'error' });
    }
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const trimmedName = name.trim();
    if (!trimmedName || prefixValidationError || saving || deleting) return;
    saving = true;
    try {
      const linearTeamKeys = parseTeamKeys(linearTeamKeysInput);
      const nextPrefix = normalizeTicketPrefix(ticketPrefix);
      const runCommandsPayload: RunCommandSpec[] = runCommands
        .map((cmd) => ({
          id: cmd.id,
          label: cmd.label.trim(),
          command: cmd.command.trim(),
          cwd_rel: cmd.cwd_rel.trim() || null,
          url: cmd.url.trim() || null
        }))
        .filter((cmd) => cmd.command.length > 0);
      if (editing) {
        const payload = {
          name: trimmedName,
          ticket_prefix: nextPrefix,
          description: description.trim(),
          path: path.trim(),
          color,
          default_use_worktree: defaultUseWorktree,
          auto_push_on_merge: autoPushOnMerge,
          linear_team_keys: linearTeamKeys,
          run_commands: runCommandsPayload
        };
        await store.updateProject(editing.id, payload);
      } else {
        const payload = {
          name: trimmedName,
          ticket_prefix: nextPrefix,
          description: description.trim(),
          path: path.trim() || null,
          color,
          default_use_worktree: defaultUseWorktree,
          auto_push_on_merge: autoPushOnMerge,
          linear_team_keys: linearTeamKeys,
          run_commands: runCommandsPayload
        };
        await store.createProject(payload);
      }
    } catch (err: any) {
      store.showToast(err?.message || 'Failed to save repo', { variant: 'error' });
    } finally {
      saving = false;
    }
  }

  async function armRemove() {
    if (!editing || saving || deleting) return;
    confirmingRemove = true;
    await tick();
    cancelRemoveEl?.focus();
  }

  async function cancelRemove() {
    confirmingRemove = false;
    await tick();
    removeTriggerEl?.focus();
  }

  // Sits above the Modal's own Escape layer so Escape backs out of the remove confirmation first.
  $effect(() => {
    if (!confirmingRemove) return;
    return untrack(() =>
      registerEscapeLayer('project-modal-remove-confirm', () => {
        if (deleting) return false;
        void cancelRemove();
        return true;
      })
    );
  });

  async function handleDelete() {
    if (!editing || saving || deleting) return;
    deleting = true;
    try {
      await store.deleteProject(editing.id);
    } catch (err: any) {
      store.showToast(err?.message || 'Failed to remove repo', { variant: 'error' });
      confirmingRemove = false;
    } finally {
      deleting = false;
    }
  }

  function handleSwatchKeydown(e: KeyboardEvent, idx: number) {
    let nextIdx = idx;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
      nextIdx = (idx + 1) % BOT_SWATCHES.length;
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
      nextIdx = (idx - 1 + BOT_SWATCHES.length) % BOT_SWATCHES.length;
    } else if (e.key === 'Home') {
      nextIdx = 0;
    } else if (e.key === 'End') {
      nextIdx = BOT_SWATCHES.length - 1;
    } else {
      return;
    }
    e.preventDefault();
    color = BOT_SWATCHES[nextIdx].hex;
    const radios = swatchesEl?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
    radios?.[nextIdx]?.focus();
  }
</script>

<Modal
  bind:this={modalRef}
  open={store.projectModalOpen}
  onClose={closeModal}
  title={editing ? 'Edit Repo Folder' : 'Add Repo Folder'}
  maxWidth="520px"
  {dirty}
  submitting={saving || deleting}
>
  <form id="project-form" class="modal-form" onsubmit={submit}>
    <div class="field-group">
      <div class="field-row">
        <div class="field field-name">
          <label for="proj-name">Name</label>
          <input
            id="proj-name"
            type="text"
            bind:value={name}
            oninput={syncSuggestedPrefix}
            placeholder="my-app"
            required
          />
        </div>
        <div class="field field-prefix">
          <label for="proj-ticket-prefix">Ticket prefix</label>
          <input
            id="proj-ticket-prefix"
            class="prefix-input"
            type="text"
            value={ticketPrefix}
            oninput={handlePrefixInput}
            placeholder="APP"
            maxlength="6"
            autocomplete="off"
            spellcheck="false"
            aria-invalid={showPrefixError ? 'true' : undefined}
            aria-describedby={showPrefixError
              ? 'proj-ticket-prefix-error'
              : linearKeyWarning
                ? 'proj-ticket-prefix-warning'
                : 'proj-ticket-prefix-preview'}
          />
        </div>
      </div>
      {#if showPrefixError}
        <p id="proj-ticket-prefix-error" class="field-error" role="alert" data-no-autofix>
          {prefixValidationError}
        </p>
      {:else if linearKeyWarning}
        <p id="proj-ticket-prefix-warning" class="field-warning">
          <AlertTriangle size={12} aria-hidden="true" />
          <span>Matches Linear team key “{linearKeyWarning}” — internal tickets could look like Linear issues.</span>
        </p>
      {:else if prefixPreview}
        <p id="proj-ticket-prefix-preview" class="field-hint">
          Example ticket: <span class="prefix-preview">{prefixPreview}</span>
        </p>
      {/if}
    </div>

    <div class="field">
      <label for="proj-path">Local Folder Path</label>
      <div class="path-row">
        <input
          id="proj-path"
          type="text"
          bind:value={path}
          placeholder="/Users/you/Documents/coding/my-app"
        />
        {#if window.rogerDesktop?.pickDirectory}
          <button type="button" class="btn btn-secondary" onclick={() => void pickFolder()}>
            <FolderOpen size={14} aria-hidden="true" />
            <span>Browse</span>
          </button>
        {/if}
      </div>
    </div>

    <div class="field">
      <label for="proj-desc">Description (optional)</label>
      <input
        id="proj-desc"
        type="text"
        bind:value={description}
        placeholder="Short note about this repo"
      />
    </div>

    <div class="field">
      <label for="proj-linear-teams">Linear team keys (optional)</label>
      <input
        id="proj-linear-teams"
        type="text"
        bind:value={linearTeamKeysInput}
        oninput={syncSuggestedPrefix}
        placeholder="ENG, AOE"
        autocomplete="off"
        spellcheck="false"
      />
    </div>

    <div class="field">
      <div class="section-header">
        <span id="proj-run-commands-label">Run to test commands (optional)</span>
        <button
          type="button"
          class="btn btn-secondary add-cmd-btn"
          disabled={runCommands.length >= MAX_RUN_COMMANDS}
          onclick={() => void addRunCommand()}
        >
          <Plus size={13} aria-hidden="true" />
          <span>Add command</span>
        </button>
      </div>

      {#if runCommands.length === 0}
        <p class="run-cmd-empty">
          Add runnable targets shown on Review Cards. The first command is the default target.
        </p>
      {:else}
        <div class="run-cmd-list" role="group" aria-labelledby="proj-run-commands-label">
          {#each runCommands as cmd, idx (cmd.key)}
            {@const optionsOpen = expandedRunCmdKeys.includes(cmd.key)}
            <div class="run-cmd-card">
              <div class="run-cmd-card-header">
                <div class="run-cmd-title">
                  <label class="run-cmd-sublabel" for={`proj-run-cmd-${cmd.key}`}>Command</label>
                  {#if idx === 0 && runCommands.length > 1}
                    <span class="primary-badge">Primary</span>
                  {/if}
                </div>
                <div class="run-cmd-actions">
                  {#if idx > 0}
                    <button
                      type="button"
                      class="icon-action-btn"
                      aria-label={idx === 1 ? 'Make command primary' : 'Move command up'}
                      title={idx === 1 ? 'Make primary' : 'Move up'}
                      onclick={() => moveRunCommandUp(idx)}
                    >
                      <ArrowUp size={13} aria-hidden="true" />
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="icon-action-btn danger-action"
                    aria-label="Remove command"
                    title="Remove command"
                    onclick={() => removeRunCommand(cmd.key)}
                  >
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </div>
              </div>

              <input
                id={`proj-run-cmd-${cmd.key}`}
                type="text"
                class="mono-input"
                bind:value={cmd.command}
                placeholder={idx === 0 ? 'cargo run -p aoe-studio' : 'bun run dev'}
                autocomplete="off"
                spellcheck="false"
              />

              <div class="run-cmd-meta-row">
                <div class="run-cmd-subfield">
                  <label class="run-cmd-sublabel" for={`proj-run-label-${cmd.key}`}>Label</label>
                  <input
                    id={`proj-run-label-${cmd.key}`}
                    type="text"
                    bind:value={cmd.label}
                    placeholder={idx === 0 ? 'AoE Studio' : 'Web dev server'}
                  />
                </div>
                <button
                  type="button"
                  class="options-toggle-btn"
                  aria-expanded={optionsOpen}
                  aria-controls={`proj-run-opts-${cmd.key}`}
                  onclick={() => toggleRunCommandOptions(cmd.key)}
                >
                  {#if optionsOpen}
                    <ChevronDown size={13} aria-hidden="true" />
                  {:else}
                    <ChevronRight size={13} aria-hidden="true" />
                  {/if}
                  <span>Subfolder &amp; URL</span>
                </button>
              </div>

              {#if optionsOpen}
                <div id={`proj-run-opts-${cmd.key}`} class="run-cmd-options-grid">
                  <div class="run-cmd-subfield">
                    <label class="run-cmd-sublabel" for={`proj-run-cwd-${cmd.key}`}>Subfolder</label>
                    <input
                      id={`proj-run-cwd-${cmd.key}`}
                      type="text"
                      class="mono-input"
                      bind:value={cmd.cwd_rel}
                      placeholder="apps/web"
                      autocomplete="off"
                      spellcheck="false"
                    />
                  </div>
                  <div class="run-cmd-subfield">
                    <label class="run-cmd-sublabel" for={`proj-run-url-${cmd.key}`}>URL</label>
                    <input
                      id={`proj-run-url-${cmd.key}`}
                      type="text"
                      class="mono-input"
                      bind:value={cmd.url}
                      placeholder="http://localhost:5173"
                      autocomplete="off"
                      spellcheck="false"
                    />
                  </div>
                </div>
              {/if}
            </div>
          {/each}
        </div>
        {#if runCommands.length >= MAX_RUN_COMMANDS}
          <p class="run-cmd-hint">Maximum of {MAX_RUN_COMMANDS} run commands per repo.</p>
        {/if}
      {/if}
    </div>

    <div class="field">
      <label class="worktree-toggle-row" for="proj-default-worktree">
        <span class="worktree-toggle-copy">
          <span id="proj-default-worktree-label" class="worktree-toggle-title">
            <GitFork size={13} aria-hidden="true" />
            <span>Work in isolated worktrees by default</span>
          </span>
          <span id="proj-default-worktree-desc" class="worktree-toggle-desc">
            Runs threads in an isolated git worktree so your primary checkout stays untouched. Turn off to edit this repo in place.
          </span>
        </span>
        <Switch
          id="proj-default-worktree"
          labelledBy="proj-default-worktree-label"
          describedBy="proj-default-worktree-desc"
          bind:checked={defaultUseWorktree}
        />
      </label>
    </div>

    <div class="field">
      <label class="worktree-toggle-row" for="proj-auto-push">
        <span class="worktree-toggle-copy">
          <span id="proj-auto-push-label" class="worktree-toggle-title">
            <Upload size={13} aria-hidden="true" />
            <span>Sync &amp; push to origin on merge</span>
          </span>
          <span id="proj-auto-push-desc" class="worktree-toggle-desc">
            Fetches and fast-forwards the base branch from origin before merging, then pushes merged commits to origin automatically. Skipped for local-only repos without an origin remote.
          </span>
        </span>
        <Switch
          id="proj-auto-push"
          labelledBy="proj-auto-push-label"
          describedBy="proj-auto-push-desc"
          bind:checked={autoPushOnMerge}
        />
      </label>
    </div>

    <div class="field">
      <span id="proj-color-label">Color</span>
      <div
        bind:this={swatchesEl}
        class="swatches"
        role="radiogroup"
        aria-labelledby="proj-color-label"
      >
        {#each BOT_SWATCHES as sw, idx}
          {@const checked = color === sw.hex}
          <button
            type="button"
            class="swatch"
            class:selected={checked}
            style:background={sw.hex}
            role="radio"
            aria-checked={checked}
            aria-label={sw.id}
            tabindex={checked ? 0 : -1}
            onclick={() => (color = sw.hex)}
            onkeydown={(e) => handleSwatchKeydown(e, idx)}
          ></button>
        {/each}
      </div>
    </div>
  </form>

  {#snippet footer()}
    {#if editing && confirmingRemove}
      <div class="confirm-row" role="group" aria-labelledby="proj-remove-consequence">
        <p id="proj-remove-consequence" class="confirm-text" role="alert" data-no-autofix>
          Removes “{editing.name}” from Roger. Files on disk are not touched.
        </p>
        <div class="footer-right">
          <button
            type="button"
            class="btn btn-secondary"
            bind:this={cancelRemoveEl}
            disabled={deleting}
            onclick={() => void cancelRemove()}
          >
            Cancel
          </button>
          <button
            type="button"
            class="btn btn-danger"
            aria-disabled={deleting}
            onclick={() => void handleDelete()}
          >
            <Trash2 size={13} aria-hidden="true" />
            <span>{deleting ? 'Removing…' : 'Remove repo'}</span>
          </button>
        </div>
      </div>
    {:else}
      <div class="footer-row">
        {#if editing}
          <button
            type="button"
            class="btn btn-ghost danger-ghost"
            bind:this={removeTriggerEl}
            disabled={deleting || saving}
            onclick={() => void armRemove()}
          >
            <Trash2 size={13} aria-hidden="true" />
            <span>Remove</span>
          </button>
        {:else}
          <div></div>
        {/if}

        <div class="footer-right">
          <button type="button" class="btn btn-secondary" disabled={saving} onclick={() => modalRef?.requestClose()}>
            Cancel
          </button>
          <button type="submit" form="project-form" class="btn btn-primary" disabled={!canSubmit}>
            {saving ? 'Saving…' : editing ? 'Save' : 'Add Repo'}
          </button>
        </div>
      </div>
    {/if}
  {/snippet}
</Modal>

<style>
  .modal-form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .field-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .field-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 130px;
    gap: 10px;
    align-items: end;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12.5px;
    color: var(--text-secondary);
  }

  .field input {
    width: 100%;
    padding: 8px 10px;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: none;
    color: var(--text-primary);
    font-size: 13.5px;
  }

  .field .prefix-input {
    font-family: var(--font-mono);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .field-hint,
  .field-error,
  .field-warning {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.35;
  }

  .field-hint {
    color: var(--text-muted);
  }

  .prefix-preview {
    font-family: var(--font-mono);
    color: var(--text-secondary);
  }

  .field-error {
    color: var(--danger);
  }

  .field-warning {
    display: inline-flex;
    align-items: flex-start;
    gap: 5px;
    color: var(--warning);
  }

  .field-warning :global(svg) {
    flex: 0 0 auto;
    margin-top: 1px;
  }

  .path-row {
    display: flex;
    gap: 8px;
  }

  .section-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .add-cmd-btn {
    padding: 4px 10px;
    font-size: 12px;
  }

  .run-cmd-empty,
  .run-cmd-hint {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.4;
    color: var(--text-muted);
  }

  .run-cmd-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .run-cmd-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
  }

  .run-cmd-card input {
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    padding: 6px 9px;
    font-size: 12.5px;
  }

  .run-cmd-card input.mono-input {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .run-cmd-card-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .run-cmd-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .run-cmd-sublabel {
    font-size: 11px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .primary-badge {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
    border: 1px solid var(--accent-border);
    color: var(--accent-text);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1.4;
  }

  .run-cmd-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .icon-action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .icon-action-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .icon-action-btn.danger-action:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .run-cmd-meta-row {
    display: flex;
    align-items: flex-end;
    gap: 8px;
  }

  .run-cmd-subfield {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .options-toggle-btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 31px;
    padding: 0 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-secondary);
    font-size: 11.5px;
    cursor: pointer;
  }

  .options-toggle-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .run-cmd-options-grid {
    display: grid;
    grid-template-columns: 1fr 1.4fr;
    gap: 8px;
  }

  .worktree-toggle-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    cursor: pointer;
  }

  .worktree-toggle-row:hover {
    border-color: var(--border-medium);
  }

  .worktree-toggle-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .worktree-toggle-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    font-weight: 500;
    color: var(--text-primary);
  }

  .worktree-toggle-desc {
    font-size: 11.5px;
    line-height: 1.4;
    color: var(--text-muted);
  }

  .swatches {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .swatch {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 2px solid transparent;
    cursor: pointer;
  }

  .swatch.selected {
    border-color: var(--text-strong);
    transform: scale(1.1);
  }

  .footer-row,
  .confirm-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
  }

  .confirm-text {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-primary);
  }

  .footer-right {
    display: flex;
    gap: 8px;
    flex: none;
  }

  .danger-ghost {
    color: var(--danger);
  }
</style>
