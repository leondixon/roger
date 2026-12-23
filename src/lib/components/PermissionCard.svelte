<script lang="ts">
  import { ShieldAlert, Check, X, Repeat, Clock } from 'lucide-svelte';
  import GitDiffView from './GitDiffView.svelte';
  import { isUnifiedDiff } from '../diff';
  import { classifyPermissionOptions, pickRuleApprovalOption } from '../permissions';
  import { store } from '../stores/app.svelte';
  import type { PermissionOption, PermissionOptionTier, PermissionRequestEvent } from '../types';

  interface Props {
    permission: PermissionRequestEvent;
    embedded?: boolean;
  }

  const PREVIEW_MAX_LINES = 6;

  let { permission, embedded = false }: Props = $props();
  let busy = $state(false);
  let showAllPreview = $state(false);

  const previewId = $derived(`perm-preview-${permission.id}`);
  const titleId = $derived(`perm-title-${permission.id}`);

  const toolCall = $derived(
    permission.tool_call_id
      ? store.getChatStream(permission.chat_id)?.toolCalls.find((tc) => tc.id === permission.tool_call_id) ?? null
      : null
  );

  function stringifyInput(val: unknown): string {
    if (val === undefined || val === null) return '';
    if (typeof val === 'string') return val;
    if (typeof val === 'object') {
      const o = val as Record<string, unknown>;
      const cmd = o.command ?? o.cmd;
      if (typeof cmd === 'string') return cmd;
      if (Array.isArray(cmd)) return cmd.map(String).join(' ');
      const path = o.file_path ?? o.path ?? o.abs_path ?? o.filePath;
      if (typeof path === 'string') return path;
    }
    try {
      return JSON.stringify(val, null, 2);
    } catch {
      return String(val);
    }
  }

  const previewText = $derived(toolCall ? stringifyInput(toolCall.input) : '');
  const previewDiff = $derived(
    toolCall?.diff && isUnifiedDiff(toolCall.diff) ? toolCall.diff : null
  );
  const previewLines = $derived(previewText ? previewText.split('\n') : []);
  const previewTruncated = $derived(previewLines.length > PREVIEW_MAX_LINES);
  const visiblePreview = $derived(
    previewTruncated && !showAllPreview
      ? previewLines.slice(0, PREVIEW_MAX_LINES).join('\n')
      : previewText
  );
  const hasPreview = $derived(Boolean(previewDiff || previewText));

  const classified = $derived(classifyPermissionOptions(permission.options));
  const firstOf = (tier: PermissionOptionTier) =>
    classified.find((c) => c.tier === tier)?.option ?? null;

  const onceOption = $derived(firstOf('once'));
  const denyOption = $derived(firstOf('deny'));
  // Session/always are Roger-side rules answered with an allow option, so they only need *some* allow.
  const canAllow = $derived(pickRuleApprovalOption(permission.options) !== null);

  // Options the canonical buttons already stand for; anything else the provider offers stays visible.
  const absorbedIds = $derived(
    new Set(
      [onceOption, firstOf('session'), firstOf('always'), denyOption]
        .filter((o): o is PermissionOption => o !== null)
        .map((o) => o.option_id)
    )
  );
  const extraOptions = $derived(
    classified.filter((c) => !absorbedIds.has(c.option.option_id))
  );

  const project = $derived.by(() => {
    const { projectId } = store.projectForChat(permission.chat_id);
    if (!projectId) return null;
    return store.projects.find((p) => p.id === projectId) ?? { id: projectId, name: projectId };
  });

  type PrimaryAction = 'once' | 'session' | null;
  const primaryAction = $derived<PrimaryAction>(onceOption ? 'once' : canAllow ? 'session' : null);

  async function respond(tier: PermissionOptionTier, option?: PermissionOption) {
    if (busy) return;
    busy = true;
    try {
      await store.respondPermissionWithTier(permission, tier, option);
    } finally {
      busy = false;
    }
  }

  async function selectExact(opt: PermissionOption) {
    if (busy) return;
    busy = true;
    try {
      await store.respondPermission(permission.id, 'selected', opt.option_id);
    } finally {
      busy = false;
    }
  }

  function allowPrimary() {
    if (primaryAction === 'once' && onceOption) void respond('once', onceOption);
    else if (primaryAction === 'session') void respond('session');
  }

  function deny() {
    void respond('deny', denyOption ?? undefined);
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing) return;
    const target = e.target as HTMLElement | null;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      deny();
      return;
    }
    // Buttons already activate on Enter natively; only map Enter on non-interactive focus.
    if (e.key === 'Enter' && primaryAction && !target?.closest('button, a, input, textarea, select')) {
      e.preventDefault();
      allowPrimary();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
  class="perm-card"
  class:embedded
  data-pending-card={permission.id}
  aria-labelledby={titleId}
  aria-describedby={hasPreview ? previewId : undefined}
  onkeydown={handleKeydown}
>
  {#if !embedded || permission.kind || permission.agent_id}
    <div class="perm-header">
      <div class="perm-title-wrap">
        {#if !embedded}
          <span class="pending-dot" aria-hidden="true"></span>
          <ShieldAlert size={15} class="perm-icon" aria-hidden="true" />
          <span class="perm-heading">Permission required</span>
        {/if}
        {#if permission.kind}
          <span class="perm-badge">{permission.kind}</span>
        {/if}
        {#if permission.agent_id}
          <span class="perm-agent">{permission.agent_id}</span>
        {/if}
      </div>
    </div>
  {/if}

  <p id={titleId} class="perm-title selectable">
    <span class="sr-only">Permission request: </span>{permission.title}
  </p>

  {#if hasPreview}
    <div id={previewId} class="perm-preview">
      {#if previewText}
        <pre class="perm-preview-code selectable" role="group" aria-label="Requested action">{visiblePreview}</pre>
        {#if previewTruncated}
          <button
            type="button"
            class="perm-preview-toggle"
            aria-expanded={showAllPreview}
            aria-controls={previewId}
            onclick={() => (showAllPreview = !showAllPreview)}
          >
            {showAllPreview ? 'Show less' : `Show all ${previewLines.length} lines`}
          </button>
        {/if}
      {/if}
      {#if previewDiff}
        <GitDiffView rawDiff={previewDiff} compact maxHeight="200px" />
      {/if}
    </div>
  {/if}

  <div
    class="perm-actions"
    role="group"
    aria-label="Permission choices"
    aria-describedby={hasPreview ? previewId : titleId}
  >
    {#if onceOption}
      <button
        type="button"
        class="btn btn-primary perm-btn"
        data-pending-primary
        aria-keyshortcuts="Enter"
        title={onceOption.name !== 'Allow once' ? `Provider option: ${onceOption.name}` : undefined}
        disabled={busy}
        onclick={() => void respond('once', onceOption)}
      >
        <Check size={13} aria-hidden="true" />
        <span>Allow once</span>
        <kbd class="perm-kbd" aria-hidden="true">⏎</kbd>
      </button>
    {/if}

    {#if canAllow}
      <button
        type="button"
        class="btn perm-btn"
        class:btn-primary={primaryAction === 'session'}
        class:btn-secondary={primaryAction !== 'session'}
        data-pending-primary={primaryAction === 'session' ? '' : undefined}
        aria-keyshortcuts={primaryAction === 'session' ? 'Enter' : undefined}
        title="Don’t ask again for this exact action until Roger restarts"
        disabled={busy}
        onclick={() => void respond('session')}
      >
        <Clock size={12} aria-hidden="true" />
        <span>Allow for this session</span>
        {#if primaryAction === 'session'}
          <kbd class="perm-kbd" aria-hidden="true">⏎</kbd>
        {/if}
      </button>

      <button
        type="button"
        class="btn btn-secondary perm-btn"
        aria-describedby={`${titleId}-always-scope`}
        disabled={busy}
        onclick={() => void respond('always')}
      >
        <Repeat size={12} aria-hidden="true" />
        <span>Always allow</span>
        <span class="perm-always-badge" aria-hidden="true">⟳ {project ? 'always' : 'session'}</span>
      </button>
    {/if}

    {#each extraOptions as { option: opt, tier } (opt.option_id)}
      <button
        type="button"
        class="btn btn-secondary perm-btn"
        class:perm-deny={tier === 'deny'}
        title="Provider option"
        disabled={busy}
        onclick={() => void selectExact(opt)}
      >
        {#if tier === 'deny'}
          <X size={13} aria-hidden="true" />
        {:else if tier === 'always'}
          <Repeat size={12} aria-hidden="true" />
        {:else}
          <Check size={13} aria-hidden="true" />
        {/if}
        <span>{opt.name}</span>
      </button>
    {/each}

    <button
      type="button"
      class="btn btn-secondary perm-btn perm-deny"
      data-pending-primary={primaryAction ? undefined : ''}
      aria-keyshortcuts="Escape"
      title={denyOption && denyOption.name !== 'Deny' ? `Provider option: ${denyOption.name}` : undefined}
      disabled={busy}
      onclick={deny}
    >
      <X size={13} aria-hidden="true" />
      <span>{denyOption ? 'Deny' : 'Cancel'}</span>
      <kbd class="perm-kbd" aria-hidden="true">⎋</kbd>
    </button>
  </div>

  {#if canAllow}
    <p id={`${titleId}-always-scope`} class="perm-scope-note">
      {#if project}
        <strong>Always allow</strong> saves this exact action for {project.name}. Revoke it anytime in
        <button type="button" class="perm-settings-link" onclick={() => store.openSettings('approvals')}
          >Settings → Approvals</button
        >.
      {:else}
        No project is set here, so <strong>Always allow</strong> only lasts for this session.
      {/if}
    </p>
  {/if}
</section>

<style>
  .perm-card {
    margin: 8px 0;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .perm-card.embedded {
    margin: 0;
    padding: 0;
    border-radius: 0;
    background: transparent;
    gap: 12px;
  }

  .perm-card.embedded .perm-title {
    font-size: 15px;
    font-weight: 500;
    color: var(--text-strong);
  }

  .perm-card.embedded .perm-preview-code {
    border-top: 1px solid var(--border-subtle);
    border-bottom: 1px solid var(--border-subtle);
    border-radius: 0;
    background: transparent;
    padding: 10px 0;
  }

  .perm-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .perm-title-wrap {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .perm-title-wrap :global(.perm-icon) {
    color: var(--warning);
    flex-shrink: 0;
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
    animation: perm-ring 1.6s var(--ease-out, cubic-bezier(0.2, 0.8, 0.2, 1)) infinite;
  }

  @keyframes perm-ring {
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

  .perm-heading {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-strong);
  }

  .perm-badge,
  .perm-agent {
    font-size: 10.5px;
    font-family: var(--font-mono);
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
  }

  .perm-title {
    margin: 0;
    font-size: 13px;
    color: var(--text-primary);
    line-height: 1.45;
    word-break: break-word;
  }

  .perm-preview {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    min-width: 0;
  }

  .perm-preview-code {
    margin: 0;
    width: 100%;
    box-sizing: border-box;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--bg-elevated);
    font-family: var(--font-mono);
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
    overflow-x: auto;
  }

  .perm-preview-toggle {
    border: none;
    background: transparent;
    padding: 2px 0;
    font: inherit;
    font-size: 11.5px;
    color: var(--accent-text);
    cursor: pointer;
  }

  .perm-preview-toggle:hover {
    text-decoration: underline;
  }

  .perm-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  /* Quiet at rest so it never competes with Allow once; destructive intent shows on hover. */
  .perm-btn.perm-deny {
    color: var(--text-secondary);
  }

  .perm-btn.perm-deny:hover:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .perm-scope-note {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.4;
    color: var(--text-muted);
  }

  .perm-scope-note strong {
    font-weight: 500;
    color: var(--text-secondary);
  }

  .perm-settings-link {
    display: inline;
    padding: 0;
    border: none;
    background: none;
    font: inherit;
    color: var(--text-secondary);
    text-decoration: underline;
    text-decoration-color: var(--border-medium);
    text-underline-offset: 2px;
    cursor: pointer;
    border-radius: 3px;
    transition:
      color var(--dur-fast, 120ms) ease,
      text-decoration-color var(--dur-fast, 120ms) ease;
  }

  .perm-settings-link:hover {
    color: var(--text-primary);
    text-decoration-color: currentColor;
  }

  .perm-settings-link:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }

  .perm-always-badge {
    font-size: 10px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--bg-surface-hover);
    color: var(--text-muted);
  }

  .perm-kbd {
    font-family: inherit;
    font-size: 11px;
    opacity: 0.7;
  }
</style>
