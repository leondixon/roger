<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from '../ui/Button.svelte';
  import { sectionMeta, type SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';

  interface Props {
    id: SectionId;
    search: SettingsSearch;
    /** Leaves search and shows the full section; offered on each section while searching. */
    onOpen: (id: SectionId) => void;
    actions?: Snippet;
    children: Snippet;
  }

  let { id, search, onOpen, actions, children }: Props = $props();

  const meta = $derived(sectionMeta(id));
  const headingId = $derived(`settings-section-heading-${id}`);
</script>

<section class="settings-section" aria-labelledby={headingId}>
  <header class="section-hdr">
    <div class="section-titles">
      <h3 id={headingId} class="section-title" tabindex="-1">{meta.label}</h3>
      {#if !search.searching}
        <p class="section-desc">{meta.description}</p>
      {/if}
    </div>
    <div class="section-actions">
      {#if search.searching}
        <Button variant="ghost" size="xs" onclick={() => onOpen(id)}>Open {meta.label}</Button>
      {:else}
        {@render actions?.()}
      {/if}
    </div>
  </header>

  <div class="section-body">
    {@render children()}
  </div>
</section>

<style>
  .settings-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .section-hdr {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .section-titles {
    min-width: 0;
  }

  .section-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .section-title:focus {
    outline: none;
  }

  .section-desc {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .section-actions {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .section-body {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
</style>
