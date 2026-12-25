<script lang="ts">
  import { GitBranch, Layers } from 'lucide-svelte';
  import { formatCompactTaskModelLabel, formatTaskModelLabel } from '../../models';
  import { shouldShowCardHeaderTitle } from '../../orchestratorCardDeck';
  import { assignedIssueKey, internalTicketId } from '../../orchestratorAssignments';
  import { withStandingInNote } from '../../providerLimits';
  import { requestOriginLabel } from '../../requestOrigin';
  import { store } from '../../stores/app.svelte';
  import { orchestratorStore } from '../../stores/orchestrator.svelte';
  import type {
    ApprovalRequestRecord,
    OrchTask,
    PermissionRequestEvent
  } from '../../types';
  import ApprovalCard from '../ApprovalCard.svelte';
  import IssueLinkedText from '../IssueLinkedText.svelte';
  import PermissionCard from '../PermissionCard.svelte';
  import { Button } from '../ui';
  import LinearRelationsStrip from './LinearRelationsStrip.svelte';

  interface Props {
    kind: 'permission' | 'approval';
    permission?: PermissionRequestEvent | null;
    approval?: ApprovalRequestRecord | null;
    task?: OrchTask | null;
    artifactCount?: number;
    deckIndex?: number;
    deckTotal?: number;
    onOpenAllArtifacts?: (taskId: string) => void;
  }

  let {
    kind,
    permission = null,
    approval = null,
    task = null,
    artifactCount = 0,
    deckIndex = 0,
    deckTotal = 1,
    onOpenAllArtifacts
  }: Props = $props();

  const issueKey = $derived(assignedIssueKey(task));
  const internalId = $derived(internalTicketId(task, store.projectPrefixById));
  const projectName = $derived(
    task?.project_id ? (store.projects.find((p) => p.id === task.project_id)?.name ?? null) : null
  );
  const bodyHeading = $derived(kind === 'permission' ? permission?.title : approval?.summary);
  const showHeaderTitle = $derived(shouldShowCardHeaderTitle(task?.title, bodyHeading));
  const originLabel = $derived(
    task
      ? null
      : requestOriginLabel(permission?.chat_id ?? approval?.chat_id, orchestratorStore.chat?.id)
  );
</script>

<article class="deck-card" aria-label={kind === 'permission' ? 'Permission card' : 'Approval card'}>
  <header class="card-head">
    <div class="card-head-left">
      <span
        class="kind-label"
        class:permission={kind === 'permission'}
        class:approval={kind === 'approval'}
      >
        <span class="kind-dot" aria-hidden="true"></span>
        {kind === 'permission' ? 'Permission' : 'Approval'}
      </span>
      {#if originLabel}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item">{originLabel}</span>
      {/if}
      {#if showHeaderTitle && task}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="card-thread-name" title={task.title}>{task.title}</span>
      {/if}
      {#if issueKey}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item issue-key" title={`This thread is assigned ${issueKey}`}><IssueLinkedText text={issueKey} /></span>
      {:else if internalId}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item internal-ticket-key" title="Internal ticket">{internalId}</span>
      {/if}
      {#if projectName}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item">{projectName}</span>
      {/if}
      {#if task?.branch}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span class="meta-item mono">
          <GitBranch size={11} aria-hidden="true" />
          {task.branch}
        </span>
      {/if}
      {#if task?.model}
        <span class="meta-sep" aria-hidden="true">·</span>
        <span
          class="meta-item"
          title={withStandingInNote(formatCompactTaskModelLabel(task.model, store.providerModels)?.fullLabel ?? task.model, task, store.providerModels)}
        >
          {formatTaskModelLabel(task.model, store.providerModels) || task.model}
        </span>
      {/if}
    </div>
    <span class="deck-pos">{deckIndex + 1} / {deckTotal}</span>
  </header>

  <LinearRelationsStrip issueKey={issueKey} />

  <div class="card-body">
    {#if kind === 'permission' && permission}
      <PermissionCard {permission} embedded={true} />
    {:else if kind === 'approval' && approval}
      <ApprovalCard {approval} embedded={true} />
    {/if}
  </div>

  {#if task && artifactCount > 0 && onOpenAllArtifacts}
    <footer class="card-foot">
      <Button
        size="sm"
        variant="ghost"
        title="Inspect every artifact produced by this thread"
        onclick={() => onOpenAllArtifacts?.(task.id)}
      >
        <Layers size={12} aria-hidden="true" />
        Artifacts ({artifactCount})
      </Button>
    </footer>
  {/if}
</article>

<style>
  .deck-card {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-height: calc(100vh - 230px);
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
  }

  .card-head-left {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    min-width: 0;
    font-size: var(--text-xs);
  }

  .kind-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
  }

  .kind-label.permission {
    color: var(--danger);
  }

  .kind-label.approval {
    color: var(--warning);
  }

  .kind-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }

  .meta-sep {
    color: var(--border-medium);
    user-select: none;
  }

  .card-thread-name {
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 500;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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

  .meta-item.mono {
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .deck-pos {
    flex: 0 0 auto;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .card-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 20px 22px;
  }

  .card-foot {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: 8px;
    padding: 11px 22px;
    border-top: 1px solid var(--border-subtle);
  }
</style>
