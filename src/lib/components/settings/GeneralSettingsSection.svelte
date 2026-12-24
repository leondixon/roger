<script lang="ts">
  import { store } from '../../stores/app.svelte';
  import { knownCanvasMode } from '../../repoDomainNetwork';
  import type { OrchestratorCanvasMode } from '../../types';
  import Button from '../ui/Button.svelte';
  import SegmentedControl from '../ui/SegmentedControl.svelte';
  import Switch from '../ui/Switch.svelte';
  import type { SegmentedOption } from '../ui/types';
  import type { SectionId } from './model';
  import QuickEntrySetting from './QuickEntrySetting.svelte';
  import type { SettingsSearch } from './search.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsSection from './SettingsSection.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
  }

  let { search, onOpen }: Props = $props();

  const THEME_OPTIONS: SegmentedOption[] = [
    { value: 'Follow system', label: 'System' },
    { value: 'Light', label: 'Light' },
    { value: 'Dark', label: 'Dark' }
  ];
  const ACCENT_OPTIONS: SegmentedOption[] = [
    { value: 'Indigo', label: 'Indigo', swatch: '#5e6ad2' },
    { value: 'Blue', label: 'Blue', swatch: '#2584f4' },
    { value: 'Graphite', label: 'Graphite', swatch: '#8e8e93' },
    { value: 'Amber', label: 'Amber', swatch: '#d99b52' }
  ];
  const ORCH_CANVAS_OPTIONS: SegmentedOption<OrchestratorCanvasMode>[] = [
    {
      value: 'network',
      label: 'Network',
      title: 'Live repository domain map, work frequency, and crew positions.'
    },
    {
      value: 'orbit',
      label: 'Classic',
      title: 'Roger centerpiece with orbiting crew robots.'
    },
    {
      value: 'orbit25',
      label: '2.5D',
      title: 'Repos as pixel-art planets around Roger, with threads as crew robots.'
    },
    {
      value: 'orbit25light',
      label: '2.5D Light',
      title: 'A smaller, calmer 2.5D orbit that only lights up repos that need you.'
    }
  ];

  // Unknown stored values fall back to the first option so the radiogroup always has a checked item.
  function known(options: SegmentedOption[], value: string): string {
    return options.some((o) => o.value === value) ? value : options[0].value;
  }

  const theme = $derived(known(THEME_OPTIONS, store.settings.theme));
  const accent = $derived(known(ACCENT_OPTIONS, store.settings.accent));
  const orchestratorCanvasMode = $derived(knownCanvasMode(store.settings.orchestrator_canvas_mode));

  const themeEntry = $derived(search.entry('theme'));
  const accentEntry = $derived(search.entry('accent'));
  const orchCanvasEntry = $derived(search.entry('orchestrator-canvas'));
  const sendEntry = $derived(search.entry('send-shortcut'));
  const autoFixEntry = $derived(search.entry('auto-fix-errors'));
  const autoResumeEntry = $derived(search.entry('auto-resume-threads'));
  const autoPlanExplainerEntry = $derived(search.entry('auto-plan-explainer-video'));
  const setupEntry = $derived(search.entry('setup-updates'));
  let checkingUpdate = $state(false);

  function openSetup() {
    store.settingsOpen = false;
    store.openSetup();
  }

  async function checkForUpdate() {
    checkingUpdate = true;
    try {
      await store.checkForAppUpdate();
    } finally {
      checkingUpdate = false;
    }
  }
</script>

