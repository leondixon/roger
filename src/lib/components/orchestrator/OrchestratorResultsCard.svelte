<script lang="ts" module>
  const drafts = new Map<string, { picks: string[] | null; note: string }>();
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { ArrowLeft, Columns2, FileText, Maximize2 } from 'lucide-svelte';
  import { api } from '../../api';
  import { formatCompactTaskModelLabel } from '../../models';
  import { listThreadFiles } from '../../orchestratorArtifacts';
  import {
    buttonName,
    continueLabel,
    describeResultCounts,
    isPage,
    isPicture,
    openSubthreads,
    pickResultArtifact,
    planLabel,
    shortSubthreadNames,
    subthreadState,
    summaryLine
  } from '../../orchestratorSubthreads';
  import { store } from '../../stores/app.svelte';
  import {
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../../stores/orchestrator.svelte';
  import type { OrchArtifact, OrchDecision, OrchTask } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import { Badge, Button, ConfirmBar, IconButton, Spinner } from '../ui';
  import OrchestratorFollowupInput from './OrchestratorFollowupInput.svelte';
  import { provideFileThread } from './fileThread';
  import { artifactDisplayIcon, artifactKindLabel } from './helpers';

  interface Props {
    decision: OrchDecision;
    task: OrchTask;
    modKey?: string;
    onExpandArtifact: (target: OrchestratorInspectorTarget) => void;
    onOpenLogs: (taskId: string) => void;
    onWideChange?: (wide: boolean) => void;
    onCompareWideChange?: (wide: boolean) => void;
  }

  let {
    decision,
    task,
    modKey = '⌘',
    onExpandArtifact,
    onOpenLogs,
    onWideChange,
    onCompareWideChange
  }: Props = $props();

  type Action = 'continue' | 'plan' | 'note' | 'close' | 'delete';

  // why: The deck moves on to another card as soon as this one is settled, taking the props with it.
  const decisionId = untrack(() => decision.id);
  const taskId = untrack(() => task.id);
  provideFileThread(() => taskId);

  const draft = drafts.get(decisionId);
  let picks = $state<string[] | null>(draft?.picks ?? null);
  let note = $state(draft?.note ?? '');
  let comparing = $state(false);
  let confirmingClose = $state(false);
  let busyAction = $state<Action | null>(null);
  let busySubId = $state<string | null>(null);
  let noPicture = $state<Record<string, boolean>>({});
  let pictureLoaded = $state<Record<string, boolean>>({});
  let inputRef = $state<ReturnType<typeof OrchestratorFollowupInput> | undefined>();

  const subs = $derived(openSubthreads(orchestratorStore.subthreadsByParent[task.id] ?? []));
  const names = $derived(shortSubthreadNames(subs));
  const optionById = $derived(new Map(decision.options.map((o) => [o.id, o])));
  // why: Until the user ticks something, the recommendation is ticked, even if it is still updating.
  const picked = $derived(
    subs.filter(
      (s) =>
        subthreadState(s) === 'ready' &&
        (picks ? picks.includes(s.id) : optionById.get(s.id)?.recommended)
    )
  );
  const pair = $derived(comparing && picked.length === 2 ? picked : null);
  const parentWorking = $derived(task.status === 'running');
  const parentFiles = $derived(threadFiles(task.id));
  const locked = $derived(busyAction !== null || parentWorking);

  $effect(() => {
    drafts.set(decisionId, { picks, note });
  });

  $effect(() => {
    onCompareWideChange?.(pair !== null);
  });

  onMount(() => {
    onWideChange?.(true);
    return () => {
      onWideChange?.(false);
      onCompareWideChange?.(false);
    };
  });

  function resultArtifact(sub: OrchTask) {
    return pickResultArtifact(orchestratorStore.artifactsByTask[sub.id] ?? []);
  }

  function threadFiles(id: string) {
    return listThreadFiles(orchestratorStore.artifactsByTask[id] ?? []);
  }

  function toggle(sub: OrchTask) {
    const current = picked.map((s) => s.id);
    picks = current.includes(sub.id)
      ? current.filter((id) => id !== sub.id)
      : [...current, sub.id];
  }

  async function run(action: Action, failure: string, work: () => Promise<void>) {
    if (busyAction) return;
    busyAction = action;
    try {
      await work();
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : failure);
    } finally {
      busyAction = null;
    }
  }

  async function continueWith(chosen: OrchTask[]) {
    if (locked || chosen.length === 0) return;
    const payload = inputRef?.getPayload();
    if (payload?.uploading) return;
    const label = continueLabel(chosen.map((s) => names[s.id]));
    await run('continue', 'Failed to continue', async () => {
      await orchestratorStore.continueWithResults(
        decisionId,
        chosen.map((s) => s.id),
        payload?.text ?? note.trim(),
        payload?.attachments ?? []
      );
      drafts.delete(decisionId);
      inputRef?.clearExtras();
      store.showToast(`${label.replace('Continue', 'Continuing')}. All results are in History.`, {
        variant: 'success'
      });
    });
  }

  async function planWith(chosen: OrchTask[]) {
    if (locked || subs.length === 0) return;
    const payload = inputRef?.getPayload();
    if (payload?.uploading) return;
    const label = planLabel(chosen.map((s) => names[s.id]));
    await run('plan', 'Failed to start planning', async () => {
      await orchestratorStore.continueWithResults(
        decisionId,
        chosen.map((s) => s.id),
        payload?.text ?? note.trim(),
        payload?.attachments ?? [],
        'plan'
      );
      drafts.delete(decisionId);
      inputRef?.clearExtras();
      const toast =
        chosen.length > 0
          ? `${label.replace('Plan', 'Planning')}. All results are in History.`
          : 'Drafting a plan from these results. All results are in History.';
      store.showToast(toast, { variant: 'success' });
    });
  }

  async function sendNote() {
    if (locked) return;
    const payload = inputRef?.getPayload();
    if (!payload || payload.uploading) return;
    if (!payload.text && payload.attachments.length === 0) return;
    const { title } = task;
    await run('note', 'Failed to send the note', async () => {
      await orchestratorStore.sendTaskFollowup(taskId, payload.text, payload.attachments);
      note = '';
      drafts.delete(decisionId);
      inputRef?.clearExtras();
      store.showToast(`Sent feedback to “${title}” — working on changes`, {
        variant: 'success'
      });
    });
  }

  async function deleteAll() {
    await run('delete', 'Failed to delete', async () => {
      const { title } = task;
      const count = subs.length;
      await orchestratorStore.deleteTask(taskId);
      drafts.delete(decisionId);
      store.showToast(`Deleted “${title}” and its ${count} sub-threads`);
    });
    confirmingClose = false;
  }

  async function onSub(sub: OrchTask, failure: string, work: () => Promise<unknown>) {
    if (busySubId) return;
    busySubId = sub.id;
    try {
      await work();
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : failure);
    } finally {
      busySubId = null;
    }
  }

  const retry = (sub: OrchTask) =>
    onSub(sub, 'Failed to start it again', () => orchestratorStore.resumeTask(sub.id));
  const remove = (sub: OrchTask) =>
    onSub(sub, 'Failed to remove it', () => orchestratorStore.deleteTask(sub.id));

  export function confirmPrimary() {
    return continueWith(picked);
  }

  export function dismissSecondary() {
    if (busyAction === null) confirmingClose = true;
  }

  async function closeAll() {
    await run('close', 'Failed to close', async () => {
      const { title } = task;
      await orchestratorStore.dismissDecision(decisionId);
      drafts.delete(decisionId);
      store.showToast(`Closed “${title}”. Everything is kept in History.`);
    });
    confirmingClose = false;
  }

  export function insertQuote(text: string, sourceLabel?: string | null) {
    inputRef?.insertQuote(text, sourceLabel ?? decision.title);
  }

  function openResult(sub: OrchTask) {
    const artifact = resultArtifact(sub);
    if (artifact) onExpandArtifact({ kind: 'artifact', artifactId: artifact.id });
    else onOpenLogs(sub.id);
  }

  function describeSub(sub: OrchTask): string {
    switch (subthreadState(sub)) {
      case 'failed':
        return sub.error ? `Failed: ${sub.error}` : 'Failed';
      case 'stopped':
        return 'Stopped before it finished.';
      case 'asking':
        return 'Waiting for your answer on its own card.';
      case 'updating':
        return (
          orchestratorStore.liveActivity[sub.id]?.activity || sub.current_activity || 'Working on it'
        );
      default:
        return optionById.get(sub.id)?.description || summaryLine(sub.latest_summary);
    }
  }
