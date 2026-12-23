<script lang="ts">
  import { onMount } from 'svelte';
  import { KeyRound, Plug, RefreshCw } from 'lucide-svelte';
  import { api } from '../../api';
  import { slackConnectionLabel } from '../../slack';
  import { store } from '../../stores/app.svelte';
  import Button from '../ui/Button.svelte';
  import type { SectionId } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SecretInput from './SecretInput.svelte';
  import SettingRow from './SettingRow.svelte';
  import SettingsCard from './SettingsCard.svelte';
  import SettingsSection from './SettingsSection.svelte';
  import SettingText from './SettingText.svelte';
  import type { CredentialsState } from './state.svelte';
  import StatusBadge from './StatusBadge.svelte';

  interface Props {
    search: SettingsSearch;
    onOpen: (id: SectionId) => void;
    credentials: CredentialsState;
  }

  let { search, onOpen, credentials }: Props = $props();

  const LINEAR_ID = 'setting-linear-api-key';
  const SLACK_ID = 'setting-slack-user-token';
  const BOT_HINT_ID = `${SLACK_ID}-bot-hint`;

  let refreshing = $state(false);
  let installingPlaywright = $state(false);

  const linearEntry = $derived(search.entry('linear-key'));
  const slackEntry = $derived(search.entry('slack-token'));
  const statusEntry = $derived(search.entry('integration-status'));
  const slackStatus = $derived(store.externalStatus?.slack);
  const usingSavedBotToken = $derived(
    !store.settings.slack_user_token && Boolean(store.settings.slack_bot_token)
  );
  const playwrightInstalling = $derived(
    installingPlaywright || Boolean(store.externalStatus?.browser.installing)
  );

  onMount(() => {
    void store.refreshExternalStatus();
  });

  async function refresh() {
    refreshing = true;
    try {
      await store.refreshExternalStatus();
      store.showToast('Integration status refreshed', { variant: 'success' });
    } finally {
      refreshing = false;
    }
  }

  async function installPlaywright() {
    if (playwrightInstalling) return;
    installingPlaywright = true;
    try {
      const nextStatus = await api.installPlaywright();
      store.externalStatus = nextStatus;
      store.showToast('Playwright installed and ready', { variant: 'success' });
    } catch (err) {
      await store.refreshExternalStatus();
      const msg = err instanceof Error ? err.message : 'Failed to install Playwright';
      store.showToast(msg, { variant: 'error', autoFix: false });
    } finally {
      installingPlaywright = false;
    }
  }
</script>

