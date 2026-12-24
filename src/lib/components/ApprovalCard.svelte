<script lang="ts">
  import { ShieldCheck, Check, X, Hash, Ticket, RotateCcw } from 'lucide-svelte';
  import { tick, untrack } from 'svelte';
  import { isEditableElement } from '../clipboardPaste';
  import {
    describeSlackDmAccess,
    describeSlackPost,
    slackPingedNames,
    slackRevisionRequest
  } from '../slack';
  import { store } from '../stores/app.svelte';
  import type { ApprovalRequestRecord, SlackChannel } from '../types';
  import OrchestratorFollowupInput from './orchestrator/OrchestratorFollowupInput.svelte';
  import SlackDestinationPicker from './SlackDestinationPicker.svelte';
  import SlackMessageEditor from './SlackMessageEditor.svelte';
  import { Banner, SegmentedControl, type SegmentedOption } from './ui';

  interface Props {
    approval: ApprovalRequestRecord;
    compact?: boolean;
    embedded?: boolean;
  }

  let { approval, compact = false, embedded = false }: Props = $props();

  type SlackView = 'formatted' | 'raw';
  const SLACK_VIEWS: SegmentedOption<SlackView>[] = [
    { value: 'formatted', label: 'Formatted' },
    { value: 'raw', label: 'Raw' }
  ];

  let busy = $state(false);
  let reason = $state('');
  let rejecting = $state(false);
  let reasonInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let reasonUploading = $state(false);
  let rejectTriggerEl = $state<HTMLButtonElement | null>(null);

  // Editable copies of known payload fields
  let slackText = $state('');
  let slackView = $state<SlackView>('formatted');
  let slackDestination = $state<SlackChannel | null>(null);
  let revisionPrompt = $state('');
  let revisionInput = $state<ReturnType<typeof OrchestratorFollowupInput> | null>(null);
  let linearBody = $state('');
  let linearStatus = $state('');
  let linearPriority = $state('');
  let linearTitle = $state('');

  const original = $derived.by(() => {
    const p = approval.payload ?? {};
    return {
      text: typeof p.text === 'string' ? p.text : '',
      body: typeof p.body === 'string' ? p.body : '',
      status:
        typeof p.status === 'string' ? p.status : typeof p.state === 'string' ? p.state : '',
      priority: p.priority !== undefined && p.priority !== null ? String(p.priority) : '',
      title: typeof p.title === 'string' ? p.title : ''
    };
  });

  // pendingApprovals refreshes (WS reconnect, other approvals arriving) hand us a new object for
  // the same request; only hydrate drafts for a new id so in-progress edits survive.
  let hydratedId: string | null = null;
  $effect(() => {
    const id = approval.id;
    const next = original;
    if (id === hydratedId) return;
    hydratedId = id;
    untrack(() => {
      slackText = next.text;
      slackView = 'formatted';
      slackDestination = null;
      revisionPrompt = '';
      linearBody = next.body;
      linearStatus = next.status;
      linearPriority = next.priority;
      linearTitle = next.title;
      rejecting = false;
      reason = '';
    });
  });

  const isSlackPost = $derived(approval.action === 'slack.post');
  const isSlackDmAccess = $derived(approval.action === 'slack.dm_access');
  const slackPost = $derived(describeSlackPost(approval.payload ?? {}));

  const isLinearComment = $derived(
    approval.source === 'linear' &&
      (approval.action.includes('comment') || typeof approval.payload?.body === 'string')
  );

  const isLinearUpdate = $derived(
    approval.source === 'linear' &&
      (approval.action.includes('update') ||
        approval.payload?.status !== undefined ||
        approval.payload?.state !== undefined ||
        approval.payload?.priority !== undefined)
  );

  const slackEdited = $derived(isSlackPost && slackText !== original.text);
  const destinationEdited = $derived(isSlackPost && slackDestination !== null);
  const slackTo = $derived(
    slackDestination
      ? describeSlackPost({
          recipient: { label: slackDestination.name, kind: slackDestination.kind }
        }).to
      : slackPost.to
  );
  const pingedNames = $derived(slackPingedNames(slackText, approval.payload?.mentions));
  const bodyEdited = $derived(isLinearComment && linearBody !== original.body);
  const statusEdited = $derived(isLinearUpdate && linearStatus !== original.status);
  const priorityEdited = $derived(isLinearUpdate && linearPriority !== original.priority);
  const titleEdited = $derived(isLinearUpdate && linearTitle !== original.title);

  const editedCount = $derived(
    [slackEdited, destinationEdited, bodyEdited, statusEdited, priorityEdited, titleEdited].filter(
      Boolean
    ).length
  );
  const isEdited = $derived(editedCount > 0);
  const editHintId = $derived(`appr-edit-hint-${approval.id}`);

  function buildEditedPayload(): Record<string, any> {
    const next: Record<string, any> = { ...(approval.payload ?? {}) };
    if (isSlackPost) {
      next.text = slackText;
      if (slackDestination) {
        const { id, name, kind } = slackDestination;
        next.channel = id;
        next.thread_ts = null;
        next.recipient = { id, label: name, kind };
      }
    }
    if (isLinearComment) {
      next.body = linearBody;
    }
    if (isLinearUpdate) {
      if (linearStatus.trim() !== '') {
        if ('state' in next && !('status' in next)) {
          next.state = linearStatus.trim();
        } else {
          next.status = linearStatus.trim();
        }
      }
      if (linearPriority.trim() !== '') {
        const asNum = Number(linearPriority);
        next.priority =
          typeof approval.payload?.priority === 'number' && !Number.isNaN(asNum)
            ? asNum
            : linearPriority.trim();
      }
      if (linearTitle.trim() !== '' && 'title' in next) {
        next.title = linearTitle.trim();
      }
    }
    return next;
  }

  async function approve(withEdits: boolean) {
    if (busy) return;
    busy = true;
    try {
      await store.respondApproval(
        approval.id,
        'approve',
        withEdits ? buildEditedPayload() : undefined
      );
    } finally {
      busy = false;
    }
  }

  function pickDestination(channel: SlackChannel) {
    const original = approval.payload?.channel;
    slackDestination = channel.id === original || channel.user_id === original ? null : channel;
  }

  async function requestRevision() {
    const input = revisionInput?.getPayload();
    if (busy || !input || input.uploading || !(input.text || input.hasExtras)) return;
    busy = true;
    try {
      const sent = await store.respondApproval(
        approval.id,
        'reject',
        undefined,
        slackRevisionRequest({
          prompt: input.text,
          destination: slackDestination,
          editedText: slackEdited ? slackText : null,
          mentions: approval.payload?.mentions
        }),
        { attachments: input.attachments, asRevision: true }
      );
      if (sent) revisionInput?.clearExtras();
    } finally {
      busy = false;
    }
  }

  async function startReject() {
    rejecting = true;
    await tick();
    reasonInput?.focus();
  }

  async function cancelReject() {
    reasonInput?.clearExtras();
    rejecting = false;
    reason = '';
    await tick();
    rejectTriggerEl?.focus();
  }

  async function confirmReject() {
    const input = reasonInput?.getPayload();
    if (busy || input?.uploading) return;
    busy = true;
    try {
      const sent = await store.respondApproval(
        approval.id,
        'reject',
        undefined,
        reason.trim() || undefined,
        { attachments: input?.attachments }
      );
      if (sent) reasonInput?.clearExtras();
    } finally {
      busy = false;
    }
  }

  // Mirrors PermissionCard: Enter approves, Escape starts a reject, but never while typing in a field.
  function handleCardKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing || rejecting || approval.status !== 'pending') return;
    const target = e.target as HTMLElement | null;
    if (e.key === 'Escape') {
      if (isEditableElement(target)) return;
      e.preventDefault();
      e.stopPropagation();
      void startReject();
      return;
    }
    // Buttons already activate on Enter natively; only map Enter on non-interactive focus.
    if (e.key === 'Enter' && !isEditableElement(target) && !target?.closest('button, a, summary')) {
      e.preventDefault();
      void approve(isEdited);
    }
  }
