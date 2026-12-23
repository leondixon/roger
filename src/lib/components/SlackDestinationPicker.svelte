<script lang="ts">
  import { ChevronDown } from 'lucide-svelte';
  import { api } from '../api';
  import { groupSlackChannels, slackConversationName } from '../slack';
  import type { SlackChannel } from '../types';
  import { Banner, Button, Popover, SearchInput, Spinner } from './ui';

  interface Props {
    label: string;
    /** Conversation or user ID the message currently goes to. */
    selectedId: string;
    disabled?: boolean;
    onPick: (channel: SlackChannel) => void;
  }

  let { label, selectedId, disabled = false, onPick }: Props = $props();

  const uid = $props.id();
  const listId = `slack-to-list-${uid}`;

  let open = $state(false);
  let query = $state('');
  let channels = $state<SlackChannel[] | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let activeIndex = $state(0);
  let triggerEl = $state<HTMLButtonElement | null>(null);

  const groups = $derived.by(() => {
    const wanted = query.trim().replace(/^[#@]/, '').toLowerCase();
    return groupSlackChannels(
      (channels ?? []).filter((c) => c.name.toLowerCase().includes(wanted))
    );
  });
  const options = $derived(groups.flatMap((group) => group.channels));
  const activeId = $derived(options[activeIndex]?.id);

  async function load() {
    loading = true;
    error = null;
    try {
      channels = (await api.listSlackChannels()).channels ?? [];
    } catch (e) {
      error = e instanceof Error ? e.message : 'Failed to load Slack conversations';
    } finally {
      loading = false;
    }
  }

  function toggle() {
    open = !open;
    if (!open) return;
    query = '';
    activeIndex = 0;
    if (!channels && !loading) void load();
  }

  function close(restoreFocus?: boolean) {
    open = false;
    if (restoreFocus) triggerEl?.focus();
  }

  function pick(channel: SlackChannel) {
    onPick(channel);
    close(true);
  }

  function handleSearchKeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (options.length === 0) return;
      const step = e.key === 'ArrowDown' ? 1 : -1;
      activeIndex = (activeIndex + step + options.length) % options.length;
      document.getElementById(`${listId}-${activeId}`)?.scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter' && !e.isComposing) {
      e.preventDefault();
      const channel = options[activeIndex];
      if (channel) pick(channel);
    }
  }
</script>

<button
  bind:this={triggerEl}
  type="button"
  class="to-trigger"
  {disabled}
  aria-haspopup="dialog"
  aria-expanded={open}
  aria-label={`Change destination, currently ${label}`}
  onclick={toggle}
>
  <span class="to-label">{label}</span>
  <ChevronDown size={13} aria-hidden="true" />
</button>

<Popover
  {open}
  anchorEl={triggerEl}
  onClose={close}
  ariaLabel="Choose where to post"
  minWidth="280px"
  autofocus={false}
>
  <SearchInput
    bind:value={query}
    ariaLabel="Search Slack conversations"
    placeholder="Search channels and people"
    size="sm"
    autofocus
    role="combobox"
    aria-expanded="true"
    aria-controls={listId}
    aria-activedescendant={activeId ? `${listId}-${activeId}` : undefined}
    oninput={() => (activeIndex = 0)}
    onkeydown={handleSearchKeydown}
  />
  {#if loading}
    <div class="to-status"><Spinner size={12} /> Loading your conversations</div>
  {:else if error}
    <Banner tone="error" compact>{error}</Banner>
    <Button size="sm" variant="ghost" onclick={() => void load()}>Retry</Button>
  {:else if options.length === 0}
    <div class="to-status">No conversations match</div>
  {/if}
  <div class="to-list" id={listId} role="listbox" aria-label="Slack conversations">
    {#each groups as group (group.label)}
      <div role="group" aria-label={group.label}>
        <div class="to-group" aria-hidden="true">{group.label}</div>
        {#each group.channels as channel (channel.id)}
          <button
            type="button"
            id={`${listId}-${channel.id}`}
            class="to-option"
            class:active={channel.id === activeId}
            role="option"
            tabindex="-1"
            aria-selected={channel.id === selectedId || channel.user_id === selectedId}
            onclick={() => pick(channel)}
          >
            {slackConversationName(channel.name, channel.kind)}
          </button>
        {/each}
      </div>
    {/each}
  </div>
</Popover>

<style>
  .to-trigger {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: calc(100% + 6px);
    margin-left: -6px;
    padding: 3px 6px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .to-trigger:hover:not(:disabled),
  .to-trigger[aria-expanded='true'] {
    background: var(--bg-surface-hover);
  }

  .to-label {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .to-status {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .to-list {
    max-height: 260px;
    overflow-y: auto;
  }

  .to-group {
    padding: 8px 8px 3px;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-muted);
  }

  .to-option {
    display: block;
    width: 100%;
    padding: 5px 8px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .to-option[aria-selected='true'] {
    background: var(--bg-selected);
  }

  .to-option:hover,
  .to-option.active {
    background: var(--bg-surface-hover);
  }
</style>
