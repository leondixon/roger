<script lang="ts">
  import { Check, Copy, X } from 'lucide-svelte';
  import { createCopyFeedback, type CopyState } from '../../clipboard';
  import Button from './Button.svelte';

  interface Props {
    text: string;
    ariaLabel: string;
    title?: string;
    label?: string;
  }

  let { text, ariaLabel, title = ariaLabel, label = 'Copy' }: Props = $props();

  let status = $state<CopyState>('idle');
  const feedback = createCopyFeedback((next) => (status = next));

  // A different payload (or unmount) must not inherit the previous copy's confirmation.
  $effect(() => {
    void text;
    return () => feedback.reset();
  });

  const statusLabel = $derived(
    status === 'copied' ? 'Copied' : status === 'failed' ? 'Copy failed' : null
  );
</script>

<Button
  size="xs"
  variant="ghost"
  aria-label={statusLabel ?? ariaLabel}
  title={statusLabel ?? title}
  onclick={() => void feedback.copy(text)}
>
  {#if status === 'copied'}
    <Check size={12} aria-hidden="true" />
  {:else if status === 'failed'}
    <X size={12} aria-hidden="true" />
  {:else}
    <Copy size={12} aria-hidden="true" />
  {/if}
  <span>{statusLabel ?? label}</span>
</Button>
