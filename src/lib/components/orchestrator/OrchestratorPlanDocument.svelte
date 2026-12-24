<script lang="ts">
  import { tick, untrack, type Snippet } from 'svelte';
  import { ArrowLeft, ArrowRight, Columns2, ListFilter, Sparkles } from 'lucide-svelte';
  import { api, ApiError } from '../../api';
  import { normalizePlanHeading, UNANCHORED_SECTION_ID } from '../../orchestratorPlanCard';
  import {
    buildPlanChangePayload,
    diffPlanDocuments,
    type PlanDocumentDiff
  } from '../../orchestratorPlanDiff';
  import {
    findDisplaySectionByHeading,
    findDisplaySectionById,
    groupPlanDisplaySections,
    pickDefaultPlanSectionId
  } from '../../orchestratorPlanSections';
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
    sectioned?: boolean;
    suppressArtifactIds?: ReadonlySet<string> | readonly string[] | null;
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
    sectioned = false,
    suppressArtifactIds = null,
    highlightQuotes = [],
    onJumpToQuestion,
    onInitialScrollHandled,
    onCompareChange
  }: Props = $props();

  let rootEl = $state<HTMLDivElement | null>(null);
  let tabListEl = $state<HTMLDivElement | null>(null);
  let comparing = $state(false);
  let filterChoice = $state<boolean | null>(null);
  let activeSectionId = $state<string | null>(null);
  let showAllSections = $state(false);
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
  const allDisplaySections = $derived(groupPlanDisplaySections(docDiff.sections));
  const visibleDisplaySections = $derived(
    showChangesOnly
      ? allDisplaySections.filter((s) => s.status !== 'unchanged')
      : allDisplaySections
  );
  const currentDisplaySections = $derived(
    visibleDisplaySections.filter((s) => s.status !== 'removed')
  );
  const navSections = $derived(showCompare ? visibleDisplaySections : currentDisplaySections);
  const useSectionTabs = $derived(sectioned && !showSummary && navSections.length > 1);
  const effectiveActiveSectionId = $derived(
    activeSectionId && navSections.some((s) => s.id === activeSectionId)
      ? activeSectionId
      : pickDefaultPlanSectionId(navSections, { hasPreviousVersion })
  );
  const activeIndex = $derived(
    navSections.findIndex((s) => s.id === effectiveActiveSectionId)
  );
  const renderedSections = $derived(
    useSectionTabs && !showAllSections && activeIndex >= 0
      ? [navSections[activeIndex]]
      : navSections
  );
  const prevNavSection = $derived(activeIndex > 0 ? navSections[activeIndex - 1] : null);
  const nextNavSection = $derived(
    activeIndex >= 0 && activeIndex < navSections.length - 1 ? navSections[activeIndex + 1] : null
  );
  const prevNavHeading = $derived(prevNavSection?.heading ?? '');
  const nextNavHeading = $derived(nextNavSection?.heading ?? '');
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
    for (const sec of allDisplaySections) {
      const ids = new Set([sec.id, ...sec.childSectionIds]);
      const seen = new Set<string>();
      const items: Array<{ question: OrchDecisionQuestion; index: number }> = [];
      questions.forEach((question, index) => {
        if (seen.has(question.id)) return;
        const secId = questionSectionMap[question.id] ?? UNANCHORED_SECTION_ID;
        if (ids.has(secId)) {
          seen.add(question.id);
          items.push({ question, index });
        }
      });
      if (items.length > 0) grouped[sec.id] = items;
    }
    return grouped;
  });

  const replyHighlightSectionIds = $derived.by(() => {
    const ids = new Set<string>();
    for (const quote of highlightQuotes) {
      const match = findDisplaySectionByHeading(allDisplaySections, quote.section_heading);
      if (match) ids.add(match.id);
    }
    return ids;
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
      showAllSections = false;
      activeSectionId = pickDefaultPlanSectionId(navSections, { hasPreviousVersion });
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

  function parseChildHeadings(el: HTMLElement): string[] {
    const raw = el.getAttribute('data-plan-child-headings');
    if (!raw) return [];
    try {
      const parsed: unknown = JSON.parse(raw);
      return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === 'string') : [];
    } catch {
      return [];
    }
  }

  /** A passage that can't be found again (reworded, or spanning markup) is left unmarked. */
  function findQuoteRanges(root: HTMLElement, quotes: readonly OrchPlanQuote[]): Range[] {
    const sections = [...root.querySelectorAll<HTMLElement>('[data-plan-section]')];
    const focused = useSectionTabs && !showAllSections;
    return quotes.flatMap((quote) => {
      const targetHeading = quote.section_heading;
      const normTarget = targetHeading ? normalizePlanHeading(targetHeading) : '';
      const section = targetHeading
        ? sections.find(
            (el) =>
              el.getAttribute('data-plan-heading') === targetHeading ||
              parseChildHeadings(el).includes(targetHeading)
          ) ??
          (normTarget
            ? sections.find((el) => {
                const heading = el.getAttribute('data-plan-heading') ?? '';
                if (normalizePlanHeading(heading) === normTarget) return true;
                return parseChildHeadings(el).some(
                  (child) => normalizePlanHeading(child) === normTarget
                );
              })
            : undefined)
        : undefined;
      if (
        !section &&
        focused &&
        targetHeading &&
        findDisplaySectionByHeading(navSections, targetHeading)
      ) {
        return [];
      }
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

  function selectSectionTab(sectionId: string, tabEl?: HTMLElement | null) {
    showAllSections = false;
    activeSectionId = sectionId;
    tabEl?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function handleTabKeydown(event: KeyboardEvent, idx: number) {
    const count = navSections.length;
    if (count === 0) return;
    let nextIdx = -1;
    if (event.key === 'ArrowRight') nextIdx = (idx + 1) % count;
    else if (event.key === 'ArrowLeft') nextIdx = (idx - 1 + count) % count;
    else if (event.key === 'Home') nextIdx = 0;
    else if (event.key === 'End') nextIdx = count - 1;
    if (nextIdx < 0) return;
    event.preventDefault();
    const target = navSections[nextIdx];
    showAllSections = false;
    activeSectionId = target.id;
    void tick().then(() => {
      const nextBtn = tabListEl?.querySelector<HTMLElement>(`[data-plan-tab="${target.id}"]`);
      nextBtn?.focus();
      nextBtn?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  }

  function scrollPlanTopIntoView() {
    if (!rootEl) return;
    let ancestor: HTMLElement | null = rootEl.parentElement;
    let containerTop = 0;
    while (ancestor) {
      const overflowY = getComputedStyle(ancestor).overflowY;
      if (overflowY === 'auto' || overflowY === 'scroll') {
        containerTop = ancestor.getBoundingClientRect().top;
        break;
      }
      ancestor = ancestor.parentElement;
    }
    if (rootEl.getBoundingClientRect().top < containerTop) {
      rootEl.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
  }

  function goToAdjacentSection(sectionId: string) {
    showAllSections = false;
    activeSectionId = sectionId;
    void tick().then(() => {
      scrollPlanTopIntoView();
      const tabBtn = tabListEl?.querySelector<HTMLElement>(`[data-plan-tab="${sectionId}"]`);
      tabBtn?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    });
  }

  export async function scrollToHeading(
    heading: string | null | undefined,
    highlightText?: string | null,
    pulse = true
  ) {
    const rawHeading = heading?.trim() ?? '';
    const snippet = highlightText?.trim().toLowerCase() ?? '';
    if (rawHeading) {
      const displayMatch = findDisplaySectionByHeading(allDisplaySections, rawHeading);
      if (displayMatch) {
        await scrollToSection(displayMatch.id, pulse);
        return;
      }
    }
    const targetHeading = rawHeading.toLowerCase();
    let match = targetHeading
      ? docDiff.sections.find(
          (s) => s.status !== 'removed' && s.heading.trim().toLowerCase() === targetHeading
        )
      : undefined;
    if (!match && snippet) {
      match = docDiff.sections.find(
        (s) =>
          s.status !== 'removed' &&
          `${s.heading}\n${s.rawBody}`.toLowerCase().includes(snippet.slice(0, 64))
      );
    }
    if (match) {
      await scrollToSection(match.id, pulse);
    }
  }
  export async function scrollToSection(sectionId: string, pulse = false) {
    if (!rootEl) return;
    summaryOpen = false;
    const displaySec = findDisplaySectionById(allDisplaySections, sectionId);
    const targetId = displaySec?.id ?? sectionId;
    if (displaySec) {
      if (!visibleDisplaySections.some((s) => s.id === displaySec.id)) filterChoice = false;
      activeSectionId = displaySec.id;
    } else if (!visibleDisplaySections.some((s) => s.id === sectionId)) {
      filterChoice = false;
    }
    await tick();
    requestAnimationFrame(() => {
      if (!rootEl) return;
      const el = rootEl.querySelector<HTMLElement>(`[data-plan-section="${targetId}"]`);
      if (!el) return;
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      const tabBtn = tabListEl?.querySelector<HTMLElement>(`[data-plan-tab="${targetId}"]`);
      tabBtn?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      if (pulse) {
        pulsedSectionId = targetId;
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

  {#if useSectionTabs}
    <div class="section-tabs-bar">
      <div
        class="section-tabs-list"
        role="tablist"
        aria-label="Plan sections"
        bind:this={tabListEl}
      >
        {#each navSections as sec, idx (sec.id)}
          {@const isSelected = !showAllSections && sec.id === effectiveActiveSectionId}
          {@const isTabStop = showAllSections ? idx === 0 : isSelected}
          {@const anchored = questionsBySection[sec.id] ?? []}
          {@const hasReply = replyHighlightSectionIds.has(sec.id)}
          <button
            type="button"
            role="tab"
            class="section-tab"
            class:active={isSelected}
            aria-selected={isSelected}
            tabindex={isTabStop ? 0 : -1}
            data-plan-tab={sec.id}
            onclick={(e) => selectSectionTab(sec.id, e.currentTarget)}
            onkeydown={(e) => handleTabKeydown(e, idx)}
          >
            {#if hasPreviousVersion && sec.status !== 'unchanged'}
              <span
                class="sec-tab-changed-dot"
                title={`Changed since v${previousVersion}`}
                aria-hidden="true"
              ></span>
            {/if}
            <span class="sec-tab-label"><IssueLinkedText text={sec.heading} interactive={false} /></span>
            {#if anchored.length > 0}
              <span
                class="sec-tab-decision"
                title={anchored
                  .map(
                    (item) => `Decision ${item.index + 1}: ${stripStatusRefs(item.question.prompt)}`
                  )
                  .join(' · ')}
              >
                {anchored.length === 1 ? `D${anchored[0].index + 1}` : `${anchored.length}D`}
              </span>
            {/if}
            {#if hasReply}
              <span class="sec-tab-reply-dot" title="Has open reply" aria-hidden="true"></span>
            {/if}
          </button>
        {/each}
      </div>

      <button
        type="button"
        class="section-all-toggle"
        class:active={showAllSections}
        aria-pressed={showAllSections}
        onclick={() => (showAllSections = !showAllSections)}
      >
        All sections
      </button>
    </div>
  {/if}

  {#if showSummary}
    <PlanChangeSummary
      load={summaryLoad}
      changes={planChanges}
      {previousVersion}
      onRetry={() => void loadSummary()}
    />
  {:else if showChangesOnly && visibleDisplaySections.length === 0}
    <p class="changes-note" role="status">No changes since v{previousVersion}.</p>
  {:else if showCompare}
    <div class="compare-grid" role="region" aria-label={`Side-by-side comparison of v${previousVersion} and v${revisionVersion}`}>
      <div class="compare-col-headers" aria-hidden="true">
        <div class="compare-col-head prev">v{previousVersion} · Previous</div>
        <div class="compare-col-head curr">v{revisionVersion} · Current</div>
      </div>

      {#each renderedSections as sec (sec.id)}
        {@const anchoredItems = questionsBySection[sec.id] ?? []}
        <section
          class="compare-row"
          class:hunk-pulse={pulsedSectionId === sec.id}
          data-plan-section={sec.id}
          data-plan-heading={sec.heading}
          data-plan-child-headings={sec.childHeadings.length > 0 ? JSON.stringify(sec.childHeadings) : undefined}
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
                    {suppressArtifactIds}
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
                    {suppressArtifactIds}
                  />
                </div>
              {/if}
            {/if}
          </div>
        </section>
      {/each}
    </div>
    {#if useSectionTabs && !showAllSections && activeIndex >= 0}
      <nav class="section-pager" aria-label="Plan section navigation">
        <button
          type="button"
          class="pager-btn prev"
          disabled={!prevNavSection}
          onclick={() => prevNavSection && goToAdjacentSection(prevNavSection.id)}
        >
          <ArrowLeft size={13} aria-hidden="true" />
          <span class="pager-btn-label">
            {#if prevNavSection}
              <IssueLinkedText text={prevNavHeading} interactive={false} />
            {:else}
              Previous
            {/if}
          </span>
        </button>

        <span class="pager-counter">{activeIndex + 1} / {navSections.length}</span>

        <button
          type="button"
          class="pager-btn next"
          disabled={!nextNavSection}
          onclick={() => nextNavSection && goToAdjacentSection(nextNavSection.id)}
        >
          <span class="pager-btn-label">
            {#if nextNavSection}
              Next: <IssueLinkedText text={nextNavHeading} interactive={false} />
            {:else}
              Next
            {/if}
          </span>
          <ArrowRight size={13} aria-hidden="true" />
        </button>
      </nav>
    {/if}
  {:else}
    <div class="plan-sections">
      {#each renderedSections as sec (sec.id)}
        {@const anchoredItems = questionsBySection[sec.id] ?? []}
        <section
          class="plan-section"
          class:changed={hasPreviousVersion && sec.status !== 'unchanged'}
          class:hunk-pulse={pulsedSectionId === sec.id}
          data-plan-section={sec.id}
          data-plan-heading={sec.heading}
          data-plan-child-headings={sec.childHeadings.length > 0 ? JSON.stringify(sec.childHeadings) : undefined}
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
                {suppressArtifactIds}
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
    {#if useSectionTabs && !showAllSections && activeIndex >= 0}
      <nav class="section-pager" aria-label="Plan section navigation">
        <button
          type="button"
          class="pager-btn prev"
          disabled={!prevNavSection}
          onclick={() => prevNavSection && goToAdjacentSection(prevNavSection.id)}
        >
          <ArrowLeft size={13} aria-hidden="true" />
          <span class="pager-btn-label">
            {#if prevNavSection}
              <IssueLinkedText text={prevNavHeading} interactive={false} />
            {:else}
              Previous
            {/if}
          </span>
        </button>

        <span class="pager-counter">{activeIndex + 1} / {navSections.length}</span>

        <button
          type="button"
          class="pager-btn next"
          disabled={!nextNavSection}
          onclick={() => nextNavSection && goToAdjacentSection(nextNavSection.id)}
        >
          <span class="pager-btn-label">
            {#if nextNavSection}
              Next: <IssueLinkedText text={nextNavHeading} interactive={false} />
            {:else}
              Next
            {/if}
          </span>
          <ArrowRight size={13} aria-hidden="true" />
        </button>
      </nav>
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

  .section-tabs-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    border-bottom: 1px solid var(--border-subtle);
    min-width: 0;
  }

  .section-tabs-list {
    display: flex;
    align-items: center;
    gap: 2px;
    overflow-x: auto;
    scrollbar-width: none;
    min-width: 0;
    flex: 1 1 auto;
  }

  .section-tabs-list::-webkit-scrollbar {
    display: none;
  }

  .section-tab {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    padding: 9px 10px;
    border: none;
    border-radius: 0;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      color var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) var(--ease-out);
  }

  .section-tab::after {
    content: '';
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 0;
    height: 2px;
    background: transparent;
    transition: background-color var(--dur-fast) var(--ease-out);
  }

  .section-tab:hover {
    color: var(--text-primary);
    background: var(--bg-surface-hover);
  }

  .section-tab.active {
    color: var(--text-strong);
    font-weight: 600;
  }

  .section-tab.active::after {
    background: var(--accent-color);
  }

  .sec-tab-label {
    max-width: 200px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sec-tab-changed-dot,
  .sec-tab-reply-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .sec-tab-changed-dot {
    background: var(--accent-text);
  }

  .sec-tab-reply-dot {
    background: var(--warning);
  }

  .sec-tab-decision {
    display: inline-flex;
    align-items: center;
    padding: 0 4px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-2xs);
    font-weight: 500;
    line-height: 1.5;
  }

  .section-tab.active .sec-tab-decision {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .section-all-toggle {
    flex: 0 0 auto;
    padding: 3px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .section-all-toggle:hover {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .section-all-toggle.active {
    background: var(--bg-surface-active);
    color: var(--text-strong);
  }

  .section-pager {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 0 4px;
    border-top: 1px solid var(--border-subtle);
  }

  .pager-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    max-width: 44%;
    padding: 4px 8px;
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

  .pager-btn:hover:not(:disabled) {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .pager-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .pager-btn-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pager-counter {
    flex: 0 0 auto;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .section-tab:focus-visible,
  .section-all-toggle:focus-visible,
  .pager-btn:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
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
