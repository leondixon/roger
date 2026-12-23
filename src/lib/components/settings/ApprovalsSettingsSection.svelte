<script lang="ts">
  import { tick } from 'svelte';
  import { ShieldCheck } from 'lucide-svelte';
  import { store } from '../../stores/app.svelte';
  import type { SavedApprovalRule } from '../../types';
  import Badge from '../ui/Badge.svelte';
  import Button from '../ui/Button.svelte';
  import EmptyState from '../ui/EmptyState.svelte';
  import type { SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingText from './SettingText.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
  }

  let { search, onOpen }: Props = $props();

  interface ApprovalGroup {
    projectId: string;
    projectName: string;
    rules: SavedApprovalRule[];
  }

  type RuleList = 'saved' | 'session';

  let savedListEl = $state<HTMLElement | null>(null);
  let sessionListEl = $state<HTMLElement | null>(null);

  function groupByProject(rules: SavedApprovalRule[]): ApprovalGroup[] {
    const groups = new Map<string, ApprovalGroup>();
    for (const rule of rules) {
      const liveName = store.projects.find((p) => p.id === rule.projectId)?.name;
      const group = groups.get(rule.projectId) ?? {
        projectId: rule.projectId,
        projectName: liveName || rule.projectName || rule.projectId || 'No project',
        rules: []
      };
      group.rules.push(rule);
      groups.set(rule.projectId, group);
    }
    for (const g of groups.values()) g.rules.sort((a, b) => b.createdAt.localeCompare(a.createdAt));
    return [...groups.values()].sort((a, b) => a.projectName.localeCompare(b.projectName));
  }

  const savedGroups = $derived(groupByProject(store.savedApprovals));
  const sessionRules = $derived([...store.sessionApprovals].sort((a, b) => b.createdAt.localeCompare(a.createdAt)));
  const savedEntry = $derived(search.entry('saved-approvals'));
  const sessionEntry = $derived(search.entry('session-approvals'));

  function toolKind(rule: SavedApprovalRule): string {
    const idx = rule.toolKey.indexOf(':');
    return idx > 0 ? rule.toolKey.slice(0, idx) : rule.toolKey;
  }

  function formatDate(iso: string): string {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' });
  }

  function revokeButtons(list: RuleList): HTMLElement[] {
    const el = list === 'saved' ? savedListEl : sessionListEl;
    return Array.from(el?.querySelectorAll<HTMLElement>('[data-revoke]') ?? []);
  }

  function revokeIndex(list: RuleList, trigger: EventTarget | null): number {
    return Math.max(
      0,
      revokeButtons(list).findIndex((b) => b === trigger)
    );
  }

  // The revoked row's button unmounts; keep focus inside the modal on its neighbour.
  async function focusAfterRemoval(list: RuleList, index: number) {
    await tick();
    const buttons = revokeButtons(list);
    const next = buttons[Math.min(index, buttons.length - 1)];
    (
      next ??
      document.getElementById('settings-section-heading-approvals') ??
      document.getElementById('settings-search')
    )?.focus();
  }

  function revokeRule(rule: SavedApprovalRule, list: RuleList, trigger: EventTarget | null) {
    const index = revokeIndex(list, trigger);
    store.revokeSavedApproval(rule.id);
    store.showToast(`Revoked “${rule.label}” — you’ll be asked again`);
    void focusAfterRemoval(list, index);
  }

  function revokeProject(group: ApprovalGroup, trigger: EventTarget | null) {
    const index = revokeIndex('saved', trigger);
    store.clearSavedApprovalsForProject(group.projectId);
    store.showToast(
      `Revoked ${group.rules.length} saved ${group.rules.length === 1 ? 'approval' : 'approvals'} for ${group.projectName}`
    );
    void focusAfterRemoval('saved', index);
  }
</script>

