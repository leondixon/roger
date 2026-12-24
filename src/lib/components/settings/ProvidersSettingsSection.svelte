<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { Cpu, Flag, Gauge, Layers, RefreshCw, Sparkles, Trash2 } from 'lucide-svelte';
  import { describeBuild } from '../../buildCopy';
  import {
    buildTierPicker,
    buildWriterPicker,
    engineCatalog,
    missingAgent,
    excludeAgentFromCatalog,
    fallbackTierChoices,
    pickTierEffort,
    pickTierModel,
    pickWriterEffort,
    pickWriterModel,
    providerCatalog,
    readyEngines,
    rememberBuildWriter,
    savedTierChoices,
    TIER_IDS,
    tierSettingsPatch,
    type BuildWritersMap,
    type TierCatalog,
    type TierChoice,
    type TierId
  } from '../../engineSetup';
  import {
    builtinModelPresets,
    createCustomPreset,
    customModelPresets,
    deleteCustomPreset,
    presetSettingsPatch,
    updateCustomPreset,
    type ResolvedPreset
  } from '../../modelPresets';
  import {
    buildModelFamiliesForAgent,
    buildUnifiedModelFamilies,
    findFamilyForModel,
    formatCompactTaskModelLabel,
    resolveEffortForModel,
    resolveModelForEffort,
    type EffortLevel,
    type EffortVariant,
    type ModelFamily
  } from '../../models';
  import {
    formatFeedbackRelativeTime,
    formatRoutingTierLabel
  } from '../../orchestratorRoutingFeedback';
  import { getPermissionModesForAgent } from '../../permissions';
  import { activeProfileBanner } from '../../providerLimits';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    AppSettings,
    IntegrationCheck,
    PerformanceStripStyle,
    ProviderProfileId
  } from '../../types';
  import Badge from '../ui/Badge.svelte';
  import Banner from '../ui/Banner.svelte';
  import Button from '../ui/Button.svelte';
  import SegmentedControl from '../ui/SegmentedControl.svelte';
  import Switch from '../ui/Switch.svelte';
  import HighlightText from './HighlightText.svelte';
  import type { SectionId, StatusTone } from './model';
  import ModelPresetPicker from './ModelPresetPicker.svelte';
  import type { SettingsSearch } from './search.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingsSelectMenu, { type MenuOption } from './SettingsSelectMenu.svelte';
  import StatusBadge from './StatusBadge.svelte';
  import TextInput from './TextInput.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
  }

  let { search, onOpen }: Props = $props();

  type AutoSaveKey = 'antigravity_cli_path' | 'claude_cli_path';
  type ModelKey = 'antigravity_model' | 'claude_model';
  const DEFAULT_EFFORT: EffortLevel = 'medium';

  type EffortFeedbackKey = 'antigravity_effort' | 'claude_effort';
  type PermissionKey = 'antigravity_permission_mode' | 'claude_permission_mode';
  type SavedFeedbackKey =
    | AutoSaveKey
    | ModelKey
    | EffortFeedbackKey
    | PermissionKey
    | 'orch-preset'
    | `${string}-${TierId}-${'model' | 'effort'}`
    | `${string}-writer-${'model' | 'effort'}`;
  type IntegrationId = 'antigravity' | 'claude_code';

  interface ProviderStatus {
    tone: StatusTone;
    label: string;
  }

  interface ProviderSpec {
    entryId: string;
    integrationId: IntegrationId;
    agentId: 'agy' | 'claude';
    title: string;
    idPrefix: string;
    status: ProviderStatus;
    check: IntegrationCheck | undefined;
    cliKey: AutoSaveKey;
    modelKey: ModelKey;
    effortFeedbackKey: EffortFeedbackKey;
    permKey: PermissionKey;
    cliPlaceholder: string;
    families: ModelFamily[];
    activeFamily: ModelFamily | null;
    modelOptions: MenuOption[];
    selectedModelValue: string;
    activeEffort: EffortVariant | null;
    effortOptions: MenuOption[];
    modes: MenuOption[];
  }

  const TIER_ROWS: Record<
    TierId,
    { label: string; description: string; effortLabel: string; effortDescription: string }
  > = {
    dispatcher: {
      label: 'Dispatcher (Roger)',
      description: 'Fast model for the launcher pill — classifies prompts, dispatches threads, and answers direct questions.',
      effortLabel: 'Dispatcher effort',
      effortDescription: 'Reasoning depth for Roger’s launcher dispatcher.'
    },
    main: {
      label: 'Specs & complex work (main)',
      description: 'Deep reasoning tier for Stage-1 specs/plans, architecture, and complex or stateful bug fixes.',
      effortLabel: 'Specs & complex effort',
      effortDescription: 'Reasoning depth for specs, architecture, and complex bug threads.'
    },
    build: {
      label: 'Build lead',
      description: 'Implementation tier for direct builds and Plan Card Stage-2 execution.',
      effortLabel: 'Build lead effort',
      effortDescription: 'Reasoning depth for the model that leads a build.'
    },
    sub: {
      label: 'Fast & queries (sub)',
      description: 'Fast worker tier for Linear lookups, status checks, read-only audits, scouting, and simple ops.',
      effortLabel: 'Fast & queries effort',
      effortDescription: 'Reasoning depth for fast query, lookup, and scouting threads.'
    },
    chat: {
      label: 'Chat model',
      description: 'Answers Slack questions and writes messages and announcements for people to read. Launcher replies use the dispatcher.',
      effortLabel: 'Chat effort',
      effortDescription: 'Reasoning depth for Slack questions and writing.'
    },
    modeling_3d: {
      label: '3D modeling',
      description: '3D assets, meshes, geometry, Blender, CAD and procedural 3D scenes.',
      effortLabel: '3D modeling effort',
      effortDescription: 'Reasoning depth for 3D modeling threads.'
    }
  };

  const PROFILE_TABS: { value: ProviderProfileId; label: string }[] = [
    { value: 'all', label: 'All available' },
    { value: 'claude_limit', label: 'If Claude runs out' },
    { value: 'antigravity_limit', label: 'If Antigravity runs out' }
  ];

  const FALLBACK_PROFILES = {
    claude_limit: { agentId: 'claude', key: 'fallback_on_claude_limit', idPrefix: 'orch-claude-limit' },
    antigravity_limit: {
      agentId: 'agy',
      key: 'fallback_on_antigravity_limit',
      idPrefix: 'orch-antigravity-limit'
    }
  } as const;

  type FallbackKey = (typeof FALLBACK_PROFILES)[keyof typeof FALLBACK_PROFILES]['key'];

  const AUTO_SAVE_MS = 400;
  const SAVED_HINT_MS = 2000;

  let testingId = $state<IntegrationId | null>(null);
  let refreshingModels = $state(false);
  let refreshingUsage = $state(false);
  let deletingFeedbackId = $state<string | null>(null);
  let clearingFeedback = $state(false);
  let confirmingClearFeedback = $state(false);
  let destroyed = false;

  // Local drafts so an in-flight save can't overwrite what the user is still typing.
  let fieldDrafts = $state<Record<AutoSaveKey, string>>({
    antigravity_cli_path: store.settings.antigravity_cli_path ?? '',
    claude_cli_path: store.settings.claude_cli_path ?? ''
  });
  let savedField = $state<SavedFeedbackKey | null>(null);
  const saveTimers = new Map<AutoSaveKey, ReturnType<typeof setTimeout>>();
  let savedHintTimer: ReturnType<typeof setTimeout> | null = null;

  function providerStatus(check: IntegrationCheck | undefined, bin: string, loginCmd: string): ProviderStatus {
    if (!check) return { tone: 'neutral', label: 'Checking…' };
    if (check.available) return { tone: 'ok', label: check.version ? `Connected · ${check.version}` : 'Connected' };
    if (!check.binary_path) return { tone: 'neutral', label: `Not found · Install ${bin}` };
    if (/sign(ed)? in|log ?in|authenticat/i.test(check.detail)) {
      return { tone: 'neutral', label: `Not signed in · Run ${loginCmd}` };
    }
    return { tone: 'error', label: 'Error · See details' };
  }

  function buildProviderModelState(agentId: 'agy' | 'claude', modelKey: ModelKey) {
    const families = buildModelFamiliesForAgent(agentId, store.providerModels, store.agents);
    const storedModel = (store.settings[modelKey] ?? '').trim();
    const activeFamily = findFamilyForModel(storedModel, families, agentId);
    const modelOptions: MenuOption[] = families.map((fam) => ({
      id: fam.key,
      name: fam.label
    }));
    if (!activeFamily && storedModel) {
      modelOptions.unshift({
        id: storedModel,
        name: storedModel,
        description: 'Custom model ID'
      });
    }
    const supportedEfforts = activeFamily?.supportedEfforts ?? [];
    const activeEffort = resolveEffortForModel(storedModel, activeFamily, DEFAULT_EFFORT);
    const effortOptions: MenuOption[] =
      supportedEfforts.length >= 2
        ? supportedEfforts.map((v) => ({ id: v.id, name: v.label }))
        : [];
    return {
      families,
      activeFamily,
      modelOptions,
      selectedModelValue: activeFamily?.key ?? storedModel,
      activeEffort,
      effortOptions
    };
  }

  const savedTiers = $derived(savedTierChoices(store.settings));
  const savedBuildWriters = $derived<BuildWritersMap>(
    store.settings.orchestration_build_writers ?? {}
  );
  const tierCatalog = $derived(
    store.setupStatus
      ? engineCatalog(store.setupStatus.engines)
      : providerCatalog(
          buildUnifiedModelFamilies(store.providerModels, store.agents, store.integrations)
        )
  );
  const builtinPresets = $derived(
    builtinModelPresets(store.setupStatus?.engines ?? null, store.providerModels)
  );
  const customPresets = $derived(
    customModelPresets(
      store.settings.model_presets,
      savedTiers.chat,
      savedTiers.modeling_3d,
      store.providerModels
    )
  );

  async function applyPreset(preset: ResolvedPreset) {
    const saved = await store.patchSettings(
      presetSettingsPatch(preset.choices, savedBuildWriters, tierCatalog)
    );
    if (saved && !destroyed) flashSaved('orch-preset');
  }

  async function createPreset(name: string) {
    const result = createCustomPreset(store.settings.model_presets ?? [], name, savedTiers);
    if (!result) return null;
    const saved = await store.patchSettings({ model_presets: result.next });
    if (saved && !destroyed) flashSaved('orch-preset');
    return saved ? result.preset : null;
  }

  async function updatePreset(id: string) {
    const next = updateCustomPreset(store.settings.model_presets ?? [], id, savedTiers);
    const saved = await store.patchSettings({ model_presets: next });
    if (saved && !destroyed) flashSaved('orch-preset');
    return saved;
  }

  async function deletePreset(id: string) {
    const next = deleteCustomPreset(store.settings.model_presets ?? [], id);
    const saved = await store.patchSettings({ model_presets: next });
    if (saved && !destroyed) flashSaved('orch-preset');
    return saved;
  }

  async function saveTier(
    tier: TierId,
    choice: TierChoice | null,
    hint: SavedFeedbackKey,
    buildWriters?: BuildWritersMap
  ) {
    if (!choice) return;
    const patch: Partial<AppSettings> = tierSettingsPatch(tier, choice);
    if (buildWriters) patch.orchestration_build_writers = buildWriters;
    const saved = await store.patchSettings(patch);
    if (saved && !destroyed) flashSaved(hint);
  }

  let profileTab = $state<ProviderProfileId>('all');
  let loadingLimits = $state(true);
  let checkingLimits = $state(false);

  const limits = $derived(store.providerLimits);
  const autoSwitch = $derived(store.settings.auto_switch_on_provider_limit ?? true);
  const needsSecondEngine = $derived(
    store.setupStatus !== null && readyEngines(store.setupStatus.engines).length < 2
  );
  const limitBanner = $derived(limits ? activeProfileBanner(limits, Date.now()) : null);

  const profileOptions = $derived(
    PROFILE_TABS.map(({ value, label }) =>
      limits?.active_profile === value
        ? {
            value,
            label,
            icon: value === 'all' && !limits.all_exhausted ? okDot : limitDot,
            ariaLabel: `${label}, active now`
          }
        : { value, label }
    )
  );

  const fallback = $derived.by(() => {
    if (profileTab === 'all') return null;
    const spec = FALLBACK_PROFILES[profileTab];
    const catalog = excludeAgentFromCatalog(tierCatalog, spec.agentId);
    const saved = store.settings[spec.key] ?? {};
    return {
      ...spec,
      catalog,
      customized: Object.values(saved).some(Boolean),
      choices: fallbackTierChoices(saved, limits?.defaults[profileTab] ?? null, catalog.engines)
    };
  });

  async function saveFallbackTier(
    key: FallbackKey,
    tier: TierId,
    current: TierChoice,
    next: TierChoice | null,
    hint: SavedFeedbackKey
  ) {
    if (!next || (next.agent === current.agent && next.model === current.model)) return;
    const saved = await store.patchSettings({ [key]: { ...store.settings[key], [tier]: next } });
    if (saved && !destroyed) flashSaved(hint);
  }

  async function loadLimits() {
    loadingLimits = true;
    await store.loadProviderLimits();
    loadingLimits = false;
  }

  async function checkLimits() {
    checkingLimits = true;
    try {
      await store.checkProviderLimits();
    } finally {
      checkingLimits = false;
    }
  }

  function openSetup() {
    store.settingsOpen = false;
    store.openSetup();
  }

  function engineName(agentId: string): string {
    return store.setupStatus?.engines.find((e) => e.id === agentId)?.name ?? agentId;
  }

  function permissionModes(agent: 'agy' | 'claude'): MenuOption[] {
    return getPermissionModesForAgent(agent, store.providerModels, store.agents).map((m) => ({
      id: m.id,
      name: m.name,
      description: m.description
    }));
  }

  const providerSpecs = $derived<ProviderSpec[]>([
    {
      entryId: 'provider-antigravity',
      integrationId: 'antigravity',
      agentId: 'agy',
      title: 'Antigravity',
      idPrefix: 'agy',
      status: providerStatus(store.integrations?.antigravity, 'agy', 'agy acp --login'),
      check: store.integrations?.antigravity,
      cliKey: 'antigravity_cli_path',
      modelKey: 'antigravity_model',
      effortFeedbackKey: 'antigravity_effort',
      permKey: 'antigravity_permission_mode',
      cliPlaceholder: 'agy',
      ...buildProviderModelState('agy', 'antigravity_model'),
      modes: permissionModes('agy')
    },
    {
      entryId: 'provider-claude',
      integrationId: 'claude_code',
      agentId: 'claude',
      title: 'Claude Code',
      idPrefix: 'claude',
      status: providerStatus(store.integrations?.claude_code, 'claude', 'claude auth login'),
      check: store.integrations?.claude_code,
      cliKey: 'claude_cli_path',
      modelKey: 'claude_model',
      effortFeedbackKey: 'claude_effort',
      permKey: 'claude_permission_mode',
      cliPlaceholder: 'claude',
      ...buildProviderModelState('claude', 'claude_model'),
      modes: permissionModes('claude')
    }
  ]);

  onMount(() => {
    void store.refreshIntegrations();
    void loadLimits();
    if (!store.setupStatus) void store.refreshSetupStatus();
    if (!store.antigravityUsage) void store.refreshAntigravityUsage(false);
    if (!store.claudeUsage) void store.refreshClaudeUsage(false);
    void orchestratorStore.loadRoutingFeedback(true).catch(() => {
      // Non-critical if backend not ready yet
    });
  });

  onDestroy(() => {
    destroyed = true;
    for (const key of [...saveTimers.keys()]) void flushSave(key);
    if (savedHintTimer) clearTimeout(savedHintTimer);
  });

  function updateDraft(key: AutoSaveKey, value: string) {
    fieldDrafts[key] = value;
    const pending = saveTimers.get(key);
    if (pending) clearTimeout(pending);
    saveTimers.set(key, setTimeout(() => void flushSave(key), AUTO_SAVE_MS));
  }

  async function flushSave(key: AutoSaveKey) {
    const pending = saveTimers.get(key);
    if (pending) clearTimeout(pending);
    saveTimers.delete(key);
    const value = fieldDrafts[key];
    if (value === store.settings[key]) return;
    await store.patchSettings({ [key]: value });
    if (destroyed) return;
    // patchSettings reports its own failures; only confirm when the server echoed our value.
    if (store.settings[key] !== value) return;
    flashSaved(key);
  }

  function flashSaved(key: SavedFeedbackKey) {
    savedField = key;
    if (savedHintTimer) clearTimeout(savedHintTimer);
    savedHintTimer = setTimeout(() => {
      if (savedField === key) savedField = null;
    }, SAVED_HINT_MS);
  }

  async function saveModelFamily(spec: ProviderSpec, familyKey: string) {
    const family = spec.families.find((f) => f.key === familyKey);
    if (!family) return;
    const desiredEffort: EffortLevel = spec.activeEffort?.id ?? DEFAULT_EFFORT;
    const nextModelId = resolveModelForEffort(family, desiredEffort);
    if (nextModelId === store.settings[spec.modelKey]) return;
    await store.patchSettings({ [spec.modelKey]: nextModelId });
    if (destroyed || store.settings[spec.modelKey] !== nextModelId) return;
    flashSaved(spec.modelKey);
  }

  async function saveEffort(spec: ProviderSpec, effortId: string) {
    if (!spec.activeFamily) return;
    const nextModelId = resolveModelForEffort(spec.activeFamily, effortId as EffortLevel);
    if (nextModelId === store.settings[spec.modelKey]) return;
    await store.patchSettings({ [spec.modelKey]: nextModelId });
    if (destroyed || store.settings[spec.modelKey] !== nextModelId) return;
    flashSaved(spec.effortFeedbackKey);
  }

  async function savePermissionMode(key: PermissionKey, value: string) {
    await store.patchSettings({ [key]: value });
    if (destroyed || store.settings[key] !== value) return;
    flashSaved(key);
  }

  async function runTest(id: IntegrationId) {
    testingId = id;
    try {
      const check = await store.testIntegration(id);
      store.showToast(`${check.name}: ${check.available ? 'Connected' : 'Not ready — see details'}`, {
        variant: check.available ? 'success' : 'info'
      });
    } catch (e: any) {
      store.showToast(e?.message || 'Test failed', { variant: 'error', autoFix: false });
    } finally {
      testingId = null;
    }
  }

  async function refreshModels() {
    refreshingModels = true;
    try {
      await store.refreshProviderModels(true);
      store.showToast('Models refreshed', { variant: 'success' });
    } finally {
      refreshingModels = false;
    }
  }

  async function refreshUsage() {
    refreshingUsage = true;
    try {
      await store.refreshAllUsage(true);
    } finally {
      refreshingUsage = false;
    }
  }

  async function deleteRoutingFeedbackItem(id: string) {
    if (deletingFeedbackId) return;
    deletingFeedbackId = id;
    confirmingClearFeedback = false;
    try {
      await orchestratorStore.deleteRoutingFeedback(id);
      store.showToast('Removed routing refinement');
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to remove routing refinement');
    } finally {
      deletingFeedbackId = null;
    }
  }

  const STRIP_STYLE_OPTIONS: { value: PerformanceStripStyle; label: string }[] = [
    { value: 'chips', label: '3-Chip' },
    { value: 'compact', label: 'Compact' }
  ];

  type ComputeNumKey =
    | 'compute_max_cpu_pct'
    | 'compute_max_gpu_pct'
    | 'compute_max_ram_pct'
    | 'compute_max_concurrent_tasks'
    | 'compute_max_heavy_commands'
    | 'compute_sleep_idle_minutes';

  function clampInt(raw: string, min: number, max: number, fallback: number): number {
    const parsed = Number.parseInt(raw, 10);
    if (!Number.isFinite(parsed)) return fallback;
    return Math.max(min, Math.min(max, parsed));
  }

  async function saveComputeNumber(key: ComputeNumKey, raw: string, min: number, max: number, fallback: number) {
    const next = clampInt(raw, min, max, fallback);
    if (store.settings[key] === next) return;
    await store.patchSettings({ [key]: next });
  }

  async function clearAllRoutingFeedback() {
    if (!confirmingClearFeedback) {
      confirmingClearFeedback = true;
      return;
    }
    if (clearingFeedback) return;
    clearingFeedback = true;
    try {
      await orchestratorStore.clearRoutingFeedback();
      confirmingClearFeedback = false;
      store.showToast('Cleared all routing refinements');
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to clear routing refinements');
    } finally {
      clearingFeedback = false;
    }
  }
