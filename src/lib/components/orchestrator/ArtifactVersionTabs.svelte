<script lang="ts">
  import { formatFullTimestamp } from '../../orchestratorArtifacts';
  import type { OrchArtifact } from '../../types';
  import Tabs from '../ui/Tabs.svelte';

  interface Props {
    /** Revisions of one artifact, oldest-first. */
    versions: OrchArtifact[];
    activeId: string;
    panelId: string;
    onSelect: (artifact: OrchArtifact) => void;
  }

  let { versions, activeId, panelId, onSelect }: Props = $props();

  const tabs = $derived(
    versions.map((artifact, index) => ({
      id: artifact.id,
      label: `v${index + 1}`,
      title: formatFullTimestamp(artifact.created_at)
    }))
  );

  function select(id: string) {
    const artifact = versions.find((v) => v.id === id);
    if (artifact) onSelect(artifact);
  }
</script>

{#if versions.length > 1}
  <div class="artifact-versions">
    <Tabs
      {tabs}
      active={activeId}
      onSelect={select}
      ariaLabel="Artifact versions"
      idPrefix="artifact-version"
      controlsId={panelId}
      size="xs"
      scrollable
    />
  </div>
{/if}

<style>
  .artifact-versions {
    display: flex;
    flex: 0 0 auto;
    min-width: 0;
    padding: 6px 12px;
    border-bottom: 1px solid var(--border-subtle);
  }
</style>