{#snippet ruleRow(rule: SavedApprovalRule, list: RuleList, scopeLabel: string)}
  <li class="rule-row">
    <div class="rule-text">
      <span class="rule-label selectable">{rule.label}</span>
      <span class="rule-meta">
        <Badge size="xs" pill mono variant="outline">{toolKind(rule)}</Badge>
        <code class="rule-key selectable" title={rule.toolKey}>{rule.toolKey}</code>
        <span aria-hidden="true">·</span>
        <span>{scopeLabel} <time datetime={rule.createdAt}>{formatDate(rule.createdAt)}</time></span>
      </span>
    </div>
    <Button
      class="quiet-danger"
      variant="secondary"
      size="sm"
      data-revoke
      aria-label={`Revoke “${rule.label}”`}
      onclick={(e) => revokeRule(rule, list, e.currentTarget)}
    >
      Revoke
    </Button>
  </li>
{/snippet}

<SettingsSection id="approvals" {search} {onOpen}>
  {#if search.show('saved-approvals')}
    <div class="setting-block">
      <SettingText
        labelId="saved-approvals-label"
        label={savedEntry.label}
        description={savedEntry.description}
        {search}
      />
      {#if savedGroups.length === 0}
        <EmptyState compact title="No saved approvals yet">
          {#snippet icon()}<ShieldCheck size={16} />{/snippet}
          <p class="empty-copy">
            Choose <strong>Always allow</strong> on a permission prompt and Roger will stop asking for that
            exact action in that project.
          </p>
        </EmptyState>
      {:else}
        <div class="approvals-saved" bind:this={savedListEl}>
          {#each savedGroups as group (group.projectId)}
            {@const headingId = `approval-group-${group.projectId}`}
            <section class="approval-group" aria-labelledby={headingId}>
              <div class="approval-group-hdr">
                <h4 id={headingId} class="approval-group-title">{group.projectName}</h4>
                <span class="approval-count">
                  {group.rules.length}
                  {group.rules.length === 1 ? 'rule' : 'rules'}
                </span>
                <Button
                  class="quiet-danger"
                  variant="ghost"
                  size="sm"
                  data-revoke
                  aria-label={`Revoke all saved approvals for ${group.projectName}`}
                  onclick={(e) => revokeProject(group, e.currentTarget)}
                >
                  Revoke all
                </Button>
              </div>
              <ul class="rule-list">
                {#each group.rules as rule (rule.id)}
                  {@render ruleRow(rule, 'saved', 'Saved')}
                {/each}
              </ul>
            </section>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  {#if search.show('session-approvals')}
    <div class="setting-block">
      <SettingText
        labelId="session-approvals-label"
        label={sessionEntry.label}
        description={sessionEntry.description}
        {search}
      />
      {#if sessionRules.length === 0}
        <p class="muted-note">
          Nothing allowed for this session. Rules you add with <strong>Allow for this session</strong>
          appear here until Roger restarts.
        </p>
      {:else}
        <ul class="rule-list approvals-session" bind:this={sessionListEl}>
          {#each sessionRules as rule (rule.id)}
            {@render ruleRow(rule, 'session', `${rule.projectName || 'No project'} · since`)}
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</SettingsSection>

<style>
  .setting-block {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .setting-block > :global(.setting-text) {
    flex: none;
  }

  .setting-block + .setting-block {
    padding-top: 14px;
    border-top: 1px solid var(--border-subtle);
  }

  .empty-copy {
    max-width: 48ch;
    margin: 0;
    font-size: 12.5px;
    line-height: 1.45;
  }

  .muted-note {
    margin: 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-muted);
  }

  .approvals-saved {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .approval-group {
    border-radius: 10px;
    background: var(--bg-surface);
    overflow: hidden;
  }

  .approval-group-hdr {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px 8px 14px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .approval-group-title {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--text-strong);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .approval-count {
    margin-right: auto;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .rule-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .approvals-session {
    border-radius: 10px;
    background: var(--bg-surface);
  }

  .rule-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 10px 9px 14px;
  }

  .rule-row + .rule-row {
    border-top: 1px solid var(--border-subtle);
  }

  .rule-row :global(.ui-btn-secondary) {
    background: var(--bg-elevated);
    border-color: var(--border-subtle);
  }

  /* Quiet until hovered: destructive intent shows on interaction, not at rest. */
  .approval-group-hdr :global(.ui-btn.quiet-danger:hover:not(:disabled)),
  .rule-row :global(.ui-btn.quiet-danger:hover:not(:disabled)) {
    background: var(--danger-soft);
    border-color: transparent;
    color: var(--danger);
  }

  .rule-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .rule-label {
    font-size: 12.5px;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rule-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .rule-key {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
  }
</style>
