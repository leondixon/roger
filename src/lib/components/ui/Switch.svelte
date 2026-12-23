<script lang="ts">
  interface Props {
    checked: boolean;
    onChange?: (checked: boolean) => void;
    id?: string;
    labelledBy?: string;
    describedBy?: string;
    ariaLabel?: string;
    disabled?: boolean;
    size?: 'sm' | 'md';
  }

  let {
    checked = $bindable(false),
    onChange,
    id,
    labelledBy,
    describedBy,
    ariaLabel,
    disabled = false,
    size = 'md'
  }: Props = $props();

  function toggle() {
    if (disabled) return;
    checked = !checked;
    onChange?.(checked);
  }
</script>

<button
  {id}
  type="button"
  role="switch"
  class={['ui-switch', `ui-switch-${size}`]}
  aria-checked={checked}
  aria-labelledby={labelledBy}
  aria-label={labelledBy ? undefined : ariaLabel}
  aria-describedby={describedBy}
  {disabled}
  onclick={toggle}
>
  <span class="ui-switch-thumb" aria-hidden="true"></span>
</button>

<style>
  .ui-switch {
    --switch-w: 32px;
    --switch-h: 18px;
    --thumb: 12px;

    position: relative;
    flex: none;
    width: var(--switch-w);
    height: var(--switch-h);
    padding: 0;
    border: none;
    border-radius: 999px;
    background: var(--bg-surface-active);
    cursor: pointer;
    transition: background-color var(--dur-fast) ease;
  }

  .ui-switch-sm {
    --switch-w: 26px;
    --switch-h: 16px;
    --thumb: 10px;
  }

  .ui-switch:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .ui-switch-thumb {
    position: absolute;
    top: 3px;
    left: 3px;
    width: var(--thumb);
    height: var(--thumb);
    border-radius: 50%;
    background: var(--text-secondary);
    transition:
      transform var(--dur-fast) var(--ease-out),
      background-color var(--dur-fast) ease;
  }

  .ui-switch[aria-checked='true'] {
    background: var(--accent-color);
  }

  .ui-switch[aria-checked='true'] .ui-switch-thumb {
    /* Track width minus both 3px insets and the thumb itself. */
    transform: translateX(calc(var(--switch-w) - var(--thumb) - 6px));
    background: var(--text-on-accent);
  }

  .ui-switch:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-switch,
    .ui-switch-thumb {
      transition: none;
    }
  }
</style>
