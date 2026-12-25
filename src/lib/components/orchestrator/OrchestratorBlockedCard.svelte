<script lang="ts">
  import { Play, X } from 'lucide-svelte';
  import { assignedIssueKey, internalTicketId } from '../../orchestratorAssignments';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import { isLinearBlocker, OUTCOME_LABELS } from '../../threadBlocking';
  import type { OrchTask } from '../../types';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import MessageMarkdown from '../message/MessageMarkdown.svelte';
  import StatusChip from '../StatusChip.svelte';
  import { Button } from '../ui';
  import AutonomyToggle from './AutonomyToggle.svelte';
  import LinearRelationsStrip from './LinearRelationsStrip.svelte';

  interface Props {
    task: OrchTask;
    deckIndex?: number;
    deckTotal?: number;
    modKey?: string;
  }

  let { task, deckIndex = 0, deckTotal = 1, modKey = '⌘' }: Props = $props();

  const titleId = $derived(`orch-blocked-title-${task.id}`);
  const issueKey = $derived(assignedIssueKey(task));
  const internalId = $derived(internalTicketId(task, store.projectPrefixById));
  const blockers = $derived(
    (task.blocked_by ?? [])
      .filter((b) => b.outcome !== 'removed')
      .toSorted((a, b) => Number(a.outcome !== null) - Number(b.outcome !== null))
  );
  const hasLinearBlocker = $derived(blockers.some(isLinearBlocker));
  let starting = $state(false);

  async function startAnyway() {
    if (starting) return;
    starting = true;
    try {
      await orchestratorStore.unblockTask(task.id);
    } catch (err: unknown) {
      store.showErrorToast(err instanceof Error ? err.message : 'Failed to start blocked thread');
    } finally {
      starting = false;
    }
  }
  async function handleToggleAutonomy(next: boolean) {
    try {
      await orchestratorStore.setTaskAutonomy(task.id, next ? 'full' : 'off');
    } catch (err: unknown) {
      store.showErrorToast(
        err instanceof Error ? err.message : 'Failed to update autonomous mode',
        { autoFix: false }
      );
    }
  }
</script>

<article class="deck-card blocked-card" aria-labelledby={titleId}>
  <header class="card-head">
    <div class="card-head-left">
      <span class="kind-dot" aria-hidden="true"></span>
      <span class="kind-label">Blocked</span>
      {#if issueKey}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item issue-key" title={`This thread is assigned ${issueKey}`}><IssueLinkedText text={issueKey} /></span>
      {:else if internalId}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item internal-ticket-key" title="Internal ticket">{internalId}</span>
      {/if}
    </div>
    <div class="card-head-right">
      {#if task && task.status !== 'cancelled' && !task.merged_at && !task.acknowledged_at}
        <AutonomyToggle
          enabled={task.autonomy_mode === 'full'}
          busy={orchestratorStore.isTaskAutonomyBusy(task.id)}
          taskTitle={task.title}
          onToggle={handleToggleAutonomy}
        />
      {/if}
      <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
    </div>
  </header>

  <LinearRelationsStrip issueKey={issueKey} />

  <div class="card-body">
    <h2 id={titleId} class="card-title selectable">{task.title}</h2>

    <section aria-label="What this thread will do">
      <h3>What this thread will do</h3>
      <div class="goal">
        <MessageMarkdown content={task.goal.trim() || task.title} messageId={`blocked:${task.id}`} />
      </div>
    </section>

    <section aria-label="Waiting for">
      <h3>Waiting for</h3>
      <p class="rule">
        {hasLinearBlocker
          ? 'It stays on hold until every blocker here is settled.'
          : 'It stays on hold until every thread here is dealt with.'}
      </p>
      <ul>
        {#each blockers as blocker (blocker.task_id)}
          <li>
            <StatusChip
              refId={blocker.task_id}
              label={isLinearBlocker(blocker) ? blocker.task_id : blocker.title}
            />
            <span class="need">
              {blocker.outcome
                ? `${OUTCOME_LABELS[blocker.outcome]}. Nothing left to do.`
                : isLinearBlocker(blocker)
                  ? 'Must be completed or canceled in Linear.'
                  : 'Must be merged, closed, cancelled or discarded.'}
            </span>
          </li>
        {/each}
      </ul>
    </section>

    {#if task.block_note}
      <section aria-label="Note about waiting">
        <h3>Note about waiting</h3>
        <MessageMarkdown content={task.block_note} messageId={`blocked-note:${task.id}`} />
      </section>
    {/if}
  </div>

  <footer class="card-foot">
    <Button
      size="sm"
      variant="secondary"
      disabled={starting}
      loading={starting}
      onclick={() => void startAnyway()}
    >
      <Play size={12} aria-hidden="true" />
      Start anyway
    </Button>
    <Button size="sm" variant="ghost" onclick={() => orchestratorStore.dismissBlockedCard()}>
      <X size={12} aria-hidden="true" />
      Dismiss
      <kbd class="card-kbd">{modKey}2</kbd>
    </Button>
  </footer>
</article>

<style>
  .deck-card {
    position: relative;
    z-index: 2;
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    width: 100%;
    min-height: 0;
    max-height: 100%;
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
    padding: 11px 22px;
    border-bottom: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
  }

  .card-head-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    min-width: 0;
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .meta-item {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .meta-item.issue-key {
    color: var(--text-primary);
    font-weight: 600;
  }

  .meta-item.internal-ticket-key {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-muted);
  }

  .kind-label {
    color: var(--text-secondary);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .card-head-right {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .deck-pos {
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .card-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 22px 18px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .card-body > * {
    flex: 0 0 auto;
  }

  .card-title {
    margin: 0;
    color: var(--text-strong);
    font-size: var(--text-lg);
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  h3 {
    margin: 0 0 6px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .goal {
    max-height: 30vh;
    overflow-y: auto;
  }

  .rule {
    margin: 0 0 8px;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 10px;
  }

  .need {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 22px 14px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-base);
  }

  .card-kbd {
    margin-left: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    opacity: 0.7;
  }
</style>
