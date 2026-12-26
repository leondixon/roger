<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { Search } from 'lucide-svelte';
  import { registerEscapeLayer } from '../escapeStack';
  import { store } from '../stores/app.svelte';
  import Modal from './Modal.svelte';
  import EmptyState from './ui/EmptyState.svelte';
  import SearchInput from './ui/SearchInput.svelte';
  import AgentsSettingsSection from './settings/AgentsSettingsSection.svelte';
  import ApprovalsSettingsSection from './settings/ApprovalsSettingsSection.svelte';
  import GeneralSettingsSection from './settings/GeneralSettingsSection.svelte';
  import IntegrationsSettingsSection from './settings/IntegrationsSettingsSection.svelte';
  import McpSettingsSection from './settings/McpSettingsSection.svelte';
  import type { SectionId } from './settings/model';
  import ProvidersSettingsSection from './settings/ProvidersSettingsSection.svelte';
  import ShortcutsSettingsSection from './settings/ShortcutsSettingsSection.svelte';
  import WorkersSettingsSection from './settings/WorkersSettingsSection.svelte';
  import { SettingsSearch } from './settings/search.svelte';
  import SettingsNav from './settings/SettingsNav.svelte';
  import { AgentFormState, CredentialsState, McpFormState } from './settings/state.svelte';

  const search = new SettingsSearch();
  const agentForm = new AgentFormState();
  const mcpForm = new McpFormState();
  const credentials = new CredentialsState();

  let searchInputEl = $state<HTMLInputElement | null>(null);
  let contentEl = $state<HTMLDivElement | null>(null);

  const dirty = $derived(agentForm.dirty || mcpForm.dirty || credentials.dirty);
  const submitting = $derived(
    agentForm.saving ||
      mcpForm.saving ||
      credentials.saving ||
      agentForm.deletingId !== null ||
      mcpForm.deletingId !== null
  );

  // SearchInput only clears on Escape while focused; this keeps Escape-clears-search working from anywhere
  // in the modal, ahead of the Modal's own close layer.
  $effect(() => {
    if (!search.searching) return;
    return untrack(() =>
      registerEscapeLayer('settings-search', () => {
        search.query = '';
        searchInputEl?.focus();
        return true;
      })
    );
  });

  function handleSearchKeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' || !search.searching) return;
    const first = contentEl?.querySelector<HTMLElement>('button:not([disabled]), input:not([disabled]), [tabindex="0"]');
    if (!first) return;
    e.preventDefault();
    first.focus();
  }

  async function jumpToSection(id: SectionId) {
    await search.openSection(id);
    contentEl?.scrollTo({ top: 0 });
  }

  function close() {
    store.settingsOpen = false;
  }
</script>

<Modal open={store.settingsOpen} onClose={close} title="Settings" maxWidth="min(840px, 94vw)" {dirty} {submitting}>
  <div class="settings-shell">
    <nav class="settings-nav" aria-label="Settings">
      <SearchInput
        id="settings-search"
        bind:value={search.query}
        bind:inputEl={searchInputEl}
        ariaLabel="Search settings"
        placeholder="Search settings"
        aria-controls="settings-content"
        onkeydown={handleSearchKeydown}
      />
      <SettingsNav {search} onSelect={(id) => void jumpToSection(id)} />
    </nav>

    <div
      id="settings-content"
      bind:this={contentEl}
      class="settings-content"
      role={search.searching ? 'region' : 'tabpanel'}
      aria-labelledby={search.searching ? undefined : `settings-tab-${store.settingsTab}`}
      aria-label={search.searching ? 'Settings search results' : undefined}
    >
      <p class="sr-only" role="status" aria-live="polite">
        {search.searching
          ? `${search.matchedIds.size} ${search.matchedIds.size === 1 ? 'setting matches' : 'settings match'}`
          : ''}
      </p>

      {#if search.searching && search.matchedIds.size === 0}
        <EmptyState compact title={`No settings match “${search.query.trim()}”.`}>
          {#snippet icon()}<Search size={16} />{/snippet}
        </EmptyState>
      {/if}

      {#each search.visibleSections as section (section.id)}
        {@const onOpen = (id: SectionId) => void jumpToSection(id)}
        {#if section.id === 'general'}
          <GeneralSettingsSection {search} {onOpen} />
        {:else if section.id === 'shortcuts'}
          <ShortcutsSettingsSection {search} {onOpen} />
        {:else if section.id === 'approvals'}
          <ApprovalsSettingsSection {search} {onOpen} />
        {:else if section.id === 'agents'}
          <AgentsSettingsSection {search} {onOpen} form={agentForm} />
        {:else if section.id === 'mcp'}
          <McpSettingsSection {search} {onOpen} form={mcpForm} />
        {:else if section.id === 'providers'}
          <ProvidersSettingsSection {search} {onOpen} />
        {:else if section.id === 'workers'}
          <WorkersSettingsSection {search} {onOpen} />
        {:else}
          <IntegrationsSettingsSection {search} {onOpen} {credentials} />
        {/if}
      {/each}
    </div>
  </div>
</Modal>

<style>
  /* Fills Modal's body edge-to-edge (cancels its 18px padding) so the nav and pane own scrolling. */
  .settings-shell {
    display: grid;
    grid-template-columns: 210px minmax(0, 1fr);
    height: min(78vh, 660px, calc(100vh - 140px));
    margin: -18px;
    min-height: 0;
  }

  .settings-nav {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 10px;
    border-right: 1px solid var(--border-subtle);
    background: var(--bg-surface);
    min-height: 0;
    overflow-y: auto;
  }

  /* SearchInput defaults to --bg-surface; lift it off the --bg-surface nav pane. */
  .settings-nav :global(.ui-search) {
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
  }

  .settings-nav :global(.ui-search:hover) {
    background: var(--bg-elevated);
    border-color: var(--border-medium);
  }

  .settings-nav :global(.ui-search:focus-within) {
    background: var(--bg-elevated);
    border-color: var(--focus-ring);
  }

  .settings-content {
    min-height: 0;
    overflow-y: auto;
    padding: 18px 22px 24px;
    display: flex;
    flex-direction: column;
    gap: 26px;
  }

  @media (max-width: 640px) {
    .settings-shell {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
    }

    .settings-nav {
      border-right: none;
      border-bottom: 1px solid var(--border-subtle);
      padding: 10px;
      overflow: visible;
    }
  }
</style>
