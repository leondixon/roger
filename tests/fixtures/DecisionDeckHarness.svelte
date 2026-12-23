<script lang="ts">
  import OrchestratorDecisionCard from '../../src/lib/components/orchestrator/OrchestratorDecisionCard.svelte';
  import { orchestratorStore } from '../../src/lib/stores/orchestrator.svelte';

  // Like the Card Deck, one card instance moves on to whichever decision is pending next.
  let card = $state<ReturnType<typeof OrchestratorDecisionCard>>();
  const pending = $derived(orchestratorStore.decisions.find((d) => d.status === 'pending'));

  export function confirm() {
    return card?.confirmPrimary();
  }
</script>

{#if pending}
  <OrchestratorDecisionCard
    bind:this={card}
    decision={pending}
    task={orchestratorStore.taskById[pending.task_id] ?? null}
  />
{/if}
