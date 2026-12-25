<script lang="ts">
  import OrchestratorCardDeck from '../../src/lib/components/orchestrator/OrchestratorCardDeck.svelte';
  import { orchestratorStore } from '../../src/lib/stores/orchestrator.svelte';

  let mode = $state<null | 'loadedTextToReply' | 'sideChatToReply' | 'loadedTextToEmpty'>(null);
  let targetArtifactId = $state('oart_1');
  let targetDecisionId = $state('odec_1');

  $effect(() => {
    if (mode === 'loadedTextToReply' || mode === 'loadedTextToEmpty') {
      orchestratorStore.loadedPlanText = {
        [targetArtifactId]: '## Overview\nUpdated overview.\n\n## Design\nUpdated design.'
      };
    } else if (mode === 'sideChatToReply') {
      orchestratorStore.sideChatOpenByDecision = {
        [targetDecisionId]: true
      };
    }
  });

  $effect(() => {
    if (mode === 'loadedTextToReply' || mode === 'sideChatToReply') {
      orchestratorStore.decisions = [];
    } else if (mode === 'loadedTextToEmpty') {
      orchestratorStore.replyCards = [];
      orchestratorStore.decisions = [];
    }
  });

  export function trigger(
    nextMode: 'loadedTextToReply' | 'sideChatToReply' | 'loadedTextToEmpty',
    ids?: { artifactId?: string; decisionId?: string }
  ) {
    if (ids?.artifactId) targetArtifactId = ids.artifactId;
    if (ids?.decisionId) targetDecisionId = ids.decisionId;
    mode = nextMode;
  }

  export function reset() {
    mode = null;
  }
</script>

<OrchestratorCardDeck
  cards={orchestratorStore.deckCards}
  onExpandArtifact={() => {}}
  onOpenAllArtifacts={() => {}}
  onOpenLogs={() => {}}
/>
