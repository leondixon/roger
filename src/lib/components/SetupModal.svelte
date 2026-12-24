<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { ExternalLink, LogIn, RefreshCw, Settings } from 'lucide-svelte';
  import { describeBuild } from '../buildCopy';
  import {
    buildTierPicker,
    buildWriterPicker,
    engineCatalog,
    initialSelections,
    pickTierEffort,
    pickTierModel,
    pickWriterEffort,
    pickWriterModel,
    readyEngines,
    recommendedSelections,
    rememberBuildWriter,
    savedTierChoices,
    TIER_IDS,
    type BuildWritersMap,
    type TierChoice,
    type TierId,
    type TierPicker,
    type TierSelections
  } from '../engineSetup';
  import {
    builtinModelPresets,
    createCustomPreset,
    customModelPresets,
    deleteCustomPreset,
    updateCustomPreset,
    type ResolvedPreset
  } from '../modelPresets';
  import { store } from '../stores/app.svelte';
  import type { SetupEngine, SetupInstallAction, SetupTool } from '../types';
  import Modal from './Modal.svelte';
  import ModelPresetPicker from './settings/ModelPresetPicker.svelte';
  import SettingsSelectMenu from './settings/SettingsSelectMenu.svelte';
  import StatusBadge from './settings/StatusBadge.svelte';
  import type { StatusTone } from './settings/model';
  import Badge from './ui/Badge.svelte';
  import Banner from './ui/Banner.svelte';
  import Button from './ui/Button.svelte';

  const TIER_COPY: Record<TierId, { label: string; description: string }> = {
    dispatcher: { label: 'Dispatcher', description: 'Reads each request and starts the right thread.' },
    main: { label: 'Specs and planning', description: 'Plans, architecture and difficult fixes.' },
    build: { label: 'Build', description: 'Writes the code, with or without a plan.' },
    sub: { label: 'Fast and queries', description: 'Lookups, status checks and read-only audits.' },
    chat: { label: 'Chat and writing', description: 'Slack questions and writing that people read.' },
    modeling_3d: {
      label: '3D modeling',
      description: '3D assets, meshes, geometry, Blender and procedural 3D scenes.'
    }
  };

  let step = $state<'engines' | 'models'>('engines');
  let draft = $state<TierSelections | null>(null);
  let draftWriters = $state<BuildWritersMap>({});
  let rechecking = $state(false);
  let saving = $state(false);
  let saveFailed = $state(false);
  let bodyEl = $state<HTMLDivElement | null>(null);

  const status = $derived(store.setupStatus);
  const engines = $derived(status?.engines ?? []);
  const ready = $derived(readyEngines(engines));
  const gitReady = $derived(status?.tools.find((t) => t.id === 'git')?.ready ?? true);
  const saved = $derived(savedTierChoices(store.settings));
  const catalog = $derived(engineCatalog(engines));
  const selections = $derived(
    step === 'models' && status?.ready ? initialSelections(saved, engines, draft) : null
  );
  const builtinPresets = $derived(builtinModelPresets(engines, store.providerModels));
  const customPresets = $derived(
    customModelPresets(
      store.settings.model_presets,
      selections?.chat ?? saved.chat,
      selections?.modeling_3d ?? saved.modeling_3d,
      store.providerModels
    )
  );
  const readyNames = $derived(
    new Intl.ListFormat('en', { type: 'conjunction' }).format(ready.map((e) => e.name))
  );

  $effect.pre(() => {
    if (!store.setupOpen) return;
    untrack(() => {
      step = store.setupStep;
      draft = null;
      draftWriters = { ...(store.settings.orchestration_build_writers ?? {}) };
      saveFailed = false;
    });
  });

  function engineBadge(engine: SetupEngine): { tone: StatusTone; label: string } {
    if (engine.installing) return { tone: 'neutral', label: 'Installing…' };
    if (engine.state === 'ready') return { tone: 'ok', label: 'Ready' };
    if (engine.state === 'not_installed') return { tone: 'neutral', label: 'Not installed' };
    if (engine.state === 'needs_sign_in') return { tone: 'warn', label: 'Not signed in' };
    if (engine.state === 'needs_runtime') return { tone: 'warn', label: 'Needs Node.js' };
    return { tone: 'warn', label: 'Needs attention' };
  }

  function toolBadge(tool: SetupTool): { tone: StatusTone; label: string } {
    if (tool.installing) return { tone: 'neutral', label: 'Installing…' };
    if (tool.ready) return { tone: 'ok', label: tool.version ? `Ready · ${tool.version}` : 'Ready' };
    if (tool.installed) return { tone: 'warn', label: tool.can_sign_in ? 'Not signed in' : 'Needs attention' };
    return { tone: tool.group === 'optional' ? 'neutral' : 'warn', label: 'Not installed' };
  }

  async function goTo(next: 'engines' | 'models') {
    step = next;
    saveFailed = false;
    // The button that was focused is gone with the old step.
    await tick();
    bodyEl?.focus();
  }

  function chooseModels() {
    draft = initialSelections(saved, engines, draft);
    void goTo('models');
  }

  function useRecommended() {
    draft = recommendedSelections(saved, engines);
    if (draft) draftWriters = rememberBuildWriter(draft.build, draftWriters, catalog);
  }

  function applyPreset(preset: ResolvedPreset) {
    draft = {
      dispatcher: { ...preset.choices.dispatcher, changed: false },
      main: { ...preset.choices.main, changed: false },
      build: { ...preset.choices.build, changed: false },
      sub: { ...preset.choices.sub, changed: false },
      chat: { ...preset.choices.chat, changed: false },
      modeling_3d: { ...preset.choices.modeling_3d, changed: false }
    };
    draftWriters = rememberBuildWriter(preset.choices.build, draftWriters, catalog);
  }

  async function createPreset(name: string) {
    if (!selections) return null;
    const result = createCustomPreset(store.settings.model_presets ?? [], name, selections);
    if (!result) return null;
    const ok = await store.patchSettings({ model_presets: result.next });
    return ok ? result.preset : null;
  }

  async function updatePreset(id: string) {
    if (!selections) return false;
    const next = updateCustomPreset(store.settings.model_presets ?? [], id, selections);
    return await store.patchSettings({ model_presets: next });
  }

  async function deletePreset(id: string) {
    const next = deleteCustomPreset(store.settings.model_presets ?? [], id);
    return await store.patchSettings({ model_presets: next });
  }

  function select(tier: TierId, choice: TierChoice | null) {
    if (!selections || !choice) return;
    draft = { ...selections, [tier]: { ...choice, changed: selections[tier].changed } };
  }

  function selectBuildLead(choice: TierChoice, optionId: string) {
    const before = rememberBuildWriter(choice, draftWriters, catalog);
    const next = pickTierModel('build', choice, optionId, catalog, before);
    if (!next) return;
    draftWriters = rememberBuildWriter(next, before, catalog);
    select('build', next);
  }

  function selectBuildWriter(next: TierChoice | null) {
    if (!next) return;
    draftWriters = rememberBuildWriter(next, draftWriters, catalog);
    select('build', next);
  }

  function openProviderSettings() {
    store.closeSetup();
    store.openSettings('providers');
  }

  async function start() {
    if (!selections) return;
    saving = true;
    saveFailed = false;
    try {
      const finalWriters = rememberBuildWriter(selections.build, draftWriters, catalog);
      saveFailed = !(await store.finishSetup(selections, finalWriters));
    } finally {
      saving = false;
    }
  }

  async function recheck() {
    rechecking = true;
    try {
      await store.refreshSetupStatus(true);
    } finally {
      rechecking = false;
    }
  }

  function openLink(url: string) {
    if (window.rogerDesktop?.openExternal) void window.rogerDesktop.openExternal(url);
    else window.open(url, '_blank', 'noopener');
  }
