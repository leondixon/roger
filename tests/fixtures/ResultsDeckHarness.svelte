<script lang="ts">
  import OrchestratorCardDeck from '../../src/lib/components/orchestrator/OrchestratorCardDeck.svelte';
  import {
    orchestratorStore,
    type OrchestratorInspectorTarget
  } from '../../src/lib/stores/orchestrator.svelte';

  let {
    onExpandArtifact = () => {}
  }: { onExpandArtifact?: (target: OrchestratorInspectorTarget) => void } = $props();
</script>

<OrchestratorCardDeck
  cards={orchestratorStore.deckCards}
  {onExpandArtifact}
  onOpenAllArtifacts={() => {}}
  onOpenLogs={() => {}}
/>
