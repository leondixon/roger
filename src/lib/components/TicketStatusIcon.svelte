<script lang="ts">
  import type { TicketStatus } from '../ticketStatus';

  let { status, size = 12 }: { status: TicketStatus | null; size?: number } = $props();
</script>

<svg
  class="ticket-status-icon"
  data-ticket-status={status ?? 'unknown'}
  viewBox="0 0 8 8"
  width={size}
  height={size}
  fill="none"
  stroke="currentColor"
  stroke-width="1"
  stroke-linecap="round"
  stroke-linejoin="round"
  style:color={status ? `var(--ticket-${status})` : 'var(--text-muted)'}
  aria-hidden="true"
>{#if status === 'triage'}<path d="M4 .9V4.4M2.4 3 4 4.6 5.6 3M.9 5V6.2A.9.9 0 0 0 1.8 7.1H6.2A.9.9 0 0 0 7.1 6.2V5" />{:else if status === 'backlog'}<path d="M2.7 1.8H5.3M1.8 4H6.2M.9 6.2H7.1" />{:else if status === 'todo'}<rect x="1.1" y="1.1" width="5.8" height="5.8" rx="1.4" />{:else if status === 'in_progress'}<path d="M2.2 1.5 6.6 4 2.2 6.5Z" fill="currentColor" stroke-width=".9" />{:else if status === 'in_review'}<path d="M.7 4Q4 .1 7.3 4 4 7.9.7 4Z" /><circle cx="4" cy="4" r="1" fill="currentColor" stroke="none" />{:else if status === 'done'}<path d="M1.1 4.3 3.1 6.3 6.9 1.9" />{:else if status === 'cancelled'}<path d="M1.6 1.6 6.4 6.4M6.4 1.6 1.6 6.4" />{:else}<circle cx="4" cy="4" r="2" fill="currentColor" stroke="none" />{/if}</svg>

<style>
  .ticket-status-icon {
    flex: none;
  }
</style>
