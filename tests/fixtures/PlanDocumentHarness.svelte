<script lang="ts">
  import OrchestratorPlanDocument from '../../src/lib/components/orchestrator/OrchestratorPlanDocument.svelte';

  let doc = $state<ReturnType<typeof OrchestratorPlanDocument>>();
  let visible = $state(true);
  let decisionId = $state('odec_1');
  let revisionVersion = $state(1);
  let previousMarkdown = $state<string | null>(null);
  let currentMarkdown = $state('## Alpha\nAlpha body.\n\n## Beta\nBeta body.\n\n## Gamma\nGamma body.');
  let initialComparing = $state(false);
  let pendingStep = $state<null | { targetSectionId: string; nextMarkdown: string }>(null);

  $effect(() => {
    const step = pendingStep;
    if (!step) return;
    void doc?.scrollToSection(step.targetSectionId);
  });

  $effect(() => {
    const step = pendingStep;
    if (!step) return;
    visible = false;
    currentMarkdown = step.nextMarkdown;
  });

  export function configure(next: {
    visible?: boolean;
    decisionId?: string;
    revisionVersion?: number;
    previousMarkdown?: string | null;
    currentMarkdown?: string;
    initialComparing?: boolean;
  }) {
    pendingStep = null;
    if (next.visible !== undefined) visible = next.visible;
    if (next.decisionId !== undefined) decisionId = next.decisionId;
    if (next.revisionVersion !== undefined) revisionVersion = next.revisionVersion;
    if (next.previousMarkdown !== undefined) previousMarkdown = next.previousMarkdown;
    if (next.currentMarkdown !== undefined) currentMarkdown = next.currentMarkdown;
    if (next.initialComparing !== undefined) initialComparing = next.initialComparing;
  }

  export function triggerNullNavCommit(targetSectionId: string, nextMarkdown: string) {
    pendingStep = { targetSectionId, nextMarkdown };
  }
</script>

{#if visible}
  <OrchestratorPlanDocument
    bind:this={doc}
    {decisionId}
    {revisionVersion}
    {previousMarkdown}
    {currentMarkdown}
    {initialComparing}
    sectioned={true}
  />
{/if}
