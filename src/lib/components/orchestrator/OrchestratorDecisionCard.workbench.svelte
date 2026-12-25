<script module lang="ts">
  import type { WorkbenchMeta } from '../../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'Orchestrator / Decision Card',
    category: 'orchestrator',
    description: 'Interactive plan approval and question cards backed by the live sandbox.',
    variants: ['plan', 'question'] as const,
    needs: ['orchestrator'] as const,
    width: 760
  };
</script>

<script lang="ts">
  import type { WorkbenchStoryProps } from '../../../workbench/types';
  import Button from '../ui/Button.svelte';
  import OrchestratorDecisionCard from './OrchestratorDecisionCard.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  const kind = $derived(variant === 'question' ? 'decision' : 'plan');
  const match = $derived(sandbox.decisionByKind(kind));
</script>

{#if match}
  <OrchestratorDecisionCard
    decision={match.decision}
    task={match.task}
    artifacts={match.artifacts}
    onExpandArtifact={(target) => sandbox.logAction('expandArtifact', target)}
    onOpenAllArtifacts={(taskId) => sandbox.logAction('openAllArtifacts', { taskId })}
    onFlagWrongModel={(task) => sandbox.logAction('flagWrongModel', { taskId: task.id })}
    onWideChange={(wide) => sandbox.logAction('wideChange', { wide })}
    onCompareWideChange={(wide) => sandbox.logAction('compareWideChange', { wide })}
  />
{:else}
  <div class="empty-state">
    <p class="empty-title">No pending {kind} decision in the sandbox</p>
    <p class="empty-copy">
      It may already have been answered or approved. Reset the sandbox to restore seeded data.
    </p>
    <Button variant="primary" onclick={() => void sandbox.reseed()}>Reset Sandbox</Button>
  </div>
{/if}

<style>
  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    padding: 20px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
  }

  .empty-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .empty-copy {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text-secondary);
  }
</style>
