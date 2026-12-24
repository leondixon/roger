<script lang="ts">
  import { tick, untrack, type Snippet } from 'svelte';
  import { ArrowRight, Columns2, ListFilter, Sparkles } from 'lucide-svelte';
  import { api, ApiError } from '../../api';
  import { UNANCHORED_SECTION_ID } from '../../orchestratorPlanCard';
  import {
    buildPlanChangePayload,
    diffPlanDocuments,
    type PlanDocumentDiff
  } from '../../orchestratorPlanDiff';
  import {
    clearPaneQuotedHighlightRanges,
    createRangeFromOffsets,
    resolveTextOffsetInText,
    setPaneQuotedHighlightRanges
  } from '../../quotedHighlights';
  import type {
    OrchDecisionQuestion,
    OrchPlanChangeSummaryLoad,
    OrchPlanQuote
  } from '../../types';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import { stripStatusRefs } from '../../markdownInline';
  import PlanChangeSummary from './PlanChangeSummary.svelte';

  interface Props {
    decisionId: string;
    headerTitle?: string | null;
    currentMarkdown: string;
    previousMarkdown?: string | null;
    docDiff?: PlanDocumentDiff | null;
    revisionVersion?: number;
    previousVersionNumber?: number | null;
    artifactId?: string | null;
    initialComparing?: boolean;
    questions?: readonly OrchDecisionQuestion[];
    questionSectionMap?: Record<string, string>;
    initialScrollSectionId?: string | null;
    intro?: Snippet;
    /** Passages with an open reply, marked in the document. */
    highlightQuotes?: readonly OrchPlanQuote[];
    onJumpToQuestion?: (questionIndex: number) => void;
    onInitialScrollHandled?: () => void;
    onCompareChange?: (comparing: boolean) => void;
  }

  let {
    decisionId,
    headerTitle = null,
    currentMarkdown,
    previousMarkdown = null,
    docDiff: providedDocDiff = null,
    revisionVersion = 1,
    previousVersionNumber = null,
    artifactId = null,
    initialComparing = false,
    questions = [],
    questionSectionMap = {},
    initialScrollSectionId = null,
    intro,
    highlightQuotes = [],
    onJumpToQuestion,
    onInitialScrollHandled,
    onCompareChange
  }: Props = $props();

  let rootEl = $state<HTMLDivElement | null>(null);
  let comparing = $state(false);
  let filterChoice = $state<boolean | null>(null);
  let pulsedSectionId = $state<string | null>(null);
  let pulseTimer: ReturnType<typeof setTimeout> | null = null;
  let summaryOpen = $state(false);
  let summaryLoad = $state<OrchPlanChangeSummaryLoad>({ status: 'idle' });
  let summaryRequest = 0;

  const docDiff = $derived(
    providedDocDiff ?? diffPlanDocuments(previousMarkdown, currentMarkdown, { headerTitle })
  );
  const previousVersion = $derived(previousVersionNumber ?? Math.max(1, revisionVersion - 1));
  const hasPreviousVersion = $derived(
    revisionVersion >= 2 &&
      (Boolean(previousMarkdown && previousMarkdown.trim().length > 0) || docDiff.hasDiff)
  );
  const canSummarize = $derived(
    Boolean(artifactId) && hasPreviousVersion && docDiff.summary.changedSections > 0
  );
  const showSummary = $derived(summaryOpen && canSummarize);
  const showCompare = $derived(comparing && hasPreviousVersion && !showSummary);
  // On by default, except when nothing differs: filtering would then hide the whole Plan.
  const showChangesOnly = $derived(
    hasPreviousVersion && (filterChoice ?? docDiff.summary.changedSections > 0)
  );
  const filterActive = $derived(showChangesOnly && !showSummary);
  const planChanges = $derived(buildPlanChangePayload(docDiff));
  const summaryKey = $derived(`${decisionId}:${revisionVersion}:${JSON.stringify(planChanges)}`);
  const visibleSections = $derived(
    showChangesOnly ? docDiff.sections.filter((s) => s.status !== 'unchanged') : docDiff.sections
  );
  const currentSections = $derived(visibleSections.filter((s) => s.status !== 'removed'));
  const removedHeadings = $derived(
    docDiff.sections.filter((s) => s.status === 'removed').map((s) => s.heading)
  );
  const removedCount = $derived(docDiff.summary.removedSections);
  const highlightedCount = $derived(docDiff.summary.changedSections - removedCount);
  const changeSummary = $derived(
    [
      highlightedCount > 0
        ? `${highlightedCount} ${highlightedCount === 1 ? 'section' : 'sections'} changed`
        : '',
      removedCount > 0 ? `${removedCount} removed` : ''
    ]
      .filter(Boolean)
      .join(' · ')
  );

  const questionsBySection = $derived.by(() => {
    const grouped: Record<string, Array<{ question: OrchDecisionQuestion; index: number }>> = {};
    questions.forEach((q, index) => {
      const secId = questionSectionMap[q.id] ?? UNANCHORED_SECTION_ID;
      if (!grouped[secId]) grouped[secId] = [];
      grouped[secId].push({ question: q, index });
    });
    return grouped;
  });

  let lastRevisionKey: string | null = null;
  $effect(() => {
    const revisionKey = `${decisionId}:${revisionVersion}`;
    if (revisionKey === lastRevisionKey) return;
    lastRevisionKey = revisionKey;
    untrack(() => {
      comparing = initialComparing;
      filterChoice = null;
      pulsedSectionId = null;
    });
  });

  let lastSummaryKey: string | null = null;
  $effect(() => {
    if (summaryKey === lastSummaryKey) return;
    lastSummaryKey = summaryKey;
    untrack(() => {
      summaryRequest += 1;
      summaryOpen = false;
      summaryLoad = { status: 'idle' };
    });
  });

  $effect(() => {
    onCompareChange?.(showCompare);
  });

  $effect(() => {
    return () => {
      onCompareChange?.(false);
    };
  });

  // Handle cross-step "View in Plan" jumps cleanly once mounted on Step 0.
  $effect(() => {
    const targetId = initialScrollSectionId;
    if (!targetId) return;
    untrack(() => {
      void scrollToSection(targetId, true);
      onInitialScrollHandled?.();
    });
  });

  $effect(() => {
    return () => {
      if (pulseTimer) clearTimeout(pulseTimer);
    };
  });

  const HIGHLIGHT_PANE = 'orch-plan-replies';

  /** A passage that can't be found again (reworded, or spanning markup) is left unmarked. */
  function findQuoteRanges(root: HTMLElement, quotes: readonly OrchPlanQuote[]): Range[] {
    const sections = [...root.querySelectorAll<HTMLElement>('[data-plan-section]')];
    return quotes.flatMap((quote) => {
      const section = sections.find(
        (el) => el.getAttribute('data-plan-heading') === quote.section_heading
      );
      const container = section?.querySelector('.compare-cell.curr') ?? section ?? root;
      const match = resolveTextOffsetInText(container.textContent ?? '', {
        exactText: quote.text,
        startOffset: null,
        endOffset: null,
        prefix: '',
        suffix: ''
      });
      const range = match ? createRangeFromOffsets(container, match.start, match.end) : null;
      return range ? [range] : [];
    });
  }

  $effect(() => {
    const root = rootEl;
    const quotes = highlightQuotes;
    if (!root || quotes.length === 0 || showSummary) return;
    let frame = 0;
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() =>
        setPaneQuotedHighlightRanges(HIGHLIGHT_PANE, findQuoteRanges(root, quotes))
      );
    };
    // Markdown re-renders and view toggles replace the text nodes a Range points at.
    const observer = new MutationObserver(schedule);
    observer.observe(root, { childList: true, subtree: true, characterData: true });
    schedule();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      clearPaneQuotedHighlightRanges(HIGHLIGHT_PANE);
    };
  });

  function pressShowChanges() {
    filterChoice = showSummary ? true : !showChangesOnly;
    summaryOpen = false;
  }

  function pressCompare() {
    comparing = showSummary ? true : !comparing;
    summaryOpen = false;
  }

  function toggleSummary() {
    summaryOpen = !showSummary;
    if (summaryOpen && summaryLoad.status !== 'ready') void loadSummary();
  }

  async function loadSummary() {
    if (!artifactId || summaryLoad.status === 'loading') return;
    const request = ++summaryRequest;
    summaryLoad = { status: 'loading' };
    try {
      const summary = await api.summarizeOrchestratorPlanChanges(artifactId, {
        changes: planChanges
      });
      if (request === summaryRequest) summaryLoad = { status: 'ready', summary };
    } catch (err: unknown) {
      if (request !== summaryRequest) return;
      const noModel = err instanceof ApiError && err.data?.code === 'no_model';
      summaryLoad = { status: noModel ? 'no_model' : 'failed' };
    }
  }

  export async function scrollToSection(sectionId: string, pulse = false) {
    if (!rootEl) return;
    summaryOpen = false;
    // A jump to a section the filter hides must still land on it.
    if (!visibleSections.some((s) => s.id === sectionId)) filterChoice = false;
    await tick();
    requestAnimationFrame(() => {
      if (!rootEl) return;
      const el = rootEl.querySelector<HTMLElement>(`[data-plan-section="${sectionId}"]`);
      if (!el) return;
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      if (pulse) {
        pulsedSectionId = sectionId;
        if (pulseTimer) clearTimeout(pulseTimer);
        pulseTimer = setTimeout(() => {
          pulsedSectionId = null;
        }, 1200);
      }
    });
  }
