<script module lang="ts">
  import type { WorkbenchMeta } from '../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'Modals / Project Modal',
    category: 'modals',
    description: 'Repo folder creation and editing modal backed by the live sandbox store.',
    variants: ['edit-seeded', 'create-new'] as const,
    needs: ['store'] as const,
    width: 680
  };
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import type { WorkbenchStoryProps } from '../../workbench/types';
  import ProjectModal from './ProjectModal.svelte';
  import Button from './ui/Button.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  let configuredVariant = $state<string | null>(null);

  function openForVariant(nextVariant: string) {
    const project = nextVariant === 'edit-seeded' ? (sandbox.project() ?? null) : null;
    sandbox.store.editingProject = project;
    sandbox.store.projectModalOpen = true;
    configuredVariant = nextVariant;
    sandbox.logAction('open', {
      variant: nextVariant,
      projectId: project?.id ?? null
    });
  }

  $effect(() => {
    const nextVariant = variant;
    untrack(() => openForVariant(nextVariant));
    return () => {
      untrack(() => {
        sandbox.store.projectModalOpen = false;
        sandbox.store.editingProject = null;
      });
    };
  });
</script>

<div class="story-shell">
  {#if sandbox.store.projectModalOpen && configuredVariant === variant}
    {#key `${variant}:${sandbox.store.editingProject?.id ?? 'new'}`}
      <ProjectModal />
    {/key}
  {:else}
    <div class="closed-state">
      <p class="closed-copy">
        {variant === 'edit-seeded' ? 'Edit Repo Folder' : 'Add Repo Folder'} modal is closed.
      </p>
      <Button variant="primary" onclick={() => openForVariant(variant)}>
        Reopen Project Modal
      </Button>
    </div>
  {/if}
</div>

<style>
  .story-shell {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 120px;
  }

  .closed-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }

  .closed-copy {
    margin: 0;
    font-size: 13px;
    color: var(--text-secondary);
  }
</style>
