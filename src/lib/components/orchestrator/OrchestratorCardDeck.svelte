<script lang="ts">
  import { untrack } from 'svelte';
  import { ChevronLeft, ChevronRight, X } from 'lucide-svelte';
  import { isEditableElement } from '../../clipboardPaste';
  import { resolveDeckSelection } from '../../orchestratorCardDeck';
  import { setupName } from '../../mcpSetup';
  import {
    deckCardLabel,
    deckCardTabText,
    deckCardThread,
    deckCardTone,
    deckCardTooltip
  } from '../../orchestratorDeckCards';
  import { shortSubthreadNames } from '../../orchestratorSubthreads';
  import { linearPaneStore } from '../../stores/linearPane.svelte';
  import { store } from '../../stores/app.svelte';
  import {
    orchestratorStore,
    type OrchDeckCard,
    type OrchestratorInspectorTarget
  } from '../../stores/orchestrator.svelte';
  import type { OrchArtifact, OrchDecision, OrchStandaloneChat, OrchTask } from '../../types';
  import { Spinner } from '../ui';
  import OrchestratorBlockedCard from './OrchestratorBlockedCard.svelte';
  import OrchestratorDecisionCard from './OrchestratorDecisionCard.svelte';
  import OrchestratorMcpSetupCard from './OrchestratorMcpSetupCard.svelte';
  import OrchestratorPermissionCard from './OrchestratorPermissionCard.svelte';
  import OrchestratorReplyCard from './OrchestratorReplyCard.svelte';
  import OrchestratorResultsCard from './OrchestratorResultsCard.svelte';
  import OrchestratorReviewCard from './OrchestratorReviewCard.svelte';
  import StandaloneChatPane from './StandaloneChatPane.svelte';

  interface Props {
    cards: OrchDeckCard[];
    selectedCardKey?: string | null;
    modKey?: string;
    onSelectCardKey?: (key: string | null) => void;
    onExpandArtifact: (target: OrchestratorInspectorTarget) => void;
    onOpenAllArtifacts: (taskId: string) => void;
    onOpenLogs: (taskId: string) => void;
    onStartStandaloneThread?: (chat: OrchStandaloneChat) => void;
    onFlagWrongModel?: (task: OrchTask) => void;
    onCompareWideChange?: (wide: boolean) => void;
    onPutAway?: () => void;
  }

  let {
    cards,
    selectedCardKey = null,
    modKey = '⌘',
    onSelectCardKey,
    onExpandArtifact,
    onOpenAllArtifacts,
    onOpenLogs,
    onStartStandaloneThread,
    onFlagWrongModel,
    onCompareWideChange,
    onPutAway
  }: Props = $props();

  let activeCardId = $state<string | null>(untrack(() => orchestratorStore.activeCardKey));
  let lastKnownIndex = $state(0);
  let wideCard = $state(false);
  let compareWideCard = $state(false);
  let decisionCardRef = $state<ReturnType<typeof OrchestratorDecisionCard> | undefined>();
  let resultsCardRef = $state<ReturnType<typeof OrchestratorResultsCard> | undefined>();
  let reviewCardRef = $state<ReturnType<typeof OrchestratorReviewCard> | undefined>();
  let replyCardRef = $state<ReturnType<typeof OrchestratorReplyCard> | undefined>();
  let standaloneChatRef = $state<ReturnType<typeof StandaloneChatPane> | undefined>();

  const resolvedSelection = $derived(resolveDeckSelection(cards, activeCardId, lastKnownIndex));
  const safeIndex = $derived(resolvedSelection.activeIndex);
  const activeCard = $derived<OrchDeckCard | null>(
    resolvedSelection.activeCardId ? (cards[resolvedSelection.activeIndex] ?? null) : null
  );

  // Sync when parent jumps to a specific card (e.g. from the on-demand Threads drawer).
  $effect(() => {
    const key = selectedCardKey;
    if (!key) return;
    untrack(() => {
      const idx = cards.findIndex((c) => c.key === key);
      if (idx >= 0) {
        activeCardId = cards[idx].key;
        lastKnownIndex = idx;
      }
      onSelectCardKey?.(null);
    });
  });

  // Sync when navigation history or another controller changes the active card key externally.
  $effect(() => {
    const key = orchestratorStore.activeCardKey;
    if (!key) return;
    untrack(() => {
      if (key === activeCardId) return;
      const idx = cards.findIndex((c) => c.key === key);
      if (idx >= 0) {
        activeCardId = cards[idx].key;
        lastKnownIndex = idx;
      }
    });
  });

  // Pin the viewed card by stable ID and track its latest index so arriving cards never steal focus.
  $effect(() => {
    const { activeCardId: nextId, activeIndex: nextIndex } = resolvedSelection;
    untrack(() => {
      if (activeCardId !== nextId) activeCardId = nextId;
      if (lastKnownIndex !== nextIndex) lastKnownIndex = nextIndex;
      if (orchestratorStore.activeCardKey !== nextId) {
        orchestratorStore.activeCardKey = nextId;
      }
    });
  });

  $effect(() => {
    const card = activeCard;
    if (
      !card ||
      (card.kind !== 'decision' && card.kind !== 'review' && card.kind !== 'results')
    ) {
      wideCard = false;
    }
    if (!card || (card.kind !== 'decision' && card.kind !== 'results')) {
      compareWideCard = false;
    }
  });

  $effect(() => {
    onCompareWideChange?.(compareWideCard);
  });

  const ask = $derived(activeCard && 'ask' in activeCard ? (activeCard.ask ?? null) : null);

  function subthreadName(parentId: string, task: OrchTask): string {
    return (
      shortSubthreadNames(orchestratorStore.subthreadsByParent[parentId] ?? [])[task.id] ??
      task.title
    );
  }

  function decisionArtifacts(decision: OrchDecision): OrchArtifact[] {
    return orchestratorStore.artifactsByDecision[decision.id] ?? [];
  }

  function selectCardAt(idx: number) {
    if (cards.length === 0) return;
    const clamped = Math.max(0, Math.min(cards.length - 1, idx));
    activeCardId = cards[clamped].key;
    lastKnownIndex = clamped;
  }

  function step(delta: number) {
    if (cards.length === 0) return;
    selectCardAt(safeIndex + delta);
  }

  export function hasActiveCardFollowup(): boolean {
    return (
      activeCard?.kind === 'chat' ||
      activeCard?.kind === 'reply' ||
      activeCard?.kind === 'results' ||
      activeCard?.kind === 'decision' ||
      activeCard?.kind === 'review'
    );
  }

  export function activeCardTitle(): string | null {
    if (!activeCard) return null;
    if (activeCard.kind === 'chat') return activeCard.activeChat?.title || 'Chat';
    if (activeCard.kind === 'reply') {
      const firstPrompt = activeCard.reply.turns[0]?.promptText?.trim();
      return firstPrompt ? `Roger — ${firstPrompt}` : 'Roger Reply';
    }
    if (activeCard.kind === 'results') return activeCard.task.title;
    if (activeCard.kind === 'decision') return activeCard.decision.title || activeCard.task?.title || 'Decision';
    if (activeCard.kind === 'review') return activeCard.task.title;
    if (activeCard.kind === 'mcp_setup') return `MCP setup: ${setupName(activeCard.setup)}`;
    return activeCard.task?.title ?? deckCardLabel(activeCard);
  }

  export function isActiveCardPendingPlan(): boolean {
    return (
      activeCard?.kind === 'decision' &&
      activeCard.decision.kind === 'plan' &&
      activeCard.decision.status === 'pending'
    );
  }

  export function openPlanSideChat(
    text: string,
    sectionHeading?: string | null
  ): boolean {
    if (!isActiveCardPendingPlan() || !decisionCardRef) return false;
    decisionCardRef.openSideChat(text, sectionHeading);
    return true;
  }

  export function quoteIntoActiveCard(
    text: string,
    sourceLabel?: string | null,
    sectionHeading?: string | null
  ): boolean {
    if (activeCard?.kind === 'chat' && standaloneChatRef) {
      standaloneChatRef.insertQuote(text, sourceLabel ?? 'Roger');
      return true;
    }
    if (activeCard?.kind === 'reply' && replyCardRef) {
      replyCardRef.insertQuote(text, sourceLabel ?? 'Roger');
      return true;
    }
    if (activeCard?.kind === 'results' && resultsCardRef) {
      resultsCardRef.insertQuote(text, sourceLabel ?? activeCard.task.title);
      return true;
    }
    if (activeCard?.kind === 'decision' && decisionCardRef) {
      decisionCardRef.insertQuote(
        text,
        sourceLabel ?? activeCard.decision.title,
        sectionHeading
      );
      return true;
    }
    if (activeCard?.kind === 'review' && reviewCardRef) {
      reviewCardRef.insertQuote(text, sourceLabel ?? activeCard.task.title);
      return true;
    }
    return false;
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (
      cards.length === 0 ||
      orchestratorStore.modalTarget ||
      orchestratorStore.threadsDrawerOpen ||
      linearPaneStore.drawerOpen ||
      document.querySelector('[aria-modal="true"]') !== null
    ) {
      return;
    }
    const activeEl = document.activeElement;
    const inField = isEditableElement(activeEl);
    const inLauncher =
      activeEl instanceof HTMLElement && Boolean(activeEl.closest('.launcher-dock'));

    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && !inLauncher) {
      if (e.key === '1') {
        if (activeCard?.kind === 'decision') {
          e.preventDefault();
          void decisionCardRef?.confirmPrimary();
        } else if (activeCard?.kind === 'results') {
          e.preventDefault();
          void resultsCardRef?.confirmPrimary();
        } else if (activeCard?.kind === 'review') {
          e.preventDefault();
          void reviewCardRef?.approvePrimary();
        }
        return;
      }
      if (e.key === '2') {
        if (activeCard?.kind === 'chat') {
          e.preventDefault();
          orchestratorStore.closeStandaloneChat();
        } else if (activeCard?.kind === 'reply') {
          e.preventDefault();
          replyCardRef?.dismissSecondary();
        } else if (activeCard?.kind === 'decision') {
          e.preventDefault();
          void decisionCardRef?.dismissSecondary();
        } else if (activeCard?.kind === 'results') {
          e.preventDefault();
          resultsCardRef?.dismissSecondary();
        } else if (activeCard?.kind === 'review') {
          e.preventDefault();
          void reviewCardRef?.closeSecondary();
        } else if (activeCard?.kind === 'blocked') {
          e.preventDefault();
          orchestratorStore.dismissBlockedCard();
        }
        return;
      }
    }

    if (inField || e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'ArrowLeft') {
      e.preventDefault();
      step(-1);
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      step(1);
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if activeCard}
  <div class="deck-shell" class:wide={wideCard} class:compare-wide={compareWideCard}>
    <nav class="deck-nav" aria-label="Card deck navigation">
      <div class="deck-pills" role="tablist" aria-label="Pending cards">
        {#each cards as card, idx (card.key)}
          <button
            type="button"
            role="tab"
            aria-selected={idx === safeIndex}
            class="deck-pill"
            class:active={idx === safeIndex}
            title={deckCardTooltip(card, store.projectPrefixById)}
            aria-label={deckCardThread(card) ? deckCardTooltip(card, store.projectPrefixById) : undefined}
            onclick={() => selectCardAt(idx)}
          >
            {#if card.kind === 'chat' && orchestratorStore.hasStreamingStandaloneChat}
              <Spinner size={9} />
            {:else}
              <span class={`deck-pill-dot ${deckCardTone(card)}`} aria-hidden="true"></span>
            {/if}
            <span>{deckCardTabText(card, store.projectPrefixById)}</span>
          </button>
        {/each}
      </div>

      <div class="deck-arrows">
        <span class="deck-counter">{safeIndex + 1} of {cards.length}</span>
        <button
          type="button"
          class="deck-arrow"
          disabled={safeIndex === 0}
          aria-label="Previous card"
          title="Previous card (←)"
          onclick={() => step(-1)}
        >
          <ChevronLeft size={13} aria-hidden="true" />
        </button>
        <button
          type="button"
          class="deck-arrow"
          disabled={safeIndex >= cards.length - 1}
          aria-label="Next card"
          title="Next card (→)"
          onclick={() => step(1)}
        >
          <ChevronRight size={13} aria-hidden="true" />
        </button>
        {#if onPutAway}
          <button
            type="button"
            class="deck-arrow"
            aria-label="Put cards away"
            title="Put cards away (Esc)"
            onclick={onPutAway}
          >
            <X size={13} aria-hidden="true" />
          </button>
        {/if}
      </div>
    </nav>

    {#if ask && activeCard.task}
      <p class="ask-from">
        <span class="ask-parent">{ask.parent.title}</span>
        <span>
          {subthreadName(ask.parent.id, activeCard.task)} needs you{ask.taskIds.length > 1
            ? ` · 1 of ${ask.taskIds.length}`
            : ''}
        </span>
      </p>
    {/if}

    <div class="deck-stack" class:from-subthread={ask}>
      <div class="deck-front">
        <!-- why: keying by card.kind isolates each branch's reactive card source so an outgoing card never reads another kind's shape (e.g. undefined decision) during Svelte 5 teardown -->
        {#each activeCard ? [activeCard] : [] as card (card.kind)}
          {#if card.kind === 'chat'}
            <article class="deck-card chat-deck-card" aria-label="Standalone chat">
              {#if card.activeChat}
                <StandaloneChatPane
                  bind:this={standaloneChatRef}
                  tabs={card.chats}
                  sideChat={card.activeChat}
                  onSelectTab={(chatId) => orchestratorStore.selectStandaloneChat(chatId)}
                  onNewTab={() =>
                    void orchestratorStore.createStandaloneChat({
                      project_id: store.launcherProjectId
                    })}
                  onClose={() => orchestratorStore.closeStandaloneChat()}
                  onOpenThread={onOpenLogs}
                  onStartThread={onStartStandaloneThread}
                />
              {:else}
                <div class="chat-deck-loading">
                  <Spinner size={16} label="Opening chat" />
                </div>
              {/if}
            </article>
          {:else if card.kind === 'reply'}
            <OrchestratorReplyCard
              bind:this={replyCardRef}
              replyCard={card.reply}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {modKey}
              onOpenThread={onOpenLogs}
            />
          {:else if card.kind === 'results'}
            {#key card.key}
              <OrchestratorResultsCard
                bind:this={resultsCardRef}
                decision={card.decision}
                task={card.task}
                {modKey}
                {onExpandArtifact}
                {onOpenLogs}
                onWideChange={(wide) => (wideCard = wide)}
                onCompareWideChange={(wide) => (compareWideCard = wide)}
              />
            {/key}
          {:else if card.kind === 'decision'}
            <OrchestratorDecisionCard
              bind:this={decisionCardRef}
              decision={card.decision}
              task={card.task}
              artifacts={decisionArtifacts(card.decision)}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {modKey}
              {onExpandArtifact}
              {onOpenAllArtifacts}
              {onFlagWrongModel}
              onWideChange={(wide) => (wideCard = wide)}
              onCompareWideChange={(wide) => (compareWideCard = wide)}
            />
          {:else if card.kind === 'review'}
            <OrchestratorReviewCard
              bind:this={reviewCardRef}
              task={card.task}
              artifacts={orchestratorStore.artifactsByTask[card.task.id] ?? []}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {modKey}
              {onExpandArtifact}
              {onOpenAllArtifacts}
              {onOpenLogs}
              {onFlagWrongModel}
              onWideChange={(wide) => (wideCard = wide)}
            />
          {:else if card.kind === 'blocked'}
            <OrchestratorBlockedCard
              task={card.task}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {modKey}
            />
          {:else if card.kind === 'permission'}
            <OrchestratorPermissionCard
              kind="permission"
              permission={card.permission}
              task={card.task}
              artifactCount={card.task
                ? (orchestratorStore.artifactGroupsByTask[card.task.id]?.length ?? 0)
                : 0}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {onOpenAllArtifacts}
            />
          {:else if card.kind === 'mcp_setup'}
            {#key card.setup.id}
              <OrchestratorMcpSetupCard
                setup={card.setup}
                deckIndex={safeIndex}
                deckTotal={cards.length}
              />
            {/key}
          {:else}
            <OrchestratorPermissionCard
              kind="approval"
              approval={card.approval}
              task={card.task}
              artifactCount={card.task
                ? (orchestratorStore.artifactGroupsByTask[card.task.id]?.length ?? 0)
                : 0}
              deckIndex={safeIndex}
              deckTotal={cards.length}
              {onOpenAllArtifacts}
            />
          {/if}
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  .deck-shell {
    width: 100%;
    max-width: 820px;
    max-height: 100%;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    transition: max-width var(--dur-base) var(--ease-out);
  }

  .deck-shell.wide {
    max-width: min(920px, 94vw);
  }

  .deck-shell.compare-wide {
    max-width: min(1240px, 95vw);
  }

  @media (prefers-reduced-motion: reduce) {
    .deck-shell {
      transition: none;
    }
  }

  .deck-nav {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 0 2px;
  }

  .deck-pills {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .deck-pills::-webkit-scrollbar {
    display: none;
  }

  .deck-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    height: 24px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .deck-pill:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .deck-pill.active {
    background: var(--bg-surface);
    border-color: var(--border-subtle);
    color: var(--text-strong);
  }

  .deck-pill:focus-visible,
  .deck-arrow:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .deck-pill-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }

  .deck-pill-dot.reply {
    background: var(--warning);
  }

  .deck-pill-dot.plan {
    background: var(--success);
  }

  .deck-pill-dot.warn {
    background: var(--warning);
  }

  .deck-pill-dot.danger {
    background: var(--danger);
  }

  .deck-pill-dot.accent {
    background: var(--accent-text);
  }

  .deck-pill-dot.muted {
    background: var(--text-muted);
  }

  .deck-arrows {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
  }

  .deck-counter {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    margin-right: 4px;
  }

  .deck-arrow {
    width: 24px;
    height: 24px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .deck-arrow:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    border-color: var(--border-subtle);
    color: var(--text-strong);
  }

  .deck-arrow:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .deck-stack {
    position: relative;
    width: 100%;
    flex: 0 1 auto;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .ask-from {
    flex: 0 0 auto;
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 0 2px -2px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .ask-parent {
    min-width: 0;
    overflow: hidden;
    color: var(--text-primary);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .deck-stack.from-subthread {
    width: auto;
    margin-left: 18px;
  }

  .deck-front {
    position: relative;
    z-index: 2;
    flex: 0 1 auto;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .deck-front > :global(.deck-card),
  .deck-front > :global(.deck-card.wide) {
    flex: 0 1 auto;
    min-height: 0;
    max-height: 100%;
  }

  .chat-deck-card {
    position: relative;
    z-index: 2;
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    width: 100%;
    height: clamp(420px, 66vh, 680px);
    min-height: 0;
    max-height: 100%;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .chat-deck-loading {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
  }
</style>
