<script lang="ts">
  import OrchestratorCardDeck from '../../src/lib/components/orchestrator/OrchestratorCardDeck.svelte';
  import { orchestratorStore } from '../../src/lib/stores/orchestrator.svelte';
</script>

<OrchestratorCardDeck
  cards={orchestratorStore.deckCards}
  onExpandArtifact={() => {}}
  onOpenAllArtifacts={() => {}}
  onOpenLogs={() => {}}
/>
