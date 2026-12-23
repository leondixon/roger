<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import OrchestratorView from './lib/components/OrchestratorView.svelte';
  import AppTitlebar from './lib/components/shell/AppTitlebar.svelte';
  import ConnectionBanners from './lib/components/shell/ConnectionBanners.svelte';
  import { isElectron, isMac } from './lib/components/shell/platform';
  import ToastStack from './lib/components/shell/ToastStack.svelte';
  import { hasEscapeLayers } from './lib/escapeStack';
  import { pauseAnimationsWhileIdle } from './lib/idleAnimations';
  import {
    attachNavListeners,
    createNavHistoryState,
    recordNavEntry,
    stepNavHistory,
    type AppNavEntry,
    type NavDirection,
    type NavHistoryState
  } from './lib/navigationHistory';
  import { shouldAnchorOrchestratorToast } from './lib/orchestratorThreadsHud';
  import { store } from './lib/stores/app.svelte';
  import { linearPaneStore } from './lib/stores/linearPane.svelte';
  import { orchestratorStore } from './lib/stores/orchestrator.svelte';
  import { perfStore } from './lib/stores/perf.svelte';
  import { shortcutsStore } from './lib/stores/shortcuts.svelte';
  import type { MenuCommand } from './lib/types';

  /** Slightly longer than Modal's exit fallback (160ms) so its exit animation can finish. */
  const MODAL_EXIT_LINGER_MS = 200;

  type ShellCommand = MenuCommand | 'toggle-theme' | 'toggle-linear-pane' | 'toggle-performance';

  /** Keeps a lazily-imported modal mounted briefly after it closes so Modal can play its exit. */
  function lingerAfterClose(isOpen: () => boolean) {
    let mounted = $state(untrack(isOpen));
    $effect(() => {
      if (isOpen()) {
        mounted = true;
        return;
      }
      const timer = setTimeout(() => (mounted = false), MODAL_EXIT_LINGER_MS);
      return () => clearTimeout(timer);
    });
    return {
      get mounted() {
        return mounted;
      }
    };
  }

  const settingsModal = lingerAfterClose(() => store.settingsOpen);
  const projectModal = lingerAfterClose(() => store.projectModalOpen);
  const setupModal = lingerAfterClose(() => store.setupOpen);

  /** Anchor toasts above the launcher unless a full-screen inspector or shell modal covers it. */
  const anchorToastInOrchestrator = $derived(
    shouldAnchorOrchestratorToast({
      inspectorModalOpen: Boolean(orchestratorStore.modalTarget),
      shellModalOpen: anyShellModalOpen()
    })
  );

  // --- Mouse / Electron Back & Forward navigation history ---------------------

  let navState: NavHistoryState = createNavHistoryState();
  let navRestoring = false;
  let navRestoreDepth = 0;

  function anyShellModalOpen(): boolean {
    return (
      store.settingsOpen ||
      store.searchOpen ||
      store.projectModalOpen ||
      store.setupOpen ||
      store.lightboxAttachment !== null
    );
  }

  function getCurrentNavEntry(): AppNavEntry | null {
    if (!store.ready) return null;
    const cardKey = orchestratorStore.activeCardKey ?? orchestratorStore.deckCards[0]?.key ?? null;
    if (orchestratorStore.modalTarget) {
      return {
        overlay: 'modal',
        cardKey,
        modalTarget: orchestratorStore.modalTarget,
        artifactsListOpen: orchestratorStore.artifactsListOpen
      };
    }
    return { overlay: orchestratorStore.threadsDrawerOpen ? 'drawer' : 'none', cardKey };
  }

  function isNavEntryValid(entry: AppNavEntry): boolean {
    if (entry.overlay === 'modal') {
      if (entry.modalTarget.kind === 'artifact') {
        return Boolean(orchestratorStore.artifactById[entry.modalTarget.artifactId]);
      }
      const { taskId } = entry.modalTarget;
      return taskId === null || Boolean(orchestratorStore.taskById[taskId]);
    }
    if (entry.overlay === 'drawer') return true;
    if (entry.cardKey === null) return orchestratorStore.deckCards.length === 0;
    return orchestratorStore.deckCards.some((c) => c.key === entry.cardKey);
  }

  async function runNavRestore(fn: () => Promise<void> | void): Promise<void> {
    navRestoreDepth += 1;
    navRestoring = true;
    try {
      await fn();
    } finally {
      await tick();
      await new Promise<void>((resolve) => {
        if (typeof requestAnimationFrame === 'function') {
          requestAnimationFrame(() => resolve());
        } else {
          setTimeout(resolve, 0);
        }
      });
      navRestoreDepth = Math.max(0, navRestoreDepth - 1);
      if (navRestoreDepth === 0) {
        navRestoring = false;
      }
    }
  }

  function applyNavEntry(entry: AppNavEntry) {
    if (entry.cardKey && orchestratorStore.deckCards.some((c) => c.key === entry.cardKey)) {
      orchestratorStore.activeCardKey = entry.cardKey;
    }
    if (entry.overlay !== 'modal') {
      orchestratorStore.closeModal();
      orchestratorStore.threadsDrawerOpen = entry.overlay === 'drawer';
      return;
    }
    orchestratorStore.threadsDrawerOpen = false;
    orchestratorStore.artifactsListOpen = entry.artifactsListOpen;
    orchestratorStore.selectedInspectorTarget = entry.modalTarget;
    orchestratorStore.modalTarget = entry.modalTarget;
    const taskId =
      entry.modalTarget.kind === 'artifact'
        ? (orchestratorStore.artifactById[entry.modalTarget.artifactId]?.task_id ?? null)
        : entry.modalTarget.taskId;
    if (taskId) orchestratorStore.selectedTaskId = taskId;
    if (entry.modalTarget.kind === 'activity') {
      void orchestratorStore.loadTaskDetail(entry.modalTarget.taskId);
    }
  }

  function handleNavDirection(dir: NavDirection) {
    if (anyShellModalOpen()) return;
    const current = getCurrentNavEntry();
    if (!current) return;
    const result = stepNavHistory(navState, dir, {
      current,
      deckCardKeys: orchestratorStore.deckCards.map((c) => c.key),
      isEntryValid: isNavEntryValid
    });
    if (result.kind !== 'navigate') return;
    navState = result.state;
    void runNavRestore(() => applyNavEntry(result.target));
  }

  $effect(() => {
    const entry = getCurrentNavEntry();
    const deckCardKeys = orchestratorStore.deckCards.map((c) => c.key);
    if (!entry || navRestoring) return;
    untrack(() => {
      navState = recordNavEntry(navState, entry, { deckCardKeys });
    });
  });

  onMount(() => {
    void store.init();
    const offMenu = window.rogerDesktop?.onMenuCommand?.((command) => runCommand(command, 'menu'));
    const offNav = attachNavListeners((dir) => handleNavDirection(dir));
    const offIdleAnimations = pauseAnimationsWhileIdle();
    const onShellCommand = (e: Event) => {
      const command = (e as CustomEvent<{ command?: ShellCommand }>).detail?.command;
      if (command) runCommand(command, 'palette');
    };
    window.addEventListener('roger:command', onShellCommand);
    return () => {
      offMenu?.();
      offNav();
      offIdleAnimations();
      window.removeEventListener('roger:command', onShellCommand);
    };
  });

  $effect(() => {
    const themeSetting = store.settings.theme;
    const accentSetting = store.settings.accent;
    document.documentElement.dataset.accent = accentSetting;

    const applyTheme = (mode: 'light' | 'dark') => {
      document.documentElement.dataset.theme = mode;
    };

    if (themeSetting === 'Light') {
      applyTheme('light');
      return;
    }
    if (themeSetting === 'Dark') {
      applyTheme('dark');
      return;
    }

    const mq = window.matchMedia('(prefers-color-scheme: light)');
    applyTheme(mq.matches ? 'light' : 'dark');
    const onChange = (ev: MediaQueryListEvent) => applyTheme(ev.matches ? 'light' : 'dark');
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  });

  /** The full-screen inspector is a page rather than a dialog: search and the launcher work over it. */
  function anyDialogOpen(): boolean {
    return (
      anyShellModalOpen() ||
      document.querySelector('[aria-modal="true"]:not(.orch-fullscreen)') !== null
    );
  }

  function anyModalOpen(): boolean {
    return anyDialogOpen() || orchestratorStore.modalTarget !== null;
  }

  function toggleTheme() {
    const current = document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';
    void store.patchSettings({ theme: current === 'light' ? 'Dark' : 'Light' });
  }

  function runCommand(command: ShellCommand, source: 'menu' | 'keyboard' | 'palette') {
    if (command === 'stop-generation') {
      if (store.isChatStreaming(orchestratorStore.chat?.id)) {
        orchestratorStore.cancelPendingReplyTurn();
        void store.stopGeneration();
      }
      return;
    }
    // Search toggles itself closed; everything else waits until modals are dismissed so
    // shortcuts never stack a second modal or act behind one. Palette commands close search first.
    if (command === 'search') {
      if (store.searchOpen) store.searchOpen = false;
      else if (!anyDialogOpen()) store.searchOpen = true;
      return;
    }
    if (command === 'new-chat') {
      if (source !== 'palette' && anyDialogOpen()) return;
      orchestratorStore.closeModal();
      orchestratorStore.threadsDrawerOpen = false;
      store.requestLauncher();
      return;
    }
    if (source !== 'palette' && anyModalOpen()) return;

    switch (command) {
      case 'setup':
        store.openSetup();
        break;
      case 'settings':
        // Open-only: closing goes through Modal so its unsaved-changes guard applies.
        store.settingsOpen = true;
        break;
      case 'toggle-panel':
        orchestratorStore.toggleThreadsDock();
        break;
      case 'toggle-linear-pane':
        linearPaneStore.toggle();
        break;
      case 'toggle-theme':
        toggleTheme();
        break;
      case 'toggle-performance':
        perfStore.toggle();
        break;
    }
  }

  const isPrimaryMod = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey;

  /** `viaMenu`: Electron's menu accelerators already deliver these through onMenuCommand. */
  const KEY_COMMANDS: { match: (e: KeyboardEvent) => boolean; command: ShellCommand; viaMenu: boolean }[] = [
    { match: (e) => isPrimaryMod(e) && e.key.toLowerCase() === 'n', command: 'new-chat', viaMenu: true },
    { match: (e) => isPrimaryMod(e) && e.key.toLowerCase() === 'k', command: 'search', viaMenu: true },
    { match: (e) => isPrimaryMod(e) && e.key === ',', command: 'settings', viaMenu: true },
    { match: (e) => isPrimaryMod(e) && e.key === '\\', command: 'toggle-panel', viaMenu: true },
    {
      match: (e) =>
        (e.metaKey || e.ctrlKey) &&
        e.shiftKey &&
        !e.altKey &&
        (e.code === 'Backslash' || e.key === '\\' || e.key === '|'),
      command: 'toggle-linear-pane',
      viaMenu: false
    },
    { match: (e) => isPrimaryMod(e) && e.key === '.', command: 'stop-generation', viaMenu: true }
  ];

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (!e.defaultPrevented && !anyModalOpen()) {
      const userBinding = shortcutsStore.findMatch(e, isMac);
      if (userBinding) {
        e.preventDefault();
        runCommand(userBinding.action.command, 'keyboard');
        return;
      }
    }

    const binding = KEY_COMMANDS.find((b) => b.match(e));
    if (binding) {
      if (binding.viaMenu && isElectron) return;
      e.preventDefault();
      runCommand(binding.command, 'keyboard');
      return;
    }
    // Modals, popovers and the lightbox own Escape via escapeStack.
    if (e.key === 'Escape' && !e.defaultPrevented && !hasEscapeLayers()) {
      if (orchestratorStore.modalTarget) orchestratorStore.closeModal();
      else if (orchestratorStore.threadsDrawerOpen) orchestratorStore.threadsDrawerOpen = false;
    }
  }
