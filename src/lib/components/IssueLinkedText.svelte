<script lang="ts">
  import { splitIssueKeys, splitStatusRefs } from '../linearIssueLinks';
  import { BARE_THREAD_ID_RE, stripStatusRefs } from '../markdownInline';
  import { orchestratorStore } from '../stores/orchestrator.svelte';
  import ArtifactLink from './ArtifactLink.svelte';
  import { useFileThread } from './orchestrator/fileThread';
  import StatusChip from './StatusChip.svelte';

  interface Props {
    text: string;
    /** Show what `[Name](status:ref)` points at as a live chip, not just its name. */
    status?: boolean;
    /** False inside radios and buttons, where a chip may not be a control of its own. */
    interactive?: boolean;
    threadId?: string;
    suppressArtifactIds?: ReadonlySet<string> | readonly string[] | null;
  }

  let {
    text,
    status = false,
    interactive = true,
    threadId,
    suppressArtifactIds = null
  }: Props = $props();

  const fileThread = useFileThread();

  const safeText = $derived(text ?? '');
  const chipSegments = $derived(status ? splitStatusRefs(safeText) : []);
  const linkSegments = $derived(
    status
      ? []
      : splitIssueKeys(
          stripStatusRefs(safeText).replace(
            BARE_THREAD_ID_RE,
            (id) => orchestratorStore.taskById[id]?.title ?? id
          )
        )
  );
</script>

<!-- One line: whitespace between blocks would show up inside the title. -->
{#if status}{#each chipSegments as segment, index (`${index}:${segment.ref ?? segment.artifact ?? ''}`)}{#if segment.ref}<StatusChip refId={segment.ref} label={segment.text} {interactive} />{:else if segment.artifact && interactive}<ArtifactLink target={segment.artifact} label={segment.text} threadId={threadId ?? fileThread()} {suppressArtifactIds} />{:else}{segment.text}{/if}{/each}{:else}{#each linkSegments as segment, index (index)}{#if segment.href}<a class="issue-link" href={segment.href} target="_blank" rel="noopener noreferrer" title={`Open ${segment.text} in Linear`}>{segment.text}</a>{:else}{segment.text}{/if}{/each}{/if}