</script>

{#snippet files(artifacts: OrchArtifact[], label: string)}
  <ul class="files" aria-label={label}>
    {#each artifacts as artifact (artifact.id)}
      {@const Icon = artifactDisplayIcon(artifact)}
      <li>
        <button
          type="button"
          class="file"
          title={`${artifactKindLabel(artifact.kind)}: ${artifact.title}`}
          onclick={() => onExpandArtifact({ kind: 'artifact', artifactId: artifact.id })}
        >
          <Icon size={12} aria-hidden="true" />
          <span>{artifact.title}</span>
        </button>
      </li>
    {/each}
  </ul>
{/snippet}

{#snippet still(sub: OrchTask)}
  {@const artifact = resultArtifact(sub)}
  {#if artifact && (isPage(artifact) || isPicture(artifact)) && !noPicture[artifact.id]}
    <img
      src={isPage(artifact)
        ? api.orchestratorArtifactStillUrl(artifact.id)
        : api.orchestratorArtifactMediaUrl(artifact.id)}
      alt={`${names[sub.id]} preview`}
      class:loading={!pictureLoaded[artifact.id]}
      onload={() => (pictureLoaded[artifact.id] = true)}
      onerror={() => (noPicture[artifact.id] = true)}
    />
    {#if !pictureLoaded[artifact.id]}
      <span class="no-picture">Loading preview…</span>
    {/if}
  {:else}
    <span class="no-picture">{artifact ? artifact.title : 'No result'}</span>
  {/if}
{/snippet}

{#snippet live(sub: OrchTask)}
  {@const artifact = resultArtifact(sub)}
  {#if artifact && isPage(artifact)}
    {#await api.orchestratorArtifactPreviewUrl(artifact.id) then src}
      <iframe title={names[sub.id]} sandbox="allow-scripts" {src}></iframe>
    {/await}
  {:else if artifact && isPicture(artifact)}
    {@render still(sub)}
  {:else}
    <div class="live-text">
      <MessageMarkdown content={sub.latest_summary} messageId={`result-${sub.id}`} fileThreadId={sub.id} />
    </div>
  {/if}
{/snippet}

<article class="deck-card" data-pending-card={decision.id} data-card-kind="results" aria-label="Results card">
  <header class="card-head">
    <span class="kind-label">
      <span class="kind-dot" aria-hidden="true"></span>
      Results
    </span>
    {#if pair}
      <Button size="xs" variant="ghost" onclick={() => (comparing = false)}>
        <ArrowLeft size={12} aria-hidden="true" />
        Back to all {subs.length}
      </Button>
    {:else}
      <span class="counts">{describeResultCounts(subs)}</span>
    {/if}
  </header>

  <div class="card-body">
    {#if pair}
      <div class="pair">
        {#each pair as sub (sub.id)}
          {@const made = threadFiles(sub.id)}
          <section class="tile" aria-label={names[sub.id]}>
            <div class="live">{@render live(sub)}</div>
            <div class="tile-text">
              <h3 class="tile-name">{names[sub.id]}</h3>
              <p class="tile-detail"><IssueLinkedText text={describeSub(sub)} status threadId={optionById.get(sub.id)?.description ? undefined : sub.id} /></p>
            </div>
            {#if made.length > 0}
              {@render files(made, `Files from ${names[sub.id]}`)}
            {/if}
          </section>
        {/each}
      </div>
    {:else}
      <h2 class="card-title">{decision.title || task.title}</h2>
      {#if parentFiles.length > 0}
        <section class="parent-files">
          <h3 class="files-heading">From this thread</h3>
          {@render files(parentFiles, 'Files from this thread')}
        </section>
      {/if}
      {#if decision.summary.trim()}
        <div class="comparison">
          <MessageMarkdown content={decision.summary} messageId={`results-${decision.id}`} />
        </div>
      {:else if decision.question}
        <p class="comparison"><IssueLinkedText text={decision.question} status /></p>
      {/if}

      <ul class="grid">
        {#each subs as sub (sub.id)}
          {@const state = subthreadState(sub)}
          {@const isPicked = picked.some((s) => s.id === sub.id)}
          {@const model = formatCompactTaskModelLabel(sub.model, store.providerModels)}
          {@const made = threadFiles(sub.id)}
          <li class="tile" class:picked={isPicked} class:pickable={state === 'ready'}>
            <svelte:element this={state === 'ready' ? 'label' : 'div'} class="tile-main">
              <span class="picture" class:dimmed={state !== 'ready'}>
                {@render still(sub)}
              </span>
              <span class="tile-text">
                <span class="tile-name">
                  {#if state === 'ready'}
                    <input
                      type="checkbox"
                      checked={isPicked}
                      disabled={busyAction !== null}
                      onchange={() => toggle(sub)}
                    />
                  {:else if state === 'updating'}
                    <Spinner size={10} />
                  {/if}
                  <span title={sub.title}>{names[sub.id]}</span>
                </span>
                <span class="tile-detail"><IssueLinkedText text={describeSub(sub)} status interactive={false} /></span>
                {#if model && state !== 'failed' && state !== 'stopped'}
                  <span class="tile-model">{model.label}</span>
                {/if}
              </span>
            </svelte:element>

            {#if state === 'failed' || state === 'stopped'}
              <span class="tile-links">
                <button type="button" disabled={busySubId !== null} onclick={() => void retry(sub)}>
                  {state === 'failed' ? 'Retry' : 'Resume'}
                </button>
                <span aria-hidden="true">·</span>
                <button type="button" disabled={busySubId !== null} onclick={() => void remove(sub)}>
                  Remove
                </button>
              </span>
            {/if}

            {#if made.length > 0}
              {@render files(made, `Files from ${names[sub.id]}`)}
            {/if}

            <span class="tile-tag">
              {#if state === 'updating'}
                <Badge size="xs" pill>Updating</Badge>
              {:else if state === 'asking'}
                <Badge size="xs" pill tone="warning">Has a question</Badge>
              {:else if state === 'ready' && optionById.get(sub.id)?.recommended}
                <Badge size="xs" pill variant="solid" tone="accent">Recommended</Badge>
              {/if}
            </span>
            <span class="tile-open">
              <IconButton
                size="xs"
                ariaLabel={`Open ${names[sub.id]}`}
                title="Open full screen"
                onclick={() => openResult(sub)}
              >
                <Maximize2 size={11} />
              </IconButton>
            </span>
          </li>
        {/each}
      </ul>
    {/if}

    {#if parentWorking}
      <p class="working" role="status">
        <Spinner size={11} />
        {orchestratorStore.liveActivity[task.id]?.activity || 'Updating this card'}
      </p>
    {/if}
    <OrchestratorFollowupInput
      bind:this={inputRef}
      id={`results-note-${decision.id}`}
      draftKey={`results:${decision.id}`}
      bind:value={note}
      ariaLabel={`Note on ${decision.title || task.title}`}
      placeholder="Add a note, ask for a plan or change, or ask for more versions"
      sendLabel="Send note"
      disabled={locked}
      busy={busyAction === 'note'}
      onSubmit={() => void sendNote()}
    />
  </div>

  {#if confirmingClose}
    <div class="card-foot">
      <ConfirmBar
        compact
        tone="accent"
        message="Close without picking?"
        description="Keep all results in History, or delete this thread and its sub-threads, with their artifacts, worktrees and branches, for good."
        altLabel="Delete everything"
        onAlt={() => void deleteAll()}
        altBusy={busyAction === 'delete'}
        confirmLabel="Close, keep results"
        busy={busyAction === 'close'}
        onConfirm={() => void closeAll()}
        onCancel={() => (confirmingClose = false)}
      />
    </div>
  {:else}
    <footer class="card-foot">
      <div class="foot-group">
        <Button
          size="sm"
          variant="ghost"
          disabled={busyAction !== null}
          title="Close without picking, then keep or delete the results"
          onclick={dismissSecondary}
        >
          Close
          <kbd class="card-kbd">{modKey}2</kbd>
        </Button>
      </div>
      <div class="foot-group">
        {#if pair}
          {#each pair as sub (sub.id)}
            <Button size="sm" disabled={locked} onclick={() => void continueWith([sub])}>
              Continue with {buttonName(names[sub.id])}
            </Button>
          {/each}
        {:else}
          <Button size="sm" disabled={picked.length !== 2} onclick={() => (comparing = true)}>
            <Columns2 size={12} aria-hidden="true" />
            {picked.length === 2
              ? `Compare ${picked.map((s) => buttonName(names[s.id])).join(' and ')}`
              : 'Tick two to compare'}
          </Button>
        {/if}
        <Button
          size="sm"
          loading={busyAction === 'plan'}
          disabled={locked || subs.length === 0}
          title="Draft a Plan Card from the selected results before building"
          onclick={() => void planWith(picked)}
        >
          <FileText size={12} aria-hidden="true" />
          {pair ? 'Plan with both' : planLabel(picked.map((s) => names[s.id]))}
        </Button>
        <Button
          size="sm"
          variant="primary"
          loading={busyAction === 'continue'}
          disabled={locked || picked.length === 0}
          onclick={() => void continueWith(picked)}
        >
          {pair ? 'Continue with both' : continueLabel(picked.map((s) => names[s.id]))}
          <kbd class="card-kbd on-primary">{modKey}1</kbd>
        </Button>
      </div>
    </footer>
  {/if}
</article>

<style>
  .deck-card {
    display: flex;
    flex-direction: column;
    width: 100%;
    container-type: inline-size;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: 0 2px 14px rgba(0, 0, 0, 0.16);
    overflow: hidden;
  }

  .card-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 41px;
    padding: 6px 22px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .kind-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--accent-text);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }

  .counts {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .card-body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 18px 22px;
    overflow-y: auto;
  }

  .card-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-lg);
    font-weight: 600;
    line-height: 1.35;
  }

  .comparison {
    margin: -8px 0 0;
    color: var(--text-secondary);
    font-size: var(--text-sm);
    line-height: 1.5;
  }

  .grid,
  .pair {
    display: grid;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .grid {
    grid-template-columns: repeat(auto-fill, minmax(min(230px, 100%), 1fr));
  }

  .pair {
    grid-template-columns: 1fr 1fr;
  }

  @container (max-width: 640px) {
    .pair {
      grid-template-columns: 1fr;
    }
  }

  .tile {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    overflow: hidden;
  }

  .tile.picked {
    border-color: var(--accent-color);
    box-shadow: 0 0 0 1px var(--accent-color);
  }

  .tile:has(input:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .tile-main {
    display: flex;
    flex: 1;
    flex-direction: column;
  }

  .tile.pickable .tile-main {
    cursor: pointer;
  }

  .picture,
  .live {
    position: relative;
    display: grid;
    place-items: center;
    background: var(--bg-chat);
  }

  .picture {
    aspect-ratio: 16 / 9;
  }

  .picture.dimmed :global(img) {
    opacity: 0.4;
  }

  .picture :global(img),
  .live :global(img) {
    display: block;
    width: 100%;
    height: 100%;
    min-height: 0;
    object-fit: cover;
  }

  .live {
    height: min(48vh, 440px);
  }

  .live :global(img) {
    object-fit: contain;
  }

  .live iframe {
    width: 100%;
    height: 100%;
    border: 0;
    background: #fff;
  }

  .live-text {
    align-self: stretch;
    width: 100%;
    padding: 12px 14px;
    overflow-y: auto;
  }

  img.loading {
    position: absolute;
    visibility: hidden;
  }

  .no-picture {
    padding: 0 12px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    text-align: center;
  }

  .tile-text {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 9px 11px 10px;
  }

  .tile-name {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 1.35;
  }

  .tile-name input {
    flex: 0 0 auto;
    margin: 0;
    accent-color: var(--accent-color);
  }

  .tile-detail {
    display: -webkit-box;
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    line-height: 1.4;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }

  .tile-model,
  .tile-links {
    color: var(--text-muted);
    font-size: var(--text-2xs);
  }

  .tile-links {
    display: flex;
    gap: 5px;
    padding: 0 11px 10px;
  }

  .tile-links button {
    padding: 0;
    border: 0;
    background: none;
    color: var(--text-secondary);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .tile-links button:hover:not(:disabled) {
    color: var(--text-strong);
  }

  .tile-links button:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .parent-files {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
  }

  .files-heading {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .files {
    display: flex;
    flex-direction: column;
    gap: 1px;
    margin: 0;
    padding: 5px;
    border-top: 1px solid var(--border-subtle);
    list-style: none;
  }

  .files li {
    min-width: 0;
  }

  .file {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    padding: 4px 6px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
  }

  .file :global(svg) {
    flex: 0 0 auto;
  }

  .file span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .file:hover {
    background: var(--bg-selected);
    color: var(--text-strong);
  }

  .file:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: -2px;
  }

  .parent-files .files {
    flex-direction: row;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
    padding: 0;
    border: 0;
  }

  .parent-files .file {
    border: 1px solid var(--border-medium);
    background: var(--bg-elevated);
    color: var(--text-strong);
  }

  .parent-files .file:hover {
    background: var(--bg-selected);
  }

  .tile-tag {
    position: absolute;
    top: 8px;
    left: 8px;
    pointer-events: none;
  }

  .tile-open {
    position: absolute;
    top: 6px;
    right: 6px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--bg-surface) 82%, transparent);
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .tile:hover .tile-open,
  .tile:focus-within .tile-open {
    opacity: 1;
  }

  .working {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0;
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
  }

  .card-foot > :global(.ui-confirm) {
    flex: 1;
  }

  .foot-group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .card-kbd {
    margin-left: 5px;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--bg-selected);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 500;
    opacity: 0.85;
  }

  .card-kbd.on-primary {
    background: color-mix(in srgb, var(--text-on-accent) 18%, transparent);
  }
</style>
