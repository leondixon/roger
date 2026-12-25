<script lang="ts">
  import type { TicketStatus } from '../ticketStatus';

  let { status, size = 13 }: { status: TicketStatus | null; size?: number } = $props();
</script>

<svg
  class="ticket-status-icon"
  data-ticket-status={status ?? 'unknown'}
  viewBox="0 0 16 16"
  width={size}
  height={size}
  fill="none"
  stroke="currentColor"
  stroke-width="1.5"
  stroke-linecap="round"
  stroke-linejoin="round"
  style:color={status ? `var(--ticket-${status})` : 'var(--text-muted)'}
  aria-hidden="true"
>{#if status === 'triage'}<circle cx="8" cy="8" r="5.5" stroke-dasharray="1.6 4.16" /><circle cx="8" cy="8" r="1.5" fill="currentColor" stroke="none" />{:else if status === 'backlog'}<circle cx="8" cy="8" r="5.5" stroke-dasharray="1.6 4.16" />{:else if status === 'todo'}<circle cx="8" cy="8" r="5.5" />{:else if status === 'in_progress'}<circle cx="8" cy="8" r="5.5" /><path d="M8 4.25A3.75 3.75 0 0 1 8 11.75Z" fill="currentColor" stroke="none" />{:else if status === 'in_review'}<circle cx="8" cy="8" r="5.5" /><path d="M8 8V4.25A3.75 3.75 0 1 1 4.25 8Z" fill="currentColor" stroke="none" />{:else if status === 'done'}<circle cx="8" cy="8" r="5.5" /><path d="M5.4 8.2 7.2 10 10.7 6.3" stroke-width="1.45" />{:else if status === 'cancelled'}<circle cx="8" cy="8" r="5.5" /><path d="M4.2 11.8 11.8 4.2" stroke-width="1.4" />{:else}<circle cx="8" cy="8" r="5.5" stroke-opacity="0.45" /><circle cx="8" cy="8" r="1.5" fill="currentColor" stroke="none" />{/if}</svg>

<style>
  .ticket-status-icon {
    flex: none;
  }
</style>