</script>

{#snippet savedHint(key: SavedFeedbackKey)}
  <span class="saved-hint" aria-live="polite">{savedField === key ? 'Saved ✓' : ''}</span>
{/snippet}

{#snippet writerRows(
  choice: TierChoice,
  catalog: TierCatalog,
  idPrefix: string,
  onSave: (next: TierChoice | null, hint: SavedFeedbackKey, writers?: BuildWritersMap) => void,
  remembered?: BuildWritersMap
)}
  {@const writer = buildWriterPicker(choice, catalog)}
  {#if writer}
    <SettingRow
      label="Build writer"
      labelId={`${idPrefix}-writer-model-label`}
      description="Writes the code for the lead; research stays up to the lead."
    >
      {#if savedField === `${idPrefix}-writer-model`}
        <span class="saved-hint" role="status">Saved</span>
      {/if}
      <SettingsSelectMenu
        id={`${idPrefix}-writer-model`}
        labelId={`${idPrefix}-writer-model-label`}
        options={writer.options}
        value={writer.value}
        disabled={writer.disabled}
        onSelect={(v) => {
          const next = pickWriterModel(choice, v, catalog);
          onSave(
            next,
            `${idPrefix}-writer-model`,
            next && remembered ? rememberBuildWriter(next, remembered, catalog) : undefined
          );
        }}
      />
    </SettingRow>

    {#if writer.effortOptions.length > 0}
      <SettingRow
        label="Build writer effort"
        labelId={`${idPrefix}-writer-effort-label`}
        description="Reasoning depth for the model that writes the code."
      >
        {#if savedField === `${idPrefix}-writer-effort`}
          <span class="saved-hint" role="status">Saved</span>
        {/if}
        <SettingsSelectMenu
          id={`${idPrefix}-writer-effort`}
          labelId={`${idPrefix}-writer-effort-label`}
          options={writer.effortOptions}
          value={writer.effort}
          onSelect={(v) => {
            const next = pickWriterEffort(choice, v, catalog);
            onSave(
              next,
              `${idPrefix}-writer-effort`,
              next && remembered ? rememberBuildWriter(next, remembered, catalog) : undefined
            );
          }}
        />
      </SettingRow>
    {/if}
  {/if}
{/snippet}

{#snippet okDot()}
  <span class="profile-dot ok"></span>
{/snippet}

{#snippet limitDot()}
  <span class="profile-dot"></span>
{/snippet}

{#snippet tierRow(
  tier: TierId,
  choice: TierChoice,
  catalog: TierCatalog,
  idPrefix: string,
  onSave: (next: TierChoice | null, hint: SavedFeedbackKey, writers?: BuildWritersMap) => void,
  remembered?: BuildWritersMap
)}
  {@const picker = buildTierPicker(tier, choice, catalog)}
  {@const row = TIER_ROWS[tier]}
  <SettingRow
    label={row.label}
    labelId={`${idPrefix}-${tier}-model-label`}
    description={tier === 'build'
      ? describeBuild(choice, store.providerModels).settings
      : row.description}
  >
    {#if savedField === `${idPrefix}-${tier}-model`}
      <span class="saved-hint" role="status">Saved</span>
    {/if}
    <SettingsSelectMenu
      id={`${idPrefix}-${tier}-model`}
      labelId={`${idPrefix}-${tier}-model-label`}
      options={picker.options}
      value={picker.value}
      onSelect={(v) => {
        const before =
          tier === 'build' && remembered
            ? rememberBuildWriter(choice, remembered, catalog)
            : undefined;
        const next = pickTierModel(
          tier,
          choice,
          v,
          catalog,
          tier === 'build' ? (before ?? savedBuildWriters) : undefined
        );
        onSave(
          next,
          `${idPrefix}-${tier}-model`,
          next && before ? rememberBuildWriter(next, before, catalog) : undefined
        );
      }}
    />
  </SettingRow>

  {#if !picker.ready}
    <div class="tier-warning">
      <Banner tone="warning" compact>
        {engineName(missingAgent(tier, choice, catalog.engines ?? []) ?? choice.agent)} isn't ready, so this model can't run.
        {#snippet actions()}
          <Button size="xs" variant="secondary" onclick={openSetup}>Open setup</Button>
        {/snippet}
      </Banner>
    </div>
  {/if}

  {#if picker.effortOptions.length > 0}
    <SettingRow
      label={row.effortLabel}
      labelId={`${idPrefix}-${tier}-effort-label`}
      description={row.effortDescription}
    >
      {#if savedField === `${idPrefix}-${tier}-effort`}
        <span class="saved-hint" role="status">Saved</span>
      {/if}
      <SettingsSelectMenu
        id={`${idPrefix}-${tier}-effort`}
        labelId={`${idPrefix}-${tier}-effort-label`}
        options={picker.effortOptions}
        value={picker.effort}
        onSelect={(v) =>
          onSave(pickTierEffort(tier, choice, v, catalog), `${idPrefix}-${tier}-effort`)}
      />
    </SettingRow>
  {/if}

  {#if tier === 'build'}
    {@render writerRows(choice, catalog, idPrefix, onSave, remembered)}
  {/if}
{/snippet}

<SettingsSection id="providers" {search} {onOpen}>
  {#snippet actions()}
    <Button variant="secondary" size="sm" loading={refreshingModels} onclick={() => void refreshModels()}>
      {#if !refreshingModels}<RefreshCw size={12} aria-hidden="true" />{/if}
      <span>{refreshingModels ? 'Refreshing…' : 'Refresh models'}</span>
    </Button>
  {/snippet}

  {#each providerSpecs as spec (spec.entryId)}
    {#if search.show(spec.entryId)}
      {@const currentMode = spec.modes.find(
        (m) => m.id.toLowerCase() === (store.settings[spec.permKey] || 'default').toLowerCase()
      )}
      <SettingsCard as="section" aria-labelledby={`${spec.idPrefix}-card-title`}>
        {#snippet icon()}
          {#if spec.integrationId === 'antigravity'}
            <Sparkles size={15} aria-hidden="true" />
          {:else}
            <Cpu size={15} aria-hidden="true" />
          {/if}
        {/snippet}
        {#snippet heading()}
          <strong id={`${spec.idPrefix}-card-title`}>
            <HighlightText text={search.entry(spec.entryId).label} {search} />
          </strong>
          <StatusBadge tone={spec.status.tone} label={spec.status.label} />
        {/snippet}
        {#snippet actions()}
          <Button
            variant="secondary"
            size="sm"
            loading={testingId === spec.integrationId}
            aria-label={`Check ${spec.title} connection`}
            onclick={() => void runTest(spec.integrationId)}
          >
            {testingId === spec.integrationId ? 'Checking…' : 'Check again'}
          </Button>
        {/snippet}

        {#if spec.check?.detail}
          <p class="card-detail">{spec.check.detail}</p>
        {/if}

        <div class="setting-rows">
          <SettingRow labelId={`${spec.idPrefix}-cli-label`} forId={`${spec.idPrefix}-cli`} label="CLI path">
            {#snippet description()}
              Leave empty to use <code>{spec.cliPlaceholder}</code> from your PATH.
            {/snippet}
            {@render savedHint(spec.cliKey)}
            <TextInput
              id={`${spec.idPrefix}-cli`}
              placeholder={spec.cliPlaceholder}
              aria-describedby={`${spec.idPrefix}-cli-label-desc`}
              value={fieldDrafts[spec.cliKey]}
              oninput={(e) => updateDraft(spec.cliKey, e.currentTarget.value)}
              onblur={() => void flushSave(spec.cliKey)}
            />
          </SettingRow>

          <SettingRow
            labelId={`${spec.idPrefix}-model-label`}
            label="Default model"
            description="Used when no routing tier names a model."
          >
            {@render savedHint(spec.modelKey)}
            <SettingsSelectMenu
              id={`${spec.idPrefix}-model`}
              labelId={`${spec.idPrefix}-model-label`}
              options={spec.modelOptions}
              value={spec.selectedModelValue}
              onSelect={(v) => void saveModelFamily(spec, v)}
            />
          </SettingRow>

          {#if spec.effortOptions.length >= 2}
            <SettingRow
              labelId={`${spec.idPrefix}-effort-label`}
              label="Default effort"
              description="Reasoning effort used with this model."
            >
              {@render savedHint(spec.effortFeedbackKey)}
              <SettingsSelectMenu
                id={`${spec.idPrefix}-effort`}
                labelId={`${spec.idPrefix}-effort-label`}
                options={spec.effortOptions}
                value={spec.activeEffort?.id ?? DEFAULT_EFFORT}
                onSelect={(v) => void saveEffort(spec, v)}
              />
            </SettingRow>
          {/if}

          <SettingRow
            labelId={`${spec.idPrefix}-perm-label`}
            label="Permission mode"
            description={currentMode?.description || 'How often the agent asks before acting.'}
          >
            {@render savedHint(spec.permKey)}
            <SettingsSelectMenu
              id={`${spec.idPrefix}-perm`}
              labelId={`${spec.idPrefix}-perm-label`}
              options={spec.modes}
              value={store.settings[spec.permKey]}
              onSelect={(v) => void savePermissionMode(spec.permKey, v)}
            />
          </SettingRow>
        </div>

        {#if spec.integrationId === 'antigravity' && store.antigravityUsage?.available && store.antigravityUsage.groups.length > 0}
          <div class="quota-box">
            <div class="quota-hdr">
              <span>Antigravity quota</span>
              <Button variant="ghost" size="xs" loading={refreshingUsage} onclick={() => void refreshUsage()}>
                {refreshingUsage ? 'Updating…' : 'Refresh'}
              </Button>
            </div>
            {#each store.antigravityUsage.groups as grp}
              {#each grp.buckets as b}
                <div class="quota-row">
                  <span>{b.name}</span>
                  <span>{Math.round(b.remaining_pct)}% left</span>
                </div>
              {/each}
            {/each}
          </div>
        {:else if spec.integrationId === 'claude_code' && store.claudeUsage?.available && store.claudeUsage.groups.length > 0}
          <div class="quota-box">
            <div class="quota-hdr">
              <span>Claude subscription quota</span>
              <Button variant="ghost" size="xs" loading={refreshingUsage} onclick={() => void refreshUsage()}>
                {refreshingUsage ? 'Updating…' : 'Refresh'}
              </Button>
            </div>
            {#each store.claudeUsage.groups as grp}
              {#each grp.buckets as b}
                <div class="quota-row">
                  <span>{b.name}</span>
                  <span>{Math.round(b.remaining_pct)}% left</span>
                </div>
              {/each}
            {/each}
          </div>
        {/if}
      </SettingsCard>
    {/if}
  {/each}

  {#if search.show('provider-orchestration')}
    <SettingsCard as="section" aria-labelledby="orch-settings-card-title">
      {#snippet icon()}<Layers size={15} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <strong id="orch-settings-card-title">
          <HighlightText text={search.entry('provider-orchestration').label} {search} />
        </strong>
      {/snippet}
      {#snippet actions()}
        <Button variant="secondary" size="sm" onclick={openSetup}>Open setup</Button>
      {/snippet}

      <p class="orch-desc">
        Route each request to the right model tier, with fallback models for when Claude goes into credit usage or Antigravity runs out of quota.
      </p>

      <div class="setting-rows">
        <SettingRow
          label="Auto-switch when a provider hits its limit"
          labelId="orch-auto-switch-label"
          descriptionId="orch-auto-switch-desc"
          description="Use your fallback models when Claude goes into credit usage (100% of its limit) or Antigravity runs out of quota, then switch back when it resets."
        >
          <Switch
            id="orch-auto-switch"
            labelledBy="orch-auto-switch-label"
            describedBy="orch-auto-switch-desc"
            checked={autoSwitch}
            onChange={(checked) => void store.patchSettings({ auto_switch_on_provider_limit: checked })}
          />
        </SettingRow>
      </div>

      {#if needsSecondEngine}
        <Banner tone="info" compact>
          Connect a second engine to use auto-switch.
          {#snippet actions()}
            <Button size="xs" variant="secondary" onclick={openSetup}>Open setup</Button>
          {/snippet}
        </Banner>
      {/if}

      {#if limitBanner}
        <Banner tone="warning" compact>
          {limitBanner}
          {#snippet actions()}
            <Button size="xs" variant="secondary" loading={checkingLimits} onclick={() => void checkLimits()}>
              Check now
            </Button>
          {/snippet}
        </Banner>
      {/if}

      <div class="profile-bar">
        <SegmentedControl
          ariaLabel="Model profile"
          options={profileOptions}
          value={profileTab}
          onChange={(value) => (profileTab = value)}
        />
        {#if fallback?.choices}
          <div class="profile-meta">
            <Badge tone={fallback.customized ? 'accent' : 'muted'} pill>
              {fallback.customized ? 'Customized' : 'Smart defaults'}
            </Badge>
            {#if fallback.customized}
              <Button
                variant="ghost"
                size="xs"
                onclick={() => void store.patchSettings({ [fallback.key]: {} })}
              >
                Reset to smart defaults
              </Button>
            {/if}
          </div>
        {/if}
      </div>

      {#if fallback && !autoSwitch}
        <p class="orch-desc">Auto-switch is off. Turn it on to use these models.</p>
      {/if}

      {#key profileTab}
        <div class="setting-rows">
          {#if !fallback}
            <SettingRow
              label="Preset"
              labelId="orch-preset-label"
              description="Switch all six model tiers at once, or save your current setup."
            >
              {#if savedField === 'orch-preset'}
                <span class="saved-hint" role="status">Saved</span>
              {/if}
              <ModelPresetPicker
                id="orch-preset"
                labelId="orch-preset-label"
                choices={savedTiers}
                {builtinPresets}
                {customPresets}
                onSelect={(preset) => void applyPreset(preset)}
                onCreate={createPreset}
                onUpdate={updatePreset}
                onDelete={deletePreset}
              />
            </SettingRow>
            {#each TIER_IDS as tier (tier)}
              {@render tierRow(
                tier,
                savedTiers[tier],
                tierCatalog,
                'orch',
                (next, hint, writers) => void saveTier(tier, next, hint, writers),
                tier === 'build' ? savedBuildWriters : undefined
              )}
            {/each}
          {:else if fallback.choices}
            {#each TIER_IDS as tier (tier)}
              {@const choice = fallback.choices[tier]}
              {@render tierRow(tier, choice, fallback.catalog, fallback.idPrefix, (next, hint) =>
                void saveFallbackTier(fallback.key, tier, choice, next, hint))}
            {/each}
          {:else if limits}
            <div class="profile-empty">
              <span>No other engine is ready. Connect one to choose fallback models.</span>
              <Button size="xs" variant="secondary" onclick={openSetup}>Open setup</Button>
            </div>
          {:else if loadingLimits}
            <p class="profile-empty" role="status">Loading fallback models…</p>
          {:else}
            <div class="profile-empty">
              <span>Couldn't load fallback models.</span>
              <Button size="xs" variant="secondary" onclick={() => void loadLimits()}>Retry</Button>
            </div>
          {/if}
        </div>
      {/key}

      <div class="refinements-block">
        <div class="refinements-head">
          <div class="refinements-title">
            <Flag size={13} class="refinements-icon" aria-hidden="true" />
            <span>Routing refinements</span>
            <span class="refinements-count">{orchestratorStore.routingFeedback.length}</span>
          </div>
          {#if orchestratorStore.routingFeedback.length > 0}
            <div class="refinements-head-actions">
              {#if confirmingClearFeedback}
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={clearingFeedback}
                  onclick={() => (confirmingClearFeedback = false)}
                >
                  Cancel
                </Button>
                <Button
                  variant="danger"
                  size="xs"
                  loading={clearingFeedback}
                  onclick={() => void clearAllRoutingFeedback()}
                >
                  Confirm clear
                </Button>
              {:else}
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={clearingFeedback}
                  onclick={() => void clearAllRoutingFeedback()}
                >
                  Clear all
                </Button>
              {/if}
            </div>
          {/if}
        </div>

        <p class="orch-desc">
          Saved from flagging threads. Injected into Roger’s dispatcher context so similar prompts route accurately.
        </p>

        {#if orchestratorStore.routingFeedback.length === 0}
          <p class="refinements-empty">
            No refinements yet. Right-click any thread in the Orchestrator Threads dock and choose “Flag wrong model…” to teach Roger.
          </p>
        {:else}
          <ul class="refinements-list">
            {#each orchestratorStore.routingFeedback as item (item.id)}
              {@const fromModel = formatCompactTaskModelLabel(
                item.actual_model,
                store.providerModels
              )}
              {@const toModel = item.expected_model
                ? formatCompactTaskModelLabel(item.expected_model, store.providerModels)
                : null}
              {@const age = formatFeedbackRelativeTime(item.created_at)}
              <li class="refinement-row">
                <div class="refinement-main">
                  <div class="refinement-route">
                    <span class="route-badge from" title={fromModel?.fullLabel || item.actual_model}>
                      {fromModel?.label || item.actual_model}
                      {#if item.actual_tier}
                        ({item.actual_tier === 'orchestrator_neon'
                          ? 'build'
                          : item.actual_tier === 'modeling_3d'
                            ? '3D'
                            : item.actual_tier})
                      {/if}
                    </span>
                    <span class="route-arrow" aria-hidden="true">→</span>
                    <span
                      class="route-badge to"
                      title={toModel?.fullLabel || item.expected_model || item.expected_tier || ''}
                    >
                      {#if item.expected_tier}
                        {formatRoutingTierLabel(item.expected_tier)}
                        {#if toModel}
                          · {toModel.label}
                        {/if}
                      {:else if toModel}
                        {toModel.label}
                      {:else}
                        {item.expected_model}
                      {/if}
                    </span>
                    {#if item.project_name}
                      <span class="refinement-meta">· {item.project_name}</span>
                    {/if}
                    {#if age}
                      <span class="refinement-meta">· {age}</span>
                    {/if}
                  </div>
                  <div class="refinement-prompt" title={item.prompt_snippet || item.task_title}>
                    {item.prompt_snippet || item.task_title}
                  </div>
                  {#if item.reason}
                    <div class="refinement-reason">“{item.reason}”</div>
                  {/if}
                </div>
                <button
                  type="button"
                  class="refinement-delete"
                  aria-label={`Delete routing refinement for ${item.task_title}`}
                  title="Delete refinement"
                  disabled={deletingFeedbackId === item.id || clearingFeedback}
                  onclick={() => void deleteRoutingFeedbackItem(item.id)}
                >
                  <Trash2 size={13} aria-hidden="true" />
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    </SettingsCard>
  {/if}

  {#if search.show('provider-compute')}
    <SettingsCard as="section" aria-labelledby="compute-settings-card-title">
      {#snippet icon()}<Gauge size={15} aria-hidden="true" />{/snippet}
      {#snippet heading()}
        <strong id="compute-settings-card-title">
          <HighlightText text={search.entry('provider-compute').label} {search} />
        </strong>
      {/snippet}

      <div class="setting-rows">
        <SettingRow
          label="Enable compute caps"
          labelId="compute-caps-enabled-label"
          descriptionId="compute-caps-enabled-desc"
          description="Queue new threads automatically when CPU, GPU, or RAM exceeds your configured ceiling."
        >
          <Switch
            id="compute-caps-enabled"
            labelledBy="compute-caps-enabled-label"
            describedBy="compute-caps-enabled-desc"
            checked={store.settings.compute_caps_enabled ?? true}
            onChange={(checked) => void store.patchSettings({ compute_caps_enabled: checked })}
          />
        </SettingRow>

        <SettingRow
          label="Auto-pause running threads"
          labelId="compute-auto-pause-enabled-label"
          descriptionId="compute-auto-pause-enabled-desc"
          description="Pause the newest running thread if CPU, GPU, or RAM stays over cap, and resume once headroom returns."
        >
          <Switch
            id="compute-auto-pause-enabled"
            labelledBy="compute-auto-pause-enabled-label"
            describedBy="compute-auto-pause-enabled-desc"
            checked={store.settings.compute_auto_pause_enabled ?? true}
            disabled={!(store.settings.compute_caps_enabled ?? true)}
            onChange={(checked) =>
              void store.patchSettings({ compute_auto_pause_enabled: checked })}
          />
        </SettingRow>

        <SettingRow
          label="CPU cap (%)"
          forId="compute-max-cpu"
          description="Pause spawning when CPU usage meets or exceeds this percentage (20–100)."
        >
          <input
            id="compute-max-cpu"
            class="compute-num-input"
            type="number"
            min="20"
            max="100"
            step="1"
            value={store.settings.compute_max_cpu_pct ?? 90}
            onchange={(e) =>
              void saveComputeNumber('compute_max_cpu_pct', e.currentTarget.value, 20, 100, 90)}
          />
        </SettingRow>

        <SettingRow
          label="GPU cap (%)"
          forId="compute-max-gpu"
          description="Pause spawning when GPU usage meets or exceeds this percentage (20–100)."
        >
          <input
            id="compute-max-gpu"
            class="compute-num-input"
            type="number"
            min="20"
            max="100"
            step="1"
            value={store.settings.compute_max_gpu_pct ?? 85}
            onchange={(e) =>
              void saveComputeNumber('compute_max_gpu_pct', e.currentTarget.value, 20, 100, 85)}
          />
        </SettingRow>

        <SettingRow
          label="RAM cap (%)"
          forId="compute-max-ram"
          description="Pause spawning when system memory usage meets or exceeds this percentage (20–100)."
        >
          <input
            id="compute-max-ram"
            class="compute-num-input"
            type="number"
            min="20"
            max="100"
            step="1"
            value={store.settings.compute_max_ram_pct ?? 85}
            onchange={(e) =>
              void saveComputeNumber('compute_max_ram_pct', e.currentTarget.value, 20, 100, 85)}
          />
        </SettingRow>

        <SettingRow
          label="Max active threads"
          forId="compute-max-concurrent"
          description="Maximum number of threads allowed to run concurrently (1–16)."
        >
          <input
            id="compute-max-concurrent"
            class="compute-num-input"
            type="number"
            min="1"
            max="16"
            step="1"
            value={store.settings.compute_max_concurrent_tasks ?? 4}
            onchange={(e) =>
              void saveComputeNumber('compute_max_concurrent_tasks', e.currentTarget.value, 1, 16, 4)}
          />
        </SettingRow>

        <SettingRow
          label="Builds and tests at once"
          forId="compute-max-heavy"
          description="How many builds and test runs can go at the same time across all threads (1–8). Others wait their turn."
        >
          <input
            id="compute-max-heavy"
            class="compute-num-input"
            type="number"
            min="1"
            max="8"
            step="1"
            value={store.settings.compute_max_heavy_commands ?? 2}
            onchange={(e) =>
              void saveComputeNumber('compute_max_heavy_commands', e.currentTarget.value, 1, 8, 2)}
          />
        </SettingRow>

        <SettingRow
          label="Put waiting agents to sleep (minutes)"
          forId="compute-sleep-idle"
          description="Free the memory of agents that have waited this long. Your next message wakes them. 0 keeps them awake (0–120)."
        >
          <input
            id="compute-sleep-idle"
            class="compute-num-input"
            type="number"
            min="0"
            max="120"
            step="1"
            value={store.settings.compute_sleep_idle_minutes ?? 10}
            onchange={(e) =>
              void saveComputeNumber('compute_sleep_idle_minutes', e.currentTarget.value, 0, 120, 10)}
          />
        </SettingRow>

        <SettingRow
          label="Performance strip layout"
          labelId="perf-strip-style-label"
          description="Choose between three metric chips or a compact single-row bar inside the Threads dock."
        >
          <SegmentedControl
            ariaLabelledBy="perf-strip-style-label"
            size="xs"
            options={STRIP_STYLE_OPTIONS}
            value={store.settings.performance_strip_style ?? 'chips'}
            onChange={(value) => void store.patchSettings({ performance_strip_style: value })}
          />
        </SettingRow>

        <SettingRow
          label="Pause compute queue"
          labelId="compute-queue-paused-label"
          descriptionId="compute-queue-paused-desc"
          description="Hold all queued threads until you resume the queue or click Start now on a thread."
        >
          <Switch
            id="compute-queue-paused"
            labelledBy="compute-queue-paused-label"
            describedBy="compute-queue-paused-desc"
            checked={Boolean(store.settings.compute_queue_paused)}
            onChange={(checked) => void store.patchSettings({ compute_queue_paused: checked })}
          />
        </SettingRow>

        <SettingRow
          label="Ticket Manager Auto-pilot"
          labelId="tm-autopilot-label"
          descriptionId="tm-autopilot-desc"
          description="Automatically pull and queue ready Linear tickets as compute slots open up."
        >
          <Switch
            id="tm-autopilot"
            labelledBy="tm-autopilot-label"
            describedBy="tm-autopilot-desc"
            checked={Boolean(store.settings.ticket_manager_autopilot)}
            onChange={(checked) => void store.patchSettings({ ticket_manager_autopilot: checked })}
          />
        </SettingRow>

        <SettingRow
          label="Move started Linear tickets to In Progress"
          labelId="tm-move-started-label"
          descriptionId="tm-move-started-desc"
          description="Update Linear issue status to the team's first started state when a thread launches."
        >
          <Switch
            id="tm-move-started"
            labelledBy="tm-move-started-label"
            describedBy="tm-move-started-desc"
            checked={Boolean(store.settings.ticket_manager_move_to_started)}
            onChange={(checked) =>
              void store.patchSettings({ ticket_manager_move_to_started: checked })}
          />
        </SettingRow>
      </div>
    </SettingsCard>
  {/if}
</SettingsSection>

<style>
  .tier-warning {
    padding-bottom: 10px;
  }

  .setting-rows {
    display: flex;
    flex-direction: column;
  }

  .profile-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--border-subtle);
  }

  .profile-meta {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .profile-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--warning);
  }

  .profile-dot.ok {
    background: var(--success);
  }

  .profile-empty {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin: 0;
    padding: 12px 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .orch-desc {
    margin: 0 0 6px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .saved-hint {
    font-size: 11px;
    color: var(--success);
    white-space: nowrap;
  }

  .quota-box {
    margin-top: 4px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
  }

  .quota-hdr {
    display: flex;
    align-items: center;
    justify-content: space-between;
    color: var(--text-secondary);
    font-weight: 500;
  }

  .quota-row {
    display: flex;
    justify-content: space-between;
    color: var(--text-primary);
  }

  .refinements-block {
    margin-top: 10px;
    padding-top: 12px;
    border-top: 1px solid var(--border-subtle);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .refinements-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .refinements-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-strong);
  }

  .refinements-title :global(.refinements-icon) {
    color: var(--roger-amber);
  }

  .refinements-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 17px;
    padding: 0 5px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-hover);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .refinements-head-actions {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .refinements-empty {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--sidebar-slot-bg);
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.45;
  }

  .refinements-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .refinement-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 11px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: var(--sidebar-slot-bg);
  }

  .refinement-row:hover {
    border-color: var(--border-medium);
  }

  .refinement-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .refinement-route {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    font-size: var(--text-xs);
  }

  .route-badge {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 10.5px;
    line-height: 1.4;
  }

  .route-badge.from {
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-hover);
    color: var(--text-muted);
    text-decoration: line-through;
  }

  .route-badge.to {
    border: 1px solid var(--accent-border);
    background: var(--accent-soft);
    color: var(--accent-text);
    font-weight: 600;
  }

  .route-arrow {
    color: var(--text-muted);
  }

  .refinement-meta {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .refinement-prompt {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--text-primary);
    display: -webkit-box;
    line-clamp: 2;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .refinement-reason {
    font-size: var(--text-xs);
    color: var(--text-secondary);
    line-height: 1.4;
  }

  .refinement-delete {
    flex: 0 0 auto;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .refinement-delete:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .refinement-delete:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .refinement-delete:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .compute-num-input {
    width: 84px;
    height: 30px;
    padding: 0 10px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    color: var(--text-primary);
    font: inherit;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    text-align: right;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease;
  }

  .compute-num-input:hover:not(:disabled, :focus) {
    border-color: var(--border-medium);
  }

  .compute-num-input:focus {
    border-color: var(--focus-ring);
  }

  .compute-num-input:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }
</style>
