<script lang="ts">
  import { isArtifactSuppressed, resolveArtifactLink } from '../orchestratorArtifacts';
  import { orchestratorStore } from '../stores/orchestrator.svelte';
  import { artifactDisplayIcon } from './orchestrator/helpers';

  interface Props {
    target: string;
    label: string;
    threadId: string | null;
    suppressArtifactIds?: ReadonlySet<string> | readonly string[] | null;
  }

  let { target, label, threadId, suppressArtifactIds = null }: Props = $props();

  const artifact = $derived(
    resolveArtifactLink(
      target,
      orchestratorStore.artifactById,
      orchestratorStore.artifactsByTask[threadId ?? ''] ?? []
    )
  );
  const suppressed = $derived(
    Boolean(artifact && isArtifactSuppressed(artifact.id, suppressArtifactIds))
  );

  function open(e: Event) {
    e.stopPropagation();
    if (artifact) orchestratorStore.openArtifact(artifact);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    open(e);
  }
</script>

<!-- why: a real button cannot wrap across lines within a sentence, and whitespace would end up in quoted text. -->
{#if artifact && !suppressed}{@const Icon = artifactDisplayIcon(artifact)}<span role="button" tabindex="0" class="artifact-link" title={`Open ${artifact.title}`} onclick={open} {onkeydown}><Icon size={12} aria-hidden="true" />{label}</span>{:else}{label}{/if}

<style>
  .artifact-link {
    border-radius: 3px;
    color: var(--accent-text);
    font-weight: 500;
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--accent-text) 40%, transparent);
    text-underline-offset: 3px;
  }

  .artifact-link:hover {
    background: var(--accent-soft);
    text-decoration-color: var(--accent-text);
  }

  .artifact-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .artifact-link :global(svg) {
    display: inline;
    width: 0.86em;
    height: 0.86em;
    margin-right: 0.28em;
    vertical-align: -0.08em;
  }
</style>