</script>

<svelte:window onkeydown={handleGlobalKeydown} />

<div class="app-frame">
  <AppTitlebar />
  <ConnectionBanners />

  <main class="workspace-main">
    <OrchestratorView anchorToasts={anchorToastInOrchestrator} />
    {#if !anchorToastInOrchestrator}
      <ToastStack />
    {/if}
  </main>
</div>

{#if settingsModal.mounted}
  {#await import('./lib/components/SettingsModal.svelte') then { default: SettingsModal }}
    <SettingsModal />
  {/await}
{/if}

{#if setupModal.mounted}
  {#await import('./lib/components/SetupModal.svelte') then { default: SetupModal }}
    <SetupModal />
  {/await}
{/if}

{#if projectModal.mounted}
  {#await import('./lib/components/ProjectModal.svelte') then { default: ProjectModal }}
    <ProjectModal />
  {/await}
{/if}

{#if store.searchOpen}
  {#await import('./lib/components/SearchModal.svelte') then { default: SearchModal }}
    <SearchModal />
  {/await}
{/if}

{#if store.lightboxAttachment}
  {#await import('./lib/components/ImageLightbox.svelte') then { default: ImageLightbox }}
    <ImageLightbox />
  {/await}
{/if}

<style>
  .app-frame {
    width: 100%;
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-sidebar);
  }

  .workspace-main {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    margin: 0 6px 6px;
    border-radius: 8px;
    background: var(--bg-chat);
    display: flex;
    overflow: hidden;
  }
</style>
