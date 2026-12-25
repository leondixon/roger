<script module lang="ts">
  import type { WorkbenchMeta } from '../../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'Orchestrator / Review Card',
    category: 'orchestrator',
    description: 'Review card backed by a live sandbox git worktree diff and research findings.',
    variants: ['ready-to-ship', 'research'] as const,
    needs: ['orchestrator'] as const,
    width: 760
  };
</script>

<script lang="ts">
  import type { WorkbenchStoryProps } from '../../../workbench/types';
  import Button from '../ui/Button.svelte';
  import OrchestratorReviewCard from './OrchestratorReviewCard.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  const match = $derived.by(() => {
    if (variant === 'research') {
      const task =
        sandbox.tasks().find((t) => t.status === 'completed' && t.task_class === 'research') ??
        sandbox.taskByStatus('completed');
      return task ? { task, artifacts: sandbox.artifactsFor(task.id) } : undefined;
    }
    return sandbox.reviewTask();
  });
</script>

{#if match}
  <OrchestratorReviewCard
    task={match.task}
    artifacts={match.artifacts}
    onExpandArtifact={(target) => sandbox.logAction('expandArtifact', target)}
    onOpenAllArtifacts={(taskId) => sandbox.logAction('openAllArtifacts', { taskId })}
    onOpenLogs={(taskId) => sandbox.logAction('openLogs', { taskId })}
    onFlagWrongModel={(task) => sandbox.logAction('flagWrongModel', { taskId: task.id })}
    onWideChange={(wide) => sandbox.logAction('wideChange', { wide })}
  />
{:else}
  <div class="empty-state">
    <p class="empty-title">No matching review task in the sandbox</p>
    <p class="empty-copy">
      This task may have been merged, accepted, or archived. Reset the sandbox to restore it.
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
