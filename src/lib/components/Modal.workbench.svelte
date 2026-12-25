<script module lang="ts">
  import type { WorkbenchMeta } from '../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'UI / Modal',
    category: 'ui',
    description: 'Accessible modal shell with focus trap, dirty discard guard, and top anchoring.',
    variants: ['default', 'dirty', 'top-anchored'] as const,
    needs: [] as const,
    width: 720
  };
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import type { WorkbenchStoryProps } from '../../workbench/types';
  import Modal from './Modal.svelte';
  import Button from './ui/Button.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  let open = $state(true);
  let modalRef = $state<ReturnType<typeof Modal> | null>(null);
  let searchQuery = $state('');

  const isDirty = $derived(variant === 'dirty');
  const isTopAnchored = $derived(variant === 'top-anchored');
  const modalTitle = $derived(
    variant === 'dirty'
      ? 'Edit Thread Notes'
      : variant === 'top-anchored'
        ? 'Quick Jump'
        : 'Confirm Action'
  );
  const modalSubtitle = $derived(
    variant === 'dirty'
      ? 'Press Escape, click the backdrop, or press Cancel to test the discard confirmation bar.'
      : variant === 'top-anchored'
        ? 'Anchored near the top of the viewport so content growth does not jump.'
        : 'Standard centered dialog with header, scrollable body, and footer actions.'
  );

  $effect(() => {
    void variant;
    untrack(() => {
      open = true;
    });
  });

  function handleOpen() {
    open = true;
    sandbox.logAction('open', { variant });
  }

  function handleClose() {
    open = false;
    sandbox.logAction('close', { variant });
  }

  function handleClosed() {
    sandbox.logAction('closed', { variant });
  }

  function handleConfirm() {
    sandbox.logAction('confirm', { variant, query: isTopAnchored ? searchQuery : undefined });
    open = false;
  }
</script>

<div class="story-shell">
  <Button variant="secondary" onclick={handleOpen}>
    {open ? 'Modal is open' : 'Reopen Modal'}
  </Button>

  <Modal
    bind:this={modalRef}
    {open}
    onClose={handleClose}
    onClosed={handleClosed}
    title={modalTitle}
    subtitle={modalSubtitle}
    dirty={isDirty}
    topAnchored={isTopAnchored}
  >
    {#if isTopAnchored}
      <div class="field">
        <label for="wb-modal-search">Filter items</label>
        <input
          id="wb-modal-search"
          type="search"
          bind:value={searchQuery}
          placeholder="Search tasks, files, or issues…"
        />
      </div>
      <p class="body-copy">
        Typing here keeps the card top edge steady while results resize below it.
      </p>
    {:else if isDirty}
      <p class="body-copy">
        This dialog starts with <strong>dirty={'{true}'}</strong>. Closing it asks for
        confirmation before discarding unsaved edits.
      </p>
    {:else}
      <p class="body-copy">
        Use Tab to cycle through focusable elements inside the dialog, or press Escape to dismiss.
      </p>
    {/if}

    {#snippet footer()}
      <Button variant="secondary" onclick={() => modalRef?.requestClose()}>Cancel</Button>
      <Button variant="primary" onclick={handleConfirm}>
        {isDirty ? 'Save changes' : isTopAnchored ? 'Open result' : 'Continue'}
      </Button>
    {/snippet}
  </Modal>
</div>

<style>
  .story-shell {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 120px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 12px;
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .field input {
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    color: var(--text-primary);
    font-size: 13.5px;
  }

  .body-copy {
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-secondary);
  }
</style>
