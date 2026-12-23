<script lang="ts">
  import { AlertCircle, CheckCircle2 } from 'lucide-svelte';
  import Badge from '../ui/Badge.svelte';
  import type { BadgeTone } from '../ui/types';
  import type { StatusTone } from './model';

  interface Props {
    tone: StatusTone;
    label: string;
  }

  let { tone, label }: Props = $props();

  // Neutral by default; colour is reserved for live connected / error states.
  const BADGE_TONE: Record<StatusTone, BadgeTone> = {
    ok: 'success',
    neutral: 'neutral',
    warn: 'warning',
    error: 'danger'
  };
</script>

<Badge tone={BADGE_TONE[tone]} pill dot={tone === 'neutral' || tone === 'warn'}>
  {#if tone === 'ok'}
    <CheckCircle2 size={11} aria-hidden="true" />
  {:else if tone === 'error'}
    <AlertCircle size={11} aria-hidden="true" />
  {/if}
  {label}
</Badge>