</script>

{#snippet editedChip(fieldLabel: string, revert: () => void)}
  <span class="edited-chip">
    <span>Edited</span>
    <span aria-hidden="true">·</span>
    <button
      type="button"
      class="chip-revert"
      onclick={revert}
      disabled={busy}
      aria-label={`Revert ${fieldLabel} to the agent's original`}
    >
      <RotateCcw size={10} aria-hidden="true" />
      Revert
    </button>
  </span>
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
  class="appr-card"
  class:compact
  class:embedded
  class:pending={approval.status === 'pending'}
  data-pending-card={compact ? undefined : approval.id}
  aria-label={`Approval request: ${approval.summary}`}
  onkeydown={handleCardKeydown}
>
  <div class="appr-header">
    <div class="appr-title-wrap">
      {#if !embedded}
        {#if approval.status === 'pending'}
          <span class="pending-dot" aria-hidden="true"></span>
        {/if}
        <ShieldCheck size={15} class="appr-icon" aria-hidden="true" />
        <span class="appr-heading">Approval required</span>
      {/if}
      <span class="appr-source">
        {#if approval.source === 'slack'}
          <Hash size={11} aria-hidden="true" /> Slack
        {:else}
          <Ticket size={11} aria-hidden="true" /> Linear
        {/if}
      </span>
      <span class="appr-action">{approval.action}</span>
    </div>
    {#if isSlackPost}
      <SegmentedControl
        size="xs"
        ariaLabel="Message view"
        options={SLACK_VIEWS}
        value={slackView}
        onChange={(view) => (slackView = view)}
      />
    {/if}
  </div>

  {#if !isSlackPost}
    <p class="appr-summary selectable">{approval.summary}</p>
  {/if}

  <div class="appr-fields">
    {#if isSlackDmAccess}
      <div class="appr-slack-lines selectable">
        <p>{describeSlackDmAccess(approval.payload ?? {})}</p>
        <p>
          Allowing lets this agent read <strong>all your DMs and group DMs</strong> from now on. Other
          agents still have to ask.
        </p>
      </div>
    {/if}

    {#if isSlackPost}
      {#if slackPost.unconfirmedId && !destinationEdited}
        <Banner tone="warning" compact>
          Roger couldn't confirm who receives this. Check the ID {slackPost.unconfirmedId} before
          approving.
        </Banner>
      {/if}
      <div class="appr-composer" class:edited={slackEdited}>
        <dl class="appr-envelope selectable">
          {#if slackPost.from}
            <div class="appr-envelope-row">
              <dt>From</dt>
              <dd>{slackPost.from}</dd>
            </div>
          {/if}
          <div class="appr-envelope-row">
            <dt>To</dt>
            <dd>
              <SlackDestinationPicker
                label={slackTo}
                selectedId={slackDestination?.id ?? String(approval.payload?.channel ?? '')}
                disabled={busy}
                onPick={pickDestination}
              />
              {#if slackPost.isReply}
                <span class="appr-reply">
                  · {destinationEdited ? 'Sends as a new message' : 'Reply in thread'}
                </span>
              {/if}
            </dd>
            {#if destinationEdited}
              <dd class="appr-envelope-edited">
                {@render editedChip('destination', () => (slackDestination = null))}
              </dd>
            {/if}
          </div>
        </dl>
        <SlackMessageEditor
          bind:value={slackText}
          mentions={approval.payload?.mentions}
          disabled={busy}
          ariaLabel="Message text"
          hidden={slackView !== 'formatted'}
        />
        <textarea
          class="appr-draft"
          aria-label="Message text"
          bind:value={slackText}
          disabled={busy}
          hidden={slackView !== 'raw'}
        ></textarea>
        {#if pingedNames.length > 0 || slackEdited}
          <div class="appr-composer-foot">
            {#if pingedNames.length > 0}
              <span>Notifies {pingedNames.join(', ')}</span>
            {/if}
            {#if slackEdited}
              <span class="appr-composer-revert">
                {@render editedChip('message text', () => (slackText = original.text))}
              </span>
            {/if}
          </div>
        {/if}
      </div>
    {/if}

    {#if isLinearComment}
      {#if approval.payload?.issue_id || approval.payload?.id}
        <div class="appr-meta-line">
          <span class="meta-k">Issue:</span>
          <span class="meta-v">{approval.payload.issue_id || approval.payload.id}</span>
        </div>
      {/if}
      <div class="appr-field" class:edited={bodyEdited}>
        <div class="appr-label-row">
          <label for={`appr-linear-body-${approval.id}`}>Comment body</label>
          {#if bodyEdited}{@render editedChip('comment body', () => (linearBody = original.body))}{/if}
        </div>
        <textarea
          class="appr-draft"
          id={`appr-linear-body-${approval.id}`}
          bind:value={linearBody}
          disabled={busy}
        ></textarea>
      </div>
    {/if}

    {#if isLinearUpdate}
      {#if approval.payload?.issue_id || approval.payload?.id}
        <div class="appr-meta-line">
          <span class="meta-k">Issue:</span>
          <span class="meta-v">{approval.payload.issue_id || approval.payload.id}</span>
        </div>
      {/if}
      <div class="appr-inline-grid">
        <div class="appr-field" class:edited={statusEdited}>
          <div class="appr-label-row">
            <label for={`appr-linear-status-${approval.id}`}>Status</label>
            {#if statusEdited}{@render editedChip('status', () => (linearStatus = original.status))}{/if}
          </div>
          <select
            id={`appr-linear-status-${approval.id}`}
            bind:value={linearStatus}
            disabled={busy}
          >
            <option value="">(unchanged)</option>
            <option value="Backlog">Backlog</option>
            <option value="Todo">Todo</option>
            <option value="In Progress">In Progress</option>
            <option value="In Review">In Review</option>
            <option value="Done">Done</option>
            <option value="Canceled">Canceled</option>
            {#if linearStatus && !['Backlog', 'Todo', 'In Progress', 'In Review', 'Done', 'Canceled'].includes(linearStatus)}
              <option value={linearStatus}>{linearStatus}</option>
            {/if}
          </select>
        </div>

        <div class="appr-field" class:edited={priorityEdited}>
          <div class="appr-label-row">
            <label for={`appr-linear-priority-${approval.id}`}>Priority</label>
            {#if priorityEdited}{@render editedChip('priority', () => (linearPriority = original.priority))}{/if}
          </div>
          <select
            id={`appr-linear-priority-${approval.id}`}
            bind:value={linearPriority}
            disabled={busy}
          >
            <option value="">(unchanged)</option>
            <option value="Urgent">Urgent</option>
            <option value="High">High</option>
            <option value="Medium">Medium</option>
            <option value="Low">Low</option>
            <option value="None">None</option>
            {#if linearPriority && !['Urgent', 'High', 'Medium', 'Low', 'None'].includes(linearPriority)}
              <option value={linearPriority}>{linearPriority}</option>
            {/if}
          </select>
        </div>
      </div>

      {#if approval.payload?.title !== undefined}
        <div class="appr-field" class:edited={titleEdited}>
          <div class="appr-label-row">
            <label for={`appr-linear-title-${approval.id}`}>Title</label>
            {#if titleEdited}{@render editedChip('title', () => (linearTitle = original.title))}{/if}
          </div>
          <input
            id={`appr-linear-title-${approval.id}`}
            type="text"
            bind:value={linearTitle}
            disabled={busy}
          />
        </div>
      {/if}
    {/if}

    {#if rejecting}
      <div class="appr-field">
        <span class="appr-reason-label" aria-hidden="true">Rejection reason (optional)</span>
        <OrchestratorFollowupInput
          bind:this={reasonInput}
          id={`appr-reason-${approval.id}`}
          draftKey={`approval-reject:${approval.id}`}
          bind:value={reason}
          variant="note"
          ariaLabel="Rejection reason (optional)"
          placeholder="Tell the agent why… (⏎ confirm · Esc cancel)"
          disabled={busy}
          {busy}
          showSend={false}
          submitOn="enter"
          onSubmit={() => void confirmReject()}
          onEscape={() => void cancelReject()}
          onExtrasChange={(info) => (reasonUploading = info.uploading)}
        />
      </div>
    {/if}
  </div>

  {#if isSlackPost && approval.status === 'pending' && !rejecting}
    <OrchestratorFollowupInput
      bind:this={revisionInput}
      id={`appr-revise-${approval.id}`}
      draftKey={`approval-revise:${approval.id}`}
      bind:value={revisionPrompt}
      variant="note"
      ariaLabel="Changes you want to this message"
      placeholder="Ask for changes to this message… (optional)"
      disabled={busy}
      {busy}
      sendLabel="Ask for changes"
      onSubmit={() => void requestRevision()}
    />
  {/if}

  <div class="appr-actions" role="group" aria-label="Approval actions">
    {#if rejecting}
      <button
        type="button"
        class="btn btn-danger"
        disabled={busy || reasonUploading}
        onclick={() => void confirmReject()}
      >
        <X size={13} aria-hidden="true" />
        <span>Confirm reject</span>
      </button>
      <button
        type="button"
        class="btn btn-ghost"
        disabled={busy}
        onclick={() => void cancelReject()}
      >
        Cancel
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-primary appr-btn"
        data-pending-primary
        disabled={busy}
        aria-describedby={editHintId}
        aria-keyshortcuts="Enter"
        onclick={() => void approve(isEdited)}
      >
        <Check size={13} aria-hidden="true" />
        <span>
          {isSlackDmAccess ? 'Allow for this agent' : isEdited ? 'Approve edited · once' : 'Approve once'}
        </span>
        <kbd class="appr-kbd" aria-hidden="true">⏎</kbd>
      </button>

      <button
        bind:this={rejectTriggerEl}
        type="button"
        class="btn btn-secondary appr-btn appr-reject-trigger"
        disabled={busy}
        aria-keyshortcuts="Escape"
        onclick={() => void startReject()}
      >
        <X size={13} aria-hidden="true" />
        <span>Reject</span>
        <kbd class="appr-kbd" aria-hidden="true">⎋</kbd>
      </button>
    {/if}
    <span id={editHintId} class="appr-edit-hint" aria-live="polite">
      {#if isEdited}
        {editedCount} {editedCount === 1 ? 'field' : 'fields'} edited — your changes will be sent
      {:else if !rejecting}
        {isSlackDmAccess
          ? 'Remembered for this agent.'
          : 'Runs this one action. Nothing is saved for next time.'}
      {/if}
    </span>
  </div>

  <details class="appr-raw">
    <summary>Payload JSON</summary>
    <pre class="selectable">{JSON.stringify(approval.payload ?? {}, null, 2)}</pre>
  </details>
</section>

<style>
  .appr-card {
    margin: 8px 0;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .appr-card.compact {
    margin: 0;
    padding: 10px 12px;
    gap: 8px;
  }

  .appr-card.embedded,
  .appr-card.embedded.pending {
    margin: 0;
    padding: 0;
    border-radius: 0;
    background: transparent;
    gap: 12px;
  }

  .appr-card.embedded .appr-summary {
    font-size: 15px;
    font-weight: 500;
    color: var(--text-strong);
  }

  .appr-card.embedded .appr-raw pre {
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    border-radius: 0;
    background: transparent;
    padding: 8px 0;
  }

  .appr-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .appr-title-wrap {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .appr-header :global(.ui-segmented) {
    flex-shrink: 0;
  }

  .appr-title-wrap :global(.appr-icon) {
    color: var(--text-secondary);
    flex-shrink: 0;
  }

  .appr-card.pending .appr-title-wrap :global(.appr-icon) {
    color: var(--warning);
  }

  .appr-heading {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .appr-source {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 11px;
    font-weight: 500;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
  }

  .appr-action {
    font-size: 10.5px;
    font-family: var(--font-mono);
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
  }

  .appr-summary {
    margin: 0;
    font-size: 13px;
    color: var(--text-primary);
    line-height: 1.45;
  }

  .appr-fields {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .appr-slack-lines {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .appr-slack-lines p {
    margin: 0;
  }

  .appr-composer {
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
  }

  .appr-composer.edited {
    background: color-mix(in srgb, var(--accent-soft) 50%, var(--bg-elevated));
  }

  .appr-envelope {
    margin: 0;
    padding: 0 14px;
    font-size: var(--text-base);
  }

  .appr-envelope-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 34px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .appr-envelope dt {
    flex: 0 0 36px;
    color: var(--text-muted);
  }

  .appr-envelope dd {
    margin: 0;
    min-width: 0;
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .appr-envelope .appr-envelope-edited {
    margin-left: auto;
    flex-shrink: 0;
  }

  .appr-reply {
    color: var(--text-muted);
  }

  .appr-composer-foot {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 14px;
    border-top: 1px solid var(--border-subtle);
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .appr-composer-revert {
    margin-left: auto;
  }

  .appr-meta-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11.5px;
  }

  .meta-k {
    color: var(--text-muted);
  }

  .meta-v {
    font-family: var(--font-mono);
    color: var(--text-primary);
    background: var(--bg-surface-hover);
    padding: 1px 6px;
    border-radius: 5px;
  }

  .appr-inline-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .appr-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .appr-field label,
  .appr-reason-label {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text-secondary);
  }

  .appr-field input,
  .appr-field textarea,
  .appr-field select {
    width: 100%;
    padding: 6px 9px;
    border-radius: 7px;
    background: var(--bg-elevated);
    border: none;
    color: var(--text-primary);
    font-size: 12.5px;
    font-family: inherit;
    resize: vertical;
  }

  /* Grows with the draft. The cap leaves room for the deck chrome so Approve stays on screen. */
  .appr-field textarea.appr-draft,
  .appr-composer textarea.appr-draft,
  .appr-composer :global(.smk-editor) {
    min-height: 180px;
    max-height: clamp(180px, 100vh - 500px, 60vh);
  }

  .appr-field textarea.appr-draft,
  .appr-composer textarea.appr-draft {
    field-sizing: content;
    width: 100%;
    padding: 12px 14px;
    font-size: var(--text-md);
    line-height: 1.55;
    resize: vertical;
  }

  .appr-composer textarea.appr-draft {
    display: block;
    border: none;
    background: transparent;
    color: var(--text-primary);
    font-family: inherit;
  }

  .appr-composer textarea.appr-draft:focus-visible {
    outline-offset: -2px;
  }

  .appr-composer textarea.appr-draft[hidden] {
    display: none;
  }

  .appr-composer textarea.appr-draft,
  .appr-composer :global(.smk-editor) {
    border-radius: 0 0 var(--radius-lg) var(--radius-lg);
  }

  .appr-card.compact textarea.appr-draft,
  .appr-card.compact :global(.smk-editor) {
    min-height: 64px;
    max-height: 140px;
  }

  .appr-raw {
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .appr-raw summary {
    cursor: pointer;
    user-select: none;
  }

  .appr-raw pre {
    margin: 6px 0 0;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--bg-elevated);
    font-family: var(--font-mono);
    font-size: 11px;
    overflow-x: auto;
    max-height: 160px;
    color: var(--text-primary);
  }

  .appr-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  /* Quiet at rest so it never competes with Approve once; destructive intent shows on hover. */
  .appr-reject-trigger {
    color: var(--text-secondary);
  }

  .appr-reject-trigger:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .appr-kbd {
    font-family: inherit;
    font-size: 11px;
    opacity: 0.7;
  }

  .appr-edit-hint {
    font-size: 11px;
    color: var(--text-muted);
  }

  .appr-label-row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 18px;
  }

  .appr-field.edited textarea,
  .appr-field.edited input,
  .appr-field.edited select {
    background: color-mix(in srgb, var(--accent-soft) 50%, var(--bg-elevated));
  }

  .edited-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 0 2px 0 7px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 18px;
  }

  .chip-revert {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 0 6px;
    border: none;
    border-radius: 999px;
    background: transparent;
    color: inherit;
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .chip-revert:hover:not(:disabled) {
    background: var(--bg-surface-hover);
  }

  .appr-card.pending {
    background: var(--bg-surface);
  }

  /* Ring pulse runs on a composited ::after (transform + opacity) instead of repainting box-shadow. */
  .pending-dot {
    position: relative;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--warning);
    flex-shrink: 0;
  }

  .pending-dot::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: 50%;
    background: var(--warning);
    opacity: 0;
    will-change: transform, opacity;
    animation: appr-ring 1.6s var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1)) infinite;
  }

  @keyframes appr-ring {
    0% {
      transform: scale(1);
      opacity: 0.55;
    }
    100% {
      transform: scale(2.3);
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .pending-dot::after {
      animation: none;
    }
  }
</style>