</script>

{#snippet toolActions(
  id: string,
  install: SetupInstallAction | null,
  canSignIn: boolean,
  installing: boolean,
  installLabel: string,
  variant: 'primary' | 'secondary'
)}
  {#if install?.kind === 'auto'}
    <Button
      {variant}
      size="sm"
      loading={installing}
      title={install.label}
      onclick={() => void store.installSetupTool(id)}
    >
      <span>{installing ? 'Installing…' : installLabel}</span>
    </Button>
  {:else if install?.kind === 'link'}
    <Button {variant} size="sm" onclick={() => openLink(install.url)}>
      <ExternalLink size={12} aria-hidden="true" />
      <span>{install.label}</span>
    </Button>
  {/if}
  {#if canSignIn}
    <Button {variant} size="sm" onclick={() => void store.signInSetupTool(id)}>
      <LogIn size={12} aria-hidden="true" />
      <span>Sign in</span>
    </Button>
  {/if}
{/snippet}

{#snippet selects(
  id: string,
  name: string,
  picker: TierPicker,
  onModel: (id: string) => void,
  onEffort: (id: string) => void,
  keepEffortSpace: boolean
)}
  <span class="sr-only" id={`setup-${id}-model-label`}>{name} model</span>
  <div class="pick-model">
    <SettingsSelectMenu
      id={`setup-${id}-model`}
      labelId={`setup-${id}-model-label`}
      options={picker.options}
      value={picker.value}
      disabled={picker.disabled}
      onSelect={onModel}
    />
  </div>
  {#if picker.effortOptions.length > 0}
    <span class="sr-only" id={`setup-${id}-effort-label`}>{name} effort</span>
    <div class="pick-effort">
      <SettingsSelectMenu
        id={`setup-${id}-effort`}
        labelId={`setup-${id}-effort-label`}
        options={picker.effortOptions}
        value={picker.effort}
        onSelect={onEffort}
      />
    </div>
  {:else if keepEffortSpace}
    <span class="pick-gap"></span>
  {/if}
{/snippet}

<Modal
  open={store.setupOpen}
  onClose={() => store.closeSetup()}
  title={selections ? 'Choose your models' : 'Connect your AI engines'}
  subtitle={selections
    ? 'Roger picks one of these for each kind of work. You can change them in Settings.'
    : 'Roger works with whatever you have on this Mac. Any one of these is enough.'}
  maxWidth="640px"
  submitting={saving}
>
  <div class="setup-body" tabindex="-1" bind:this={bodyEl} data-no-autofix>
    {#if store.setupError}
      <Banner tone="error" compact>
        Couldn't check this Mac. {store.setupError}
        {#snippet actions()}
          <Button size="xs" variant="secondary" loading={rechecking} onclick={() => void recheck()}>
            Retry
          </Button>
        {/snippet}
      </Banner>
    {/if}

    {#if !status}
      {#if !store.setupError}
        <p class="muted">Checking this Mac…</p>
      {/if}
    {:else if selections}
      <div class="note">
        <span>Showing models from {readyNames}.</span>
        <Button size="sm" onclick={() => void goTo('engines')}>Add an engine</Button>
      </div>
      {#if saveFailed}
        <Banner tone="error" compact>Couldn't save your choices. Try again.</Banner>
      {/if}
      <ul class="rows">
        <li class="row">
          <div class="row-main">
            <div class="row-title">
              <strong id="setup-preset-label">Preset</strong>
            </div>
            <span class="description">Switch all six models at once, or save your own.</span>
          </div>
          <div class="pick-preset">
            <ModelPresetPicker
              id="setup-preset"
              labelId="setup-preset-label"
              choices={selections}
              {builtinPresets}
              {customPresets}
              disabled={saving}
              onSelect={applyPreset}
              onCreate={createPreset}
              onUpdate={updatePreset}
              onDelete={deletePreset}
            />
          </div>
        </li>
        {#each TIER_IDS as tier (tier)}
          {@const choice = selections[tier]}
          {@const picker = buildTierPicker(tier, choice, catalog)}
          {@const copy = TIER_COPY[tier]}
          <li class="row">
            <div class="row-main">
              <div class="row-title">
                <strong>{copy.label}</strong>
                {#if choice.changed}
                  <Badge tone="warning" pill>Changed</Badge>
                {/if}
              </div>
              <span class="description">
                {tier === 'build'
                  ? describeBuild(choice, store.providerModels).window
                  : copy.description}
              </span>
            </div>
            {#if tier === 'build'}
              {@const writer = buildWriterPicker(choice, catalog)}
              <div class="roles">
                <div class="pick">
                  <span class="role" aria-hidden="true">Lead</span>
                  {@render selects(
                    tier,
                    'Build lead',
                    picker,
                    (v) => selectBuildLead(choice, v),
                    (v) => select(tier, pickTierEffort(tier, choice, v, catalog)),
                    true
                  )}
                </div>
                {#if writer}
                  <div class="pick">
                    <span class="role" aria-hidden="true">Writer</span>
                    {@render selects(
                      'build-writer',
                      'Build writer',
                      writer,
                      (v) => selectBuildWriter(pickWriterModel(choice, v, catalog)),
                      (v) => selectBuildWriter(pickWriterEffort(choice, v, catalog)),
                      true
                    )}
                  </div>
                {/if}
              </div>
            {:else}
              <div class="pick">
                {@render selects(
                  tier,
                  copy.label,
                  picker,
                  (v) => select(tier, pickTierModel(tier, choice, v, catalog)),
                  (v) => select(tier, pickTierEffort(tier, choice, v, catalog)),
                  false
                )}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
      <div class="fallback-note">
        <span class="muted">Fallback models for when a provider hits its limit are in Settings.</span>
        <Button variant="ghost" size="xs" disabled={saving} onclick={openProviderSettings}>
          Open Settings
        </Button>
      </div>
    {:else}
      <ul class="rows">
        {#each engines as engine (engine.id)}
          {@const badge = engineBadge(engine)}
          <li class="row">
            <div class="row-main">
              <div class="row-title">
                <strong>{engine.name}</strong>
                <StatusBadge tone={badge.tone} label={badge.label} />
              </div>
              <span class="description">{engine.detail}</span>
              {#if engine.last_error}
                <span class="error" role="alert">{engine.last_error}</span>
              {/if}
            </div>
            <div class="row-actions">
              {#if engine.state !== 'ready' && engine.action_tool_id}
                {@render toolActions(
                  engine.action_tool_id,
                  engine.install,
                  engine.can_sign_in,
                  engine.installing,
                  engine.state === 'needs_runtime' ? 'Install Node.js' : 'Install',
                  ready.length > 0 ? 'secondary' : 'primary'
                )}
              {:else if !engine.builtin && (engine.state === 'needs_sign_in' || engine.state === 'error')}
                <Button size="sm" onclick={() => store.openAgentSettings()}>
                  <Settings size={12} aria-hidden="true" />
                  <span>Open settings</span>
                </Button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>

      <details open={!gitReady}>
        <summary>Other tools</summary>
        <ul class="rows">
          {#each status.tools as tool (tool.id)}
            {@const badge = toolBadge(tool)}
            <li class="row">
              <div class="row-main">
                <div class="row-title">
                  <strong>{tool.name}</strong>
                  <StatusBadge tone={badge.tone} label={badge.label} />
                </div>
                <span class="description">{tool.purpose}</span>
                {#if !tool.ready && tool.detail}
                  <span class="muted">{tool.detail}</span>
                {/if}
                {#if tool.last_error}
                  <span class="error" role="alert">{tool.last_error}</span>
                {/if}
              </div>
              <div class="row-actions">
                {@render toolActions(
                  tool.id,
                  tool.install,
                  tool.can_sign_in,
                  tool.installing,
                  'Install',
                  tool.group === 'optional' ? 'secondary' : 'primary'
                )}
              </div>
            </li>
          {/each}
        </ul>
        {#if !status.homebrew}
          <p class="muted">
            Homebrew isn't installed, so optional tools link to their download pages instead of
            installing in one click.
          </p>
        {/if}
      </details>
    {/if}
  </div>

  {#snippet footer()}
    <div class="footer">
      {#if selections}
        <Button variant="ghost" size="sm" disabled={saving} onclick={() => void goTo('engines')}>
          Back
        </Button>
        <div class="footer-actions">
          <Button size="sm" disabled={saving} onclick={useRecommended}>Use recommended</Button>
          <Button variant="primary" size="sm" loading={saving} onclick={() => void start()}>
            {store.setupStep === 'models' ? 'Save' : 'Start using Roger'}
          </Button>
        </div>
      {:else}
        <Button variant="ghost" size="sm" onclick={() => store.closeSetup()}>Set up later</Button>
        <div class="footer-actions">
          <Button size="sm" loading={rechecking} onclick={() => void recheck()}>
            {#if !rechecking}<RefreshCw size={12} aria-hidden="true" />{/if}
            <span>Re-check</span>
          </Button>
          <Button variant="primary" size="sm" disabled={!status?.ready} onclick={chooseModels}>
            Choose models
          </Button>
        </div>
      {/if}
    </div>
  {/snippet}
</Modal>

<style>
  .setup-body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 330px;
  }

  .setup-body:focus {
    outline: none;
  }

  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 12px 0;
  }

  .row + .row {
    border-top: 1px solid var(--border-subtle);
  }

  .row-main {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .row-title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    color: var(--text-primary);
  }

  .fallback-note {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .description {
    color: var(--text-secondary);
    font-size: 12px;
  }

  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }

  .error {
    color: var(--danger);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .row-actions,
  .pick,
  .roles {
    flex: none;
    display: flex;
    gap: 6px;
  }

  .pick-preset {
    flex: none;
  }

  .pick-preset :global(.preset-trigger) {
    width: 288px;
  }

  .roles {
    flex-direction: column;
  }

  .role {
    align-self: center;
    width: 42px;
    margin-right: 4px;
    color: var(--text-secondary);
    font-size: 12px;
    text-align: right;
  }

  .pick-model :global(.menu-trigger) {
    width: 178px;
  }

  .pick-effort :global(.menu-trigger),
  .pick-gap {
    width: 104px;
  }

  .note {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-size: 12px;
  }

  summary {
    color: var(--text-secondary);
    font-size: 12px;
    cursor: pointer;
  }

  .footer,
  .footer-actions {
    display: flex;
    gap: 8px;
  }

  .footer {
    justify-content: space-between;
    width: 100%;
  }

  @media (max-width: 560px) {
    .row {
      flex-direction: column;
      align-items: stretch;
    }

    .role {
      text-align: left;
    }

    .roles .pick-model {
      flex: 1;
      min-width: 0;
    }

    .roles .pick-model :global(.menu-trigger) {
      width: 100%;
    }

    .pick-preset :global(.preset-trigger) {
      width: 100%;
    }
  }
</style>
