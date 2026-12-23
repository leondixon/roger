<script lang="ts">
  interface Props {
    type: 'radio' | 'checkbox';
    name: string;
    title: string;
    hint?: string;
    checked: boolean;
    disabled?: boolean;
    /** Ignores clicks and arrow keys while a request is in flight, without dropping focus. */
    locked?: boolean;
    onPick: (checked: boolean) => void;
  }

  let {
    type,
    name,
    title,
    hint,
    checked,
    disabled = false,
    locked = false,
    onPick
  }: Props = $props();
</script>

<label class="opt" class:on={checked} class:disabled>
  <input
    {type}
    {name}
    {checked}
    {disabled}
    aria-disabled={locked || undefined}
    onclick={(e) => {
      if (locked) e.preventDefault();
    }}
    onchange={(e) => onPick(e.currentTarget.checked)}
  />
  <span class="opt-text">
    <strong>{title}</strong>
    {#if hint}<span class="opt-hint">{hint}</span>{/if}
  </span>
</label>

<style>
  .opt {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 12px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    cursor: pointer;
  }

  .opt.on {
    border-color: var(--accent-border);
    background: var(--accent-soft);
  }

  .opt.disabled {
    opacity: 0.5;
    cursor: default;
  }

  .opt:focus-within {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  input {
    appearance: none;
    flex: none;
    width: 14px;
    height: 14px;
    margin: 3px 0 0;
    border: 1.5px solid var(--text-muted);
    background: transparent;
    cursor: inherit;
  }

  input:focus-visible {
    outline: none;
  }

  input[type='radio'] {
    border-radius: 50%;
  }

  input[type='radio']:checked {
    border: 4.5px solid var(--accent-color);
    background: var(--text-on-accent);
  }

  input[type='checkbox'] {
    position: relative;
    border-radius: 4px;
  }

  input[type='checkbox']:checked {
    border-color: var(--accent-color);
    background: var(--accent-color);
  }

  input[type='checkbox']:checked::after {
    content: '';
    position: absolute;
    left: 3.5px;
    top: 0.5px;
    width: 4px;
    height: 8px;
    border: solid var(--text-on-accent);
    border-width: 0 1.7px 1.7px 0;
    transform: rotate(45deg);
  }

  .opt-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .opt-text strong {
    font-weight: 500;
  }

  .opt-hint {
    color: var(--text-muted);
    font-size: var(--text-sm);
  }
</style>
