<script lang="ts">
  import { onDestroy } from 'svelte';
  import { api } from '../../../api';
  import {
    connectErrorText,
    connectView,
    credentialNeed,
    filledValues,
    hostOf,
    isSafeAuthUrl,
    joinNames,
    keyFields,
    primaryAction,
    selectedCandidate,
    type McpSignInMethod
  } from '../../../mcpSetup';
  import { store } from '../../../stores/app.svelte';
  import { orchestratorStore } from '../../../stores/orchestrator.svelte';
  import type { McpSetup } from '../../../types';
  import { Banner, Button, Spinner } from '../../ui';
  import McpSetupFrame from './McpSetupFrame.svelte';
  import McpSetupOption from './McpSetupOption.svelte';
  import type { McpSetupRunner } from './runner.svelte';

  interface Props {
    setup: McpSetup;
    name: string;
    runner: McpSetupRunner;
    onDismiss: () => void;
    onAddAnyway: () => void;
  }

  let { setup, name, runner, onDismiss, onAddAnyway }: Props = $props();

  const uid = $props.id();
  const formId = `mcp-keys-${uid}`;

  let method = $state<McpSignInMethod>('browser');
  /** Keys live here only, until they are sent. */
  let values = $state<Record<string, string>>({});
  let authUrl = $state<string | null>(null);

  onDestroy(() => {
    values = {};
  });

  const candidate = $derived(selectedCandidate(setup));
  const host = $derived(candidate?.url ? hostOf(candidate.url) : name);
  const view = $derived(connectView(setup));
  const need = $derived(view === 'form' ? credentialNeed(setup) : null);
  const showKeys = $derived(need === 'key' || (need === 'sign_in' && method === 'key'));
  const fields = $derived(keyFields(setup));
  const failure = $derived(setup.test?.state === 'failed' ? setup.test.error : null);
  const failureText = $derived(failure ? connectErrorText(failure.kind) : null);
  const primary = $derived(primaryAction(setup, { method, values }));
  const locked = $derived(runner.busy !== null);
  const signInSite = $derived(
    candidate?.publisher?.kind === 'domain' ? candidate.publisher.name : host
  );
  const agentNames = $derived(store.agents.filter((a) => a.enabled).map((a) => a.name));

  const heading = $derived.by(() => {
    if (setup.sign_in_expired && view !== 'testing') return `Sign in to ${name} again`;
    if (view === 'contacting') return `Connecting to ${name}`;
    if (view === 'testing') return `Testing ${name}`;
    if (view === 'waiting') return `Sign in to ${name}`;
    if (failure) return `${name} didn’t connect`;
    if (need === 'sign_in') return `How should agents sign in to ${name}?`;
    if (need === 'key') {
      return fields.length === 1 ? `${name} needs an API key` : `${name} needs a few details`;
    }
    return `${name} is connected`;
  });

  const lead = $derived.by(() => {
    if (view !== 'form') return null;
    if (setup.sign_in_expired) return 'The saved sign-in stopped working.';
    if (failure) return null;
    if (setup.auth === 'sign_in') return `${host} answered and needs you to sign in.`;
    return null;
  });

  function open(url: string) {
    if (window.rogerDesktop?.openExternal) {
      void window.rogerDesktop.openExternal(url);
    } else {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  }

  function signIn() {
    void runner.run('sign_in', async () => {
      let url = '';
      await orchestratorStore.mcpAction(setup.id, async () => {
        const res = await api.connectMcpSetupOAuth(setup.id);
        url = res.auth_url;
        return res.setup;
      });
      if (!isSafeAuthUrl(url)) {
        throw new Error('Roger won’t open that sign-in page because its address isn’t secure.');
      }
      authUrl = url;
      open(url);
    });
  }

  function openAgain() {
    if (authUrl) open(authUrl);
    else signIn();
  }

  function sendValues() {
    if (locked || primary?.id !== 'values' || primary.disabled) return;
    const sent = filledValues(fields, values);
    values = {};
    void runner.run('values', () =>
      orchestratorStore.mcpAction(setup.id, () => api.connectMcpSetupValues(setup.id, sent))
    );
  }

  function retest() {
    void runner.run('test', () =>
      orchestratorStore.mcpAction(setup.id, () => api.testMcpSetup(setup.id))
    );
  }

  function back() {
    void runner.run('back', () =>
      orchestratorStore.mcpAction(setup.id, () => api.backMcpSetup(setup.id, 'address'))
    );
  }
</script>

<McpSetupFrame {setup} {runner}>
  <div>
    <h2 tabindex="-1" data-step-heading>{heading}</h2>
    {#if lead}<p class="lead">{lead}</p>{/if}
  </div>

  {#if view === 'contacting'}
    <p class="working"><Spinner /> Contacting {host}…</p>
  {:else if view === 'testing'}
    <p class="working"><Spinner /> Checking the connection and listing tools…</p>
  {:else if view === 'waiting'}
    <p class="working"><Spinner /> Waiting for you to finish in the browser</p>
    <div>
      <Button size="sm" variant="secondary" loading={runner.busy === 'sign_in'} onclick={openAgain}>
        Open again
      </Button>
    </div>
  {:else}
    {#if setup.grant.state === 'failed' && !setup.sign_in_expired}
      <Banner tone="error" noAutoFix compact>{setup.grant.message}</Banner>
    {/if}
    {#if failureText && failure}
      <Banner tone="error" noAutoFix title={failureText.title}>
        <p>{failureText.fix}</p>
        {#if failure.message}<p class="detail">{failure.message}</p>{/if}
      </Banner>
    {:else if setup.test?.state === 'passed'}
      <p class="note ok"><b>Connected.</b></p>
    {/if}

    {#if need === 'sign_in'}
      <fieldset>
        <legend class="sr-only">How to sign in</legend>
        <div class="stack">
          <McpSetupOption
            type="radio"
            name={`mcp-method-${uid}`}
            title="Sign in with your browser"
            hint={`Opens ${signInSite}. You come back here when it’s done.`}
            checked={method === 'browser'}
            {locked}
            onPick={() => (method = 'browser')}
          />
          <McpSetupOption
            type="radio"
            name={`mcp-method-${uid}`}
            title="Use an API key"
            hint={`Paste a key you created in ${name}`}
            checked={method === 'key'}
            {locked}
            onPick={() => (method = 'key')}
          />
        </div>
      </fieldset>
    {/if}

    {#if showKeys}
      <form
        id={formId}
        class="stack fields"
        onsubmit={(e) => {
          e.preventDefault();
          sendValues();
        }}
      >
        {#each fields as field (field.name)}
          <div>
            <label class="lbl" for={`${uid}-${field.name}`}>
              {field.label}{#if !field.required}<span class="optional">(optional)</span>{/if}
            </label>
            <input
              id={`${uid}-${field.name}`}
              class="field"
              type={field.secret ? 'password' : 'text'}
              autocomplete="off"
              autocapitalize="off"
              spellcheck="false"
              required={field.required}
              aria-describedby={field.description ? `${uid}-${field.name}-hint` : undefined}
              value={values[field.name] ?? ''}
              oninput={(e) => (values = { ...values, [field.name]: e.currentTarget.value })}
            />
            {#if field.description}
              <p class="hint" id={`${uid}-${field.name}-hint`}>{field.description}</p>
            {/if}
          </div>
        {/each}
        <!-- Lets Enter send the keys; the visible button sits in the footer. -->
        <button type="submit" class="sr-only" tabindex="-1" aria-hidden="true">Connect</button>
      </form>
    {/if}

    {#if need === 'sign_in' && !showKeys}
      <p class="note">
        Works for {agentNames.length ? joinNames(agentNames) : 'every agent'}. Roger keeps the
        sign-in encrypted on this Mac and adds it to each request itself, so agents and logs never
        see it.
      </p>
    {:else if showKeys}
      <p class="note">
        Roger keeps {fields.some((f) => f.secret) ? 'keys' : 'these'} encrypted on this Mac. They never
        appear in messages or logs.
      </p>
    {/if}
  {/if}

  {#snippet footer()}
    {#if setup.mode === 'edit'}
      <Button variant="ghost" loading={runner.busy === 'dismiss'} onclick={onDismiss}>Not now</Button>
    {:else}
      <Button variant="ghost" loading={runner.busy === 'back'} onclick={back}>Back</Button>
    {/if}
    <span class="foot-space"></span>
    {#if failure && (view === 'form' || view === 'result')}
      <!-- The backend only finishes new servers, so a saved one can't be saved unchecked. -->
      {#if setup.mode === 'add'}
        <Button variant="ghost" disabled={locked} onclick={onAddAnyway}>Add anyway</Button>
      {/if}
      {#if view === 'form'}
        <Button variant="secondary" loading={runner.busy === 'test'} onclick={retest}>
          Try again
        </Button>
      {/if}
    {:else if setup.test?.state === 'passed' && view === 'form'}
      <Button variant="secondary" loading={runner.busy === 'test'} onclick={retest}>
        Continue
      </Button>
    {/if}
    {#if primary?.id === 'sign_in'}
      <Button
        variant="primary"
        loading={runner.busy === 'sign_in'}
        disabled={locked && runner.busy !== 'sign_in'}
        onclick={signIn}
      >
        {primary.label}
      </Button>
    {:else if primary?.id === 'values'}
      <Button
        variant="primary"
        loading={runner.busy === 'values'}
        disabled={primary.disabled || (locked && runner.busy !== 'values')}
        onclick={sendValues}
      >
        {primary.label}
      </Button>
    {:else if primary?.id === 'test'}
      <Button
        variant="primary"
        loading={runner.busy === 'test'}
        disabled={locked && runner.busy !== 'test'}
        onclick={retest}
      >
        {primary.label}
      </Button>
    {/if}
  {/snippet}
</McpSetupFrame>

<style>
  .detail {
    margin-top: 4px;
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  .optional {
    margin-left: 4px;
    color: var(--text-muted);
    font-weight: 400;
  }

  .fields {
    gap: 10px;
  }
</style>
