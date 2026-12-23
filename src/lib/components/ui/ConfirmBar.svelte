<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import Button from './Button.svelte';

  interface Props {
    message: string;
    description?: string;
    confirmLabel?: string;
    cancelLabel?: string;
    tone?: 'danger' | 'accent';
    /** Blocks every action and Escape while the confirmed action runs. */
    busy?: boolean;
    altLabel?: string;
    onAlt?: () => void;
    altBusy?: boolean;
    compact?: boolean;
    onConfirm: () => void;
    onCancel: () => void;
  }

  let {
    message,
    description,
    confirmLabel = 'Confirm',
    cancelLabel = 'Cancel',
    tone = 'danger',
    busy = false,
    altLabel,
    onAlt,
    altBusy = false,
    compact = false,
    onConfirm,
    onCancel
  }: Props = $props();

  const uid = $props.id();
  const messageId = `ui-confirm-msg-${uid}`;
  const descriptionId = `ui-confirm-desc-${uid}`;

  let cancelEl = $state<HTMLButtonElement | null>(null);

  const blocked = $derived(busy || altBusy);

  onMount(() => {
    cancelEl?.focus();
  });

  $effect(() =>
    untrack(() =>
      registerEscapeLayer(`ui-confirm-${uid}`, () => {
        if (blocked) return false;
        onCancel();
        return true;
      })
    )
  );

  function cancel() {
    if (!blocked) onCancel();
  }

  function alt() {
    if (!blocked) onAlt?.();
  }

  function confirm() {
    if (!blocked) onConfirm();
  }
</script>

<div
  class={['ui-confirm', `ui-confirm-${tone}`, { compact }]}
  role="group"
  aria-labelledby={messageId}
  aria-describedby={description ? descriptionId : undefined}
  aria-busy={blocked}
>
  <div class="ui-confirm-text">
    <p id={messageId} class="ui-confirm-message">{message}</p>
    {#if description}
      <p id={descriptionId} class="ui-confirm-description">{description}</p>
    {/if}
  </div>
  <div class="ui-confirm-actions">
    <Button
      bind:el={cancelEl}
      variant="secondary"
      size={compact ? 'xs' : 'sm'}
      aria-disabled={blocked ? true : undefined}
      onclick={cancel}
    >
      {cancelLabel}
    </Button>
    {#if altLabel}
      <Button
        variant="secondary"
        class="ui-confirm-alt"
        size={compact ? 'xs' : 'sm'}
        loading={altBusy}
        aria-disabled={busy ? true : undefined}
        onclick={alt}
      >
        {altLabel}
      </Button>
    {/if}
    <Button
      variant={tone === 'danger' ? 'danger' : 'primary'}
      size={compact ? 'xs' : 'sm'}
      loading={busy}
      aria-disabled={altBusy ? true : undefined}
      onclick={confirm}
    >
      {confirmLabel}
    </Button>
  </div>
</div>

<style>
  .ui-confirm {
    --confirm-soft: var(--danger-soft);
    --confirm-border: var(--danger-border);

    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 12px;
    min-width: 0;
    padding: 8px 10px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--confirm-soft);
    color: var(--text-primary);
  }

  .ui-confirm-accent {
    --confirm-soft: var(--accent-soft);
    --confirm-border: var(--accent-border);
  }

  .ui-confirm.compact {
    gap: 6px 8px;
    padding: 5px 6px 5px 8px;
    border-radius: var(--radius-sm);
  }

  .ui-confirm-text {
    flex: 1 1 160px;
    min-width: 0;
  }

  .ui-confirm-message {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 500;
    color: var(--text-primary);
  }

  .ui-confirm.compact .ui-confirm-message {
    font-size: var(--text-sm);
  }

  .ui-confirm-description {
    margin: 2px 0 0;
    font-size: var(--text-sm);
    color: var(--text-secondary);
  }

  .ui-confirm.compact .ui-confirm-description {
    font-size: var(--text-xs);
  }

  .ui-confirm-actions {
    display: flex;
    align-items: center;
    flex: none;
    gap: 6px;
    margin-left: auto;
  }

  .ui-confirm-actions :global(.ui-confirm-alt) {
    border-color: var(--danger-border);
    color: color-mix(in srgb, var(--danger) 75%, var(--text-primary));
  }
</style>
