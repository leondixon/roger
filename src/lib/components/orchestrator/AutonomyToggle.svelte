<script lang="ts">
  import { Zap } from 'lucide-svelte';
  import { Switch } from '../ui';

  interface Props {
    enabled: boolean;
    busy?: boolean;
    disabled?: boolean;
    taskTitle?: string;
    compact?: boolean;
    onToggle: (next: boolean) => void | Promise<void>;
  }

  let {
    enabled,
    busy = false,
    disabled = false,
    taskTitle,
    compact = false,
    onToggle
  }: Props = $props();

  const uid = $props.id();
  const labelId = `${uid}-autonomy-label`;
  const ariaLabel = $derived(
    taskTitle ? `Autonomous mode for ${taskTitle}` : 'Autonomous mode'
  );
  const tooltip = $derived(
    enabled
      ? 'Autonomous mode ON — plans and decisions auto-resolve with recommended defaults. Click to turn off.'
      : 'Autonomous mode OFF — pause for your review on plans and decisions. Click to turn on.'
  );
</script>

<span
  class="autonomy-toggle"
  class:enabled
  class:compact
  class:busy
  title={tooltip}
>
  <Zap size={11} class="autonomy-icon" aria-hidden="true" />
  <span id={labelId} class="auto-label">Auto</span>
  <Switch
    size="sm"
    bind:checked={
      () => enabled,
      (checked) => {
        void onToggle(checked);
      }
    }
    disabled={disabled || busy}
    labelledBy={taskTitle ? undefined : labelId}
    {ariaLabel}
  />
</span>

<style>
  .autonomy-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: 0 0 auto;
    padding: 2px 6px 2px 7px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-size: var(--text-xs);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .autonomy-toggle.compact {
    gap: 4px;
    padding: 1px 5px 1px 6px;
    font-size: var(--text-2xs);
  }

  .autonomy-toggle.enabled {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .autonomy-toggle.busy {
    opacity: 0.75;
  }

  .autonomy-toggle :global(.autonomy-icon) {
    flex: 0 0 auto;
  }

  .auto-label {
    user-select: none;
  }
</style>