</script>

<div class="plan-doc-root" bind:this={rootEl}>
  {#if hasPreviousVersion}
    <div class="rev-strip" role="region" aria-label="Plan revision comparison">
      <div class="rev-strip-left">
        <span class="rev-label">v{previousVersion} → v{revisionVersion}</span>
        {#if changeSummary}
          <span class="rev-sep" aria-hidden="true">·</span>
          <span class="rev-summary-text">{changeSummary}</span>
        {/if}
      </div>

      <div class="rev-strip-actions">
        {#if canSummarize}
          <button
            type="button"
            class="compare-toggle-btn"
            class:active={showSummary}
            aria-pressed={showSummary}
            onclick={toggleSummary}
          >
            <Sparkles size={13} aria-hidden="true" />
            <span>AI Summary</span>
          </button>
        {/if}
        <button
          type="button"
          class="compare-toggle-btn"
          class:active={filterActive}
          aria-pressed={filterActive}
          onclick={pressShowChanges}
        >
          <ListFilter size={13} aria-hidden="true" />
          <span>Show changes</span>
        </button>
        <button
          type="button"
          class="compare-toggle-btn"
          class:active={showCompare}
          aria-pressed={showCompare}
          onclick={pressCompare}
        >
          <Columns2 size={13} aria-hidden="true" />
          <span>{showCompare ? 'Hide comparison' : `Compare with v${previousVersion}`}</span>
        </button>
      </div>
    </div>
  {/if}

  {@render intro?.()}

  {#if showSummary}
    <PlanChangeSummary
      load={summaryLoad}
      changes={planChanges}
      {previousVersion}
      onRetry={() => void loadSummary()}
    />
  {:else if showChangesOnly && visibleSections.length === 0}
    <p class="changes-note" role="status">No changes since v{previousVersion}.</p>
  {:else if showCompare}
    <div class="compare-grid" role="region" aria-label={`Side-by-side comparison of v${previousVersion} and v${revisionVersion}`}>
      <div class="compare-col-headers" aria-hidden="true">
        <div class="compare-col-head prev">v{previousVersion} · Previous</div>
        <div class="compare-col-head curr">v{revisionVersion} · Current</div>
      </div>

      {#each visibleSections as sec (sec.id)}
        {@const anchoredItems = questionsBySection[sec.id] ?? []}
        <section
          class="compare-row"
          class:hunk-pulse={pulsedSectionId === sec.id}
          data-plan-section={sec.id}
          data-plan-heading={sec.heading}
        >
          <div class="compare-cell prev">
            <span class="compare-cell-kicker">v{previousVersion} · Previous</span>
            {#if sec.status === 'added'}
              <p class="compare-empty">Not in v{previousVersion}</p>
            {:else}
              <header class="sec-head">
                <div class="sec-title-wrap">
                  <h3 class="sec-title prev-title selectable">
                    <IssueLinkedText text={sec.previousHeading ?? sec.heading} />
                  </h3>
                  {#if sec.status === 'removed'}
                    <span class="compare-tag">Removed</span>
                  {/if}
                </div>
              </header>

              {#if (sec.previousRawBody ?? '').trim()}
                <div class="plan-prose prev-prose selectable">
                  <MessageMarkdown
                    content={sec.previousRawBody ?? ''}
                    messageId={`plan-doc-prev-${decisionId}-${sec.id}`}
                  />
                </div>
              {/if}
            {/if}
          </div>

          <div class="compare-cell curr">
            <span class="compare-cell-kicker">v{revisionVersion} · Current</span>
            {#if sec.status === 'removed'}
              <p class="compare-empty">Removed in v{revisionVersion}</p>
            {:else}
              <header class="sec-head">
                <div class="sec-title-wrap">
                  <h3 class="sec-title selectable"><IssueLinkedText text={sec.heading} /></h3>
                  {#if sec.status === 'updated'}
                    <span class="compare-tag">Updated</span>
                  {:else if sec.status === 'added'}
                    <span class="compare-tag">New</span>
                  {/if}
                </div>

                {#if anchoredItems.length > 0 && onJumpToQuestion}
                  <div class="sec-anchor-links">
                    {#each anchoredItems as item (item.question.id)}
                      <button
                        type="button"
                        class="sec-anchor-link"
                        title={stripStatusRefs(item.question.prompt)}
                        onclick={() => onJumpToQuestion?.(item.index)}
                      >
                        <span>Decision {item.index + 1}</span>
                        <ArrowRight size={11} aria-hidden="true" />
                      </button>
                    {/each}
                  </div>
                {/if}
              </header>

              {#if sec.rawBody.trim()}
                <div class="plan-prose selectable">
                  <MessageMarkdown
                    content={sec.rawBody}
                    messageId={`plan-doc-curr-${decisionId}-${sec.id}`}
                  />
                </div>
              {/if}
            {/if}
          </div>
        </section>
      {/each}
    </div>
  {:else}
    <div class="plan-sections">
      {#each currentSections as sec (sec.id)}
        {@const anchoredItems = questionsBySection[sec.id] ?? []}
        <section
          class="plan-section"
          class:changed={hasPreviousVersion && sec.status !== 'unchanged'}
          class:hunk-pulse={pulsedSectionId === sec.id}
          data-plan-section={sec.id}
          data-plan-heading={sec.heading}
        >
          <header class="sec-head">
            <div class="sec-title-wrap">
              <h3 class="sec-title selectable"><IssueLinkedText text={sec.heading} /></h3>
            </div>

            {#if anchoredItems.length > 0 && onJumpToQuestion}
              <div class="sec-anchor-links">
                {#each anchoredItems as item (item.question.id)}
                  <button
                    type="button"
                    class="sec-anchor-link"
                    title={stripStatusRefs(item.question.prompt)}
                    onclick={() => onJumpToQuestion?.(item.index)}
                  >
                    <span>Decision {item.index + 1}</span>
                    <ArrowRight size={11} aria-hidden="true" />
                  </button>
                {/each}
              </div>
            {/if}
          </header>

          {#if sec.rawBody.trim()}
            <div class="plan-prose selectable">
              <MessageMarkdown
                content={sec.rawBody}
                messageId={`plan-doc-${decisionId}-${sec.id}`}
              />
            </div>
          {/if}
        </section>
      {/each}
    </div>
    {#if showChangesOnly && removedHeadings.length > 0}
      <p class="changes-note selectable">
        Removed since v{previousVersion}: {removedHeadings.join(' · ')}
      </p>
    {/if}
  {/if}
</div>

<style>
  .plan-doc-root {
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    width: 100%;
    min-width: 0;
  }

  .rev-strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 0;
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
  }

  .rev-strip-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }

  .rev-label {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--text-secondary);
  }

  .rev-sep {
    color: var(--border-medium);
  }

  .rev-summary-text {
    color: var(--text-muted);
  }

  .rev-strip-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }

  .changes-note {
    margin: 0;
    padding: 16px 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    line-height: 1.5;
  }

  .compare-toggle-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .compare-toggle-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .compare-toggle-btn.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .plan-sections {
    display: flex;
    flex-direction: column;
  }

  .plan-section {
    padding: 16px 0;
    display: flex;
    flex-direction: column;
    gap: 9px;
    scroll-margin-top: 12px;
    transition: background-color var(--dur-slow) var(--ease-out);
  }

  .plan-section + .plan-section {
    border-top: 1px solid var(--border-subtle);
  }

  /* Mixing from the text color lifts the surface in dark theme and shades it in light theme. */
  .plan-section.changed {
    margin: 0 -12px;
    padding-left: 12px;
    padding-right: 12px;
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--text-primary) 4.5%, transparent);
  }

  .plan-section.changed + .plan-section,
  .plan-section + .plan-section.changed {
    border-top: none;
  }

  .plan-section.changed:first-child {
    margin-top: 8px;
  }

  .plan-section.changed + .plan-section.changed {
    margin-top: 4px;
  }

  .plan-section.hunk-pulse,
  .compare-row.hunk-pulse {
    background: color-mix(in srgb, var(--accent-soft) 32%, transparent);
    margin: 0 -22px;
    padding-left: 22px;
    padding-right: 22px;
  }

  .sec-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px;
  }

  .sec-title-wrap {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 7px;
  }

  .sec-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-md);
    font-weight: 600;
    letter-spacing: -0.012em;
    line-height: 1.35;
  }

  .sec-title.prev-title {
    color: var(--text-secondary);
  }

  .sec-anchor-links {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .sec-anchor-link {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .sec-anchor-link:hover {
    background: var(--bg-surface-hover);
    color: var(--accent-text);
  }

  .sec-anchor-link:focus-visible,
  .compare-toggle-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .plan-prose {
    font-size: var(--text-ui);
    line-height: 1.6;
    color: var(--text-primary);
  }

  .plan-prose.prev-prose {
    color: var(--text-secondary);
  }

  /* Flat Linear-style 2-column side-by-side comparison (zero git-diff styling) */
  .compare-grid {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .compare-col-headers {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    border-bottom: 1px solid var(--border-subtle);
  }

  .compare-col-head {
    padding: 9px 0;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    letter-spacing: 0.01em;
  }

  .compare-col-head.prev {
    padding-right: 20px;
    color: var(--text-muted);
    font-weight: 500;
  }

  .compare-col-head.curr {
    padding-left: 20px;
    border-left: 1px solid var(--border-subtle);
    color: var(--text-strong);
    font-weight: 600;
  }

  .compare-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    scroll-margin-top: 12px;
    transition: background-color var(--dur-slow) var(--ease-out);
  }

  .compare-row + .compare-row {
    border-top: 1px solid var(--border-subtle);
  }

  .compare-cell {
    min-width: 0;
    padding: 16px 0;
    display: flex;
    flex-direction: column;
    gap: 9px;
  }

  .compare-cell.prev {
    padding-right: 20px;
    opacity: 0.78;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .compare-cell.prev:hover {
    opacity: 0.96;
  }

  .compare-cell.curr {
    padding-left: 20px;
    border-left: 1px solid var(--border-subtle);
  }

  .compare-cell-kicker {
    display: none;
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 500;
    color: var(--text-muted);
    letter-spacing: 0.02em;
  }

  .compare-cell.curr .compare-cell-kicker {
    color: var(--text-secondary);
  }

  .compare-tag {
    display: inline-flex;
    align-items: center;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface-hover);
    color: var(--text-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
    letter-spacing: 0.02em;
  }

  .compare-empty {
    margin: 2px 0 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-style: italic;
  }

  @container (max-width: 680px) {
    .compare-col-headers {
      display: none;
    }

    .compare-row {
      grid-template-columns: 1fr;
    }

    .compare-cell.prev {
      padding-right: 0;
      padding-bottom: 12px;
    }

    .compare-cell.curr {
      padding-left: 0;
      padding-top: 12px;
      border-left: none;
      border-top: 1px solid var(--border-subtle);
    }

    .compare-cell-kicker {
      display: block;
    }
  }
</style>