{#snippet statusLabel(text: string)}<Plug size={12} aria-hidden="true" /> {text}{/snippet}

<SettingsSection id="integrations" {search} {onOpen}>
  {#snippet actions()}
    <Button variant="secondary" size="sm" loading={refreshing} onclick={() => void refresh()}>
      {#if !refreshing}<RefreshCw size={12} aria-hidden="true" />{/if}
      <span>{refreshing ? 'Refreshing…' : 'Refresh'}</span>
    </Button>
  {/snippet}

  {#if search.show('linear-key') || search.show('slack-token')}
    <SettingsCard
      as="form"
      aria-labelledby="credentials-title"
      onsubmit={(e: SubmitEvent) => {
        e.preventDefault();
        void credentials.save();
      }}
    >
      {#snippet icon()}<KeyRound size={14} aria-hidden="true" />{/snippet}
      {#snippet heading()}<strong id="credentials-title">API credentials</strong>{/snippet}

      <p class="card-detail">
        Stored locally in Roger settings and never exposed to agent subprocesses. Environment variables
        <code>LINEAR_API_KEY</code> and <code>SLACK_USER_TOKEN</code> also work as fallbacks.
      </p>

      <div class="setting-rows">
        {#if search.show('linear-key')}
          <SettingRow
            labelId={`${LINEAR_ID}-label`}
            forId={LINEAR_ID}
            label={linearEntry.label}
            description={linearEntry.description}
            {search}
          >
            <SecretInput
              id={LINEAR_ID}
              name="Linear API key"
              placeholder="lin_api_…"
              describedBy={`${LINEAR_ID}-label-desc`}
              bind:value={credentials.linear}
            />
          </SettingRow>
        {/if}
        {#if search.show('slack-token')}
          {#snippet botHint()}
            <p id={BOT_HINT_ID} class="card-detail">
              Your saved bot token keeps working until you add your own user token.
            </p>
          {/snippet}
          <SettingRow
            labelId={`${SLACK_ID}-label`}
            forId={SLACK_ID}
            label={slackEntry.label}
            description={slackEntry.description}
            {search}
            wrap={usingSavedBotToken}
            extra={usingSavedBotToken ? botHint : undefined}
          >
            <SecretInput
              id={SLACK_ID}
              name="Slack user token"
              placeholder="xoxp-…"
              describedBy={usingSavedBotToken
                ? `${SLACK_ID}-label-desc ${BOT_HINT_ID}`
                : `${SLACK_ID}-label-desc`}
              bind:value={credentials.slack}
            />
          </SettingRow>
        {/if}
      </div>

      {#snippet footer()}
        <Button type="submit" variant="primary" loading={credentials.saving} disabled={!credentials.dirty}>
          <span>{credentials.saving ? 'Saving…' : 'Save credentials'}</span>
        </Button>
      {/snippet}
    </SettingsCard>
  {/if}

  {#if search.show('integration-status')}
    <div class="setting-block">
      <SettingText
        labelId="integration-status-label"
        label={statusEntry.label}
        description={statusEntry.description}
        {search}
      />
      <div class="setting-rows">
        <SettingRow description="Issue search, detail lookup, comments, and updates.">
          {#snippet label()}{@render statusLabel('Linear')}{/snippet}
          {#if store.externalStatus?.linear.configured}
            <StatusBadge tone="ok" label="Configured" />
          {:else}
            <StatusBadge tone="neutral" label="Not configured" />
            <Button variant="secondary" size="sm" onclick={() => void search.focusSetting('integrations', LINEAR_ID)}>
              Connect
            </Button>
          {/if}
        </SettingRow>
        {#snippet slackError()}
          <p class="status-error selectable" role="status">{slackStatus?.error}</p>
        {/snippet}
        <SettingRow
          description="Channels and DMs, history and threads, and posting."
          wrap={Boolean(slackStatus?.error)}
          extra={slackStatus?.error ? slackError : undefined}
        >
          {#snippet label()}{@render statusLabel('Slack')}{/snippet}
          {#if slackStatus?.error}
            <StatusBadge tone="error" label="Not connected" />
          {:else if slackStatus?.account}
            <StatusBadge tone="ok" label={slackConnectionLabel(slackStatus.account, slackStatus.token_kind)} />
          {:else if slackStatus?.configured}
            <StatusBadge tone="ok" label="Configured" />
          {:else}
            <StatusBadge tone="neutral" label="Not configured" />
          {/if}
          {#if slackStatus?.error || !slackStatus?.configured}
            <Button variant="secondary" size="sm" onclick={() => void search.focusSetting('integrations', SLACK_ID)}>
              {slackStatus?.error ? 'Update token' : 'Connect'}
            </Button>
          {/if}
        </SettingRow>
        <SettingRow description="Headless page capture and screenshot gallery.">
          {#snippet label()}{@render statusLabel('Browser (Playwright)')}{/snippet}
          {#if store.externalStatus?.browser.playwright_available}
            <StatusBadge tone="ok" label="Playwright ready" />
          {:else}
            <StatusBadge tone="neutral" label="Fallback mode" />
            <Button
              variant="secondary"
              size="sm"
              loading={playwrightInstalling}
              onclick={() => void installPlaywright()}
            >
              <span>{playwrightInstalling ? 'Installing…' : 'Install Playwright'}</span>
            </Button>
          {/if}
        </SettingRow>
      </div>
    </div>
  {/if}
</SettingsSection>

<style>
  .setting-rows {
    display: flex;
    flex-direction: column;
  }

  .setting-block {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .setting-block > :global(.setting-text) {
    flex: none;
  }

  .status-error {
    margin: 0;
    font-size: 12px;
    color: var(--danger);
    overflow-wrap: anywhere;
  }
</style>
