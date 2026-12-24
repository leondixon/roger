<script lang="ts">
  import { extractLinearBlockingRelations } from '../../linearRelations';
  import { linearPaneStore } from '../../stores/linearPane.svelte';
  import { statusRefStore } from '../../stores/statusRefs.svelte';
  import StatusChip from '../StatusChip.svelte';

  interface Props {
    issueKey: string | null | undefined;
    compact?: boolean;
  }

  let { issueKey, compact = false }: Props = $props();

  const key = $derived(issueKey?.trim().toUpperCase() || null);

  $effect(() => {
    if (key) return statusRefStore.watch(key);
  });

  const relations = $derived.by(() => {
    if (!key) return undefined;
    const fromStatus = statusRefStore.items[key]?.issue?.relations;
    if (fromStatus) return fromStatus;
    return linearPaneStore.issues.find((issue) => issue.identifier.trim().toUpperCase() === key)
      ?.relations;
  });

  const grouped = $derived(
    key ? extractLinearBlockingRelations(key, relations) : { blockedBy: [], blocks: [] }
  );
  const visible = $derived(
    Boolean(key && (grouped.blockedBy.length > 0 || grouped.blocks.length > 0))
  );
</script>

{#if visible}
  <section class="linear-relations-strip" class:compact aria-label="Linear dependencies">
    {#if grouped.blockedBy.length > 0}
      <div class="rel-group">
        <span class="rel-label">Blocked by</span>
        {#each grouped.blockedBy as rel (rel.identifier)}
          <span class="rel-chip" class:rel-settled={!rel.isOpen}>
            <StatusChip refId={rel.identifier} label={rel.identifier} />
          </span>
        {/each}
      </div>
    {/if}
    {#if grouped.blockedBy.length > 0 && grouped.blocks.length > 0}
      <span class="rel-divider" aria-hidden="true"></span>
    {/if}
    {#if grouped.blocks.length > 0}
      <div class="rel-group">
        <span class="rel-label">Blocks</span>
        {#each grouped.blocks as rel (rel.identifier)}
          <span class="rel-chip" class:rel-settled={!rel.isOpen}>
            <StatusChip refId={rel.identifier} label={rel.identifier} />
          </span>
        {/each}
      </div>
    {/if}
  </section>
{/if}

<style>
  .linear-relations-strip {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 12px;
    padding: 8px 22px;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-base);
    font-size: var(--text-xs);
  }

  .linear-relations-strip.compact {
    padding: 6px 16px;
    background: var(--bg-sidebar);
  }

  .rel-group {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
  }

  .rel-label {
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
  }

  .rel-divider {
    flex: 0 0 auto;
    width: 1px;
    height: 14px;
    background: var(--border-subtle);
  }

  .rel-chip {
    display: inline-flex;
    align-items: center;
  }

  .rel-chip.rel-settled {
    opacity: 0.72;
  }
</style>
