<script lang="ts">
  import { ticketStatusLabel, type TicketStatus } from '../ticketStatus';
  import TicketStatusIcon from './TicketStatusIcon.svelte';

  let { status, name }: { status: TicketStatus | null; name: string } = $props();
</script>

<span
  class="ticket-status-pill"
  style:color={status ? `var(--ticket-${status})` : 'var(--text-secondary)'}
>
  <TicketStatusIcon {status} size={11} />
  <span class="tsp-label">{ticketStatusLabel(status, name)}</span>
</span>

<style>
  .ticket-status-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    box-sizing: border-box;
    min-width: 0;
    max-width: 100%;
    padding: 0 7px;
    border: 1px solid var(--border-medium);
    border-radius: 6px;
    font-size: var(--text-xs);
    font-weight: 500;
    letter-spacing: normal;
    line-height: 17px;
    text-transform: none;
    white-space: nowrap;
  }

  .tsp-label {
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
