<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLInputAttributes, 'value'> {
    value?: string;
    /** Fill the container (form grids); otherwise a fixed 240px control-column width. */
    fluid?: boolean;
    el?: HTMLInputElement | null;
  }

  let { value = $bindable(''), fluid = false, el = $bindable(null), class: className, ...rest }: Props = $props();
</script>

<input bind:this={el} bind:value class={['settings-input', { fluid }, className]} {...rest} />

<style>
  .settings-input {
    width: 240px;
    max-width: 100%;
    height: 30px;
    padding: 0 10px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    color: var(--text-primary);
    font-size: 12.5px;
    transition:
      background-color var(--dur-fast) ease,
      border-color var(--dur-fast) ease;
  }

  .settings-input::placeholder {
    color: var(--text-muted);
  }

  .settings-input:hover:not(:disabled, :focus) {
    border-color: var(--border-medium);
  }

  .settings-input:focus {
    border-color: var(--focus-ring);
  }

  .settings-input:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .settings-input.fluid {
    width: 100%;
  }

  @media (prefers-reduced-motion: reduce) {
    .settings-input {
      transition: none;
    }
  }
</style>
