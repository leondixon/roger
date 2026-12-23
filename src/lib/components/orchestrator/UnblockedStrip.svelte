<script lang="ts">
  import { stripStatusRefs } from '../../markdownInline';
  import { formatBlockerOutcomes } from '../../threadBlocking';
  import type { OrchTask } from '../../types';
  import { Button } from '../ui';

  interface Props {
    task: OrchTask;
    /** Offers to refresh a plan that was written before the blockers ended. */
    onUpdatePlan?: () => void;
    updating?: boolean;
    disabled?: boolean;
  }

  let { task, onUpdatePlan, updating = false, disabled = false }: Props = $props();

  const blockers = $derived(task.blocked_by ?? []);
  const note = $derived(stripStatusRefs(task.block_note ?? ''));
</script>

<section
  class="unblocked-strip"
  aria-label="Unblocked"
  title={blockers.map((b) => `${b.title}: ${b.outcome}`).join('\n')}
>
  <div class="unblocked-copy selectable">
    <p><strong>Unblocked.</strong> {formatBlockerOutcomes(blockers)}</p>
    {#if note}
      <p class="unblocked-sub unblocked-note" title={note}>
        Your note goes to the agent with its next message: “{note}”
      </p>
    {/if}
    {#if onUpdatePlan}
      <p class="unblocked-sub">This plan was written before that.</p>
    {/if}
  </div>
  {#if onUpdatePlan}
    <Button size="sm" variant="secondary" loading={updating} {disabled} onclick={onUpdatePlan}>
      Update plan
    </Button>
  {/if}
</section>

<style>
  .unblocked-strip {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px 14px;
    margin: 12px 22px 0;
    padding: 10px 12px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-composer);
  }

  .unblocked-copy {
    flex: 1 1 260px;
    min-width: 0;
    color: var(--text-primary);
    font-size: var(--text-sm);
    line-height: 1.45;
  }

  .unblocked-copy p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .unblocked-copy .unblocked-sub {
    color: var(--text-secondary);
    font-size: var(--text-xs);
  }

  .unblocked-note {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
</style>
