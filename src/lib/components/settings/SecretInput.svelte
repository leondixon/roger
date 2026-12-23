<script lang="ts">
  import { Eye, EyeOff } from 'lucide-svelte';
  import IconButton from '../ui/IconButton.svelte';
  import TextInput from './TextInput.svelte';

  interface Props {
    id: string;
    value: string;
    /** Used in the show/hide button label, e.g. "Show Linear API key". */
    name: string;
    placeholder?: string;
    describedBy?: string;
    fluid?: boolean;
    oninput?: () => void;
  }

  let { id, value = $bindable(''), name, placeholder, describedBy, fluid = false, oninput }: Props = $props();

  let shown = $state(false);
</script>

<div class="secret-input">
  <TextInput
    {id}
    type={shown ? 'text' : 'password'}
    {placeholder}
    {fluid}
    autocomplete="off"
    spellcheck="false"
    aria-describedby={describedBy}
    bind:value
    {oninput}
  />
  <IconButton
    variant="surface"
    ariaLabel={shown ? `Hide ${name}` : `Show ${name}`}
    aria-pressed={shown}
    onclick={() => (shown = !shown)}
  >
    {#if shown}
      <EyeOff size={13} aria-hidden="true" />
    {:else}
      <Eye size={13} aria-hidden="true" />
    {/if}
  </IconButton>
</div>

<style>
  .secret-input {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .secret-input > :global(.settings-input) {
    flex: 1;
    min-width: 0;
  }

  .secret-input > :global(.ui-icon-btn) {
    width: 30px;
    height: 30px;
  }
</style>
