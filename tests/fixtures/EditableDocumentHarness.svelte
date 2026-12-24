<script lang="ts">
  import EditableDocumentView from '../../src/lib/components/orchestrator/EditableDocumentView.svelte';
  import type { OrchArtifact } from '../../src/lib/types';

  interface Props {
    initialArtifact: OrchArtifact;
    initialContent: string;
  }

  let { initialArtifact, initialContent }: Props = $props();

  let artifact = $state<OrchArtifact | null>(null);
  let rawContent = $state<string | null>(null);

  const currentArtifact = $derived(artifact ?? initialArtifact);
  const currentContent = $derived(rawContent ?? initialContent);

  export function update(nextArtifact: OrchArtifact, nextContent: string) {
    artifact = nextArtifact;
    rawContent = nextContent;
  }
</script>

<EditableDocumentView artifact={currentArtifact} rawContent={currentContent} />
