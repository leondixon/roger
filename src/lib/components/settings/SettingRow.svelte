<script lang="ts">
  import type { Snippet } from 'svelte';
  import SettingText from './SettingText.svelte';
  import type { SettingsSearch } from './search.svelte';

  interface Props {
    label: string | Snippet;
    description?: string | Snippet;
    labelId?: string;
    descriptionId?: string;
    forId?: string;
    search?: SettingsSearch;
    /** Lets `extra` drop onto its own full-width line below the label and control. */
    wrap?: boolean;
    /** Stacks the control column vertically (e.g. a control plus a caption). */
    stack?: boolean;
    children?: Snippet;
    extra?: Snippet;
  }

  let {
    label,
    description,
    labelId,
    descriptionId,
    forId,
    search,
    wrap = false,
    stack = false,
    children,
    extra
  }: Props = $props();
</script>

<div class="setting-row" class:wrap>
  <SettingText {label} {description} {labelId} {descriptionId} {forId} {search} />
  <div class="setting-control" class:stack>
    {@render children?.()}
  </div>
  {#if extra}
    <div class="setting-extra">{@render extra()}</div>
  {/if}
</div>

<style>
  .setting-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 12px 0;
  }

  /* Rows only ever sit beside other rows, so this matches the old `.setting-row + .setting-row` divider. */
  .setting-row:not(:first-child) {
    border-top: 1px solid var(--border-subtle);
  }

  :global(.setting-rows) > .setting-row {
    padding: 10px 0;
  }

  .setting-row.wrap {
    flex-wrap: wrap;
  }

  .setting-control {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    max-width: 60%;
  }

  .setting-control.stack {
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
  }

  .setting-extra {
    flex-basis: 100%;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  @media (max-width: 640px) {
    .setting-row {
      flex-wrap: wrap;
    }

    .setting-control {
      max-width: 100%;
    }
  }
</style>
