<script module lang="ts">
  import type { WorkbenchMeta } from '../../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'Orchestrator / Linear Issues Pane',
    category: 'orchestrator',
    description: 'Linear issues pane populated from seeded /sandbox/linear issues.',
    variants: ['default', 'overlay'] as const,
    needs: ['orchestrator', 'linear'] as const,
    width: 520
  };
</script>

<script lang="ts">
  import type { WorkbenchStoryProps } from '../../../workbench/types';
  import LinearIssuesPane from './LinearIssuesPane.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  const nowMs = $state(Date.now());
  const emptyCardTaskIds: Readonly<Record<string, string>> = {};
</script>

<div class="pane-frame">
  <LinearIssuesPane
    open={true}
    overlay={variant === 'overlay'}
    lifted={false}
    {nowMs}
    cardTaskIds={emptyCardTaskIds}
    onOpenThread={(task, event) =>
      sandbox.logAction('openThread', { taskId: task.id, shiftKey: event.shiftKey })}
    onStart={(issue) =>
      sandbox.logAction('start', { id: issue.id, identifier: issue.identifier })}
    onOpenSettings={() => sandbox.logAction('openSettings')}
  />
</div>

<style>
  .pane-frame {
    position: relative;
    width: 100%;
    height: 620px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-canvas);
  }
</style>