<SettingsSection id="general" {search} {onOpen}>
  {#if search.show('theme')}
    <SettingRow labelId="setting-theme-label" label={themeEntry.label} description={themeEntry.description} {search}>
      <SegmentedControl
        options={THEME_OPTIONS}
        value={theme}
        ariaLabelledBy="setting-theme-label"
        ariaDescribedBy="setting-theme-label-desc"
        onChange={(v) => void store.patchSettings({ theme: v })}
      />
    </SettingRow>
  {/if}

  {#if search.show('accent')}
    <SettingRow labelId="setting-accent-label" label={accentEntry.label} description={accentEntry.description} {search}>
      <SegmentedControl
        options={ACCENT_OPTIONS}
        value={accent}
        ariaLabelledBy="setting-accent-label"
        ariaDescribedBy="setting-accent-label-desc"
        onChange={(v) => void store.patchSettings({ accent: v })}
      />
    </SettingRow>
  {/if}

  {#if search.show('orchestrator-canvas')}
    <SettingRow
      labelId="setting-orch-canvas-label"
      label={orchCanvasEntry.label}
      description={orchCanvasEntry.description}
      {search}
    >
      <SegmentedControl
        options={ORCH_CANVAS_OPTIONS}
        value={orchestratorCanvasMode}
        ariaLabelledBy="setting-orch-canvas-label"
        ariaDescribedBy="setting-orch-canvas-label-desc"
        onChange={(v) => void store.patchSettings({ orchestrator_canvas_mode: v })}
      />
    </SettingRow>
  {/if}

  {#if search.show('auto-resume-threads')}
    <SettingRow
      labelId="setting-auto-resume-label"
      label={autoResumeEntry.label}
      description={autoResumeEntry.description}
      {search}
    >
      <Switch
        id="setting-auto-resume"
        labelledBy="setting-auto-resume-label"
        describedBy="setting-auto-resume-label-desc"
        checked={store.settings.auto_resume_threads ?? true}
        onChange={(checked) => void store.patchSettings({ auto_resume_threads: checked })}
      />
    </SettingRow>
  {/if}

  {#if search.show('auto-plan-explainer-video')}
    <SettingRow
      labelId="setting-auto-plan-explainer-label"
      label={autoPlanExplainerEntry.label}
      description={autoPlanExplainerEntry.description}
      {search}
    >
      <Switch
        id="setting-auto-plan-explainer"
        labelledBy="setting-auto-plan-explainer-label"
        describedBy="setting-auto-plan-explainer-label-desc"
        checked={store.settings.auto_generate_plan_explainer_video ?? true}
        onChange={(checked) =>
          void store.patchSettings({ auto_generate_plan_explainer_video: checked })}
      />
    </SettingRow>
  {/if}

  {#if search.show('setup-updates')}
    <SettingRow label={setupEntry.label} description={setupEntry.description} {search}>
      {#if store.appUpdate?.enabled}
        <Button variant="secondary" size="sm" loading={checkingUpdate} onclick={() => void checkForUpdate()}>
          <span>Check for updates</span>
        </Button>
      {/if}
      <Button variant="secondary" size="sm" onclick={openSetup}>
        <span>Open setup</span>
      </Button>
    </SettingRow>
  {/if}

  {#if search.show('send-shortcut')}
    <SettingRow labelId="setting-cmd-enter-label" label={sendEntry.label} description={sendEntry.description} {search}>
      <Switch
        id="setting-cmd-enter"
        labelledBy="setting-cmd-enter-label"
        describedBy="setting-cmd-enter-label-desc"
        checked={store.settings.send_with_cmd_enter}
        onChange={(checked) => void store.patchSettings({ send_with_cmd_enter: checked })}
      />
    </SettingRow>
  {/if}

  {#if store.devBackendStatus?.enabled && search.show('auto-fix-errors')}
    <SettingRow labelId="setting-auto-fix-label" label={autoFixEntry.label} description={autoFixEntry.description} {search}>
      <Switch
        id="setting-auto-fix"
        labelledBy="setting-auto-fix-label"
        describedBy="setting-auto-fix-label-desc"
        checked={store.settings.dev_auto_fix_errors}
        onChange={(checked) => void store.patchSettings({ dev_auto_fix_errors: checked })}
      />
    </SettingRow>
  {/if}

  {#if search.show('quick-entry')}
    <QuickEntrySetting {search} />
  {/if}
</SettingsSection>
