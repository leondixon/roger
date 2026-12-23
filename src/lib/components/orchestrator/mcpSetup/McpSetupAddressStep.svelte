<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { api, ApiError } from '../../../api';
  import {
    builtinNote,
    hostOf,
    pinnedVersion,
    primaryAction,
    publisherLine,
    selectedCandidate,
    splitCommand,
    splitTarget
  } from '../../../mcpSetup';
  import { orchestratorStore } from '../../../stores/orchestrator.svelte';
  import type { McpAddressOption, McpSetup, McpSetupCandidate } from '../../../types';
  import { Banner, Button } from '../../ui';
  import McpSetupFrame from './McpSetupFrame.svelte';
  import McpSetupOption from './McpSetupOption.svelte';
  import { errorMessage, type McpSetupRunner } from './runner.svelte';

  interface Props {
    setup: McpSetup;
    name: string;
    runner: McpSetupRunner;
    onDismiss: () => void;
  }

  let { setup, name, runner, onDismiss }: Props = $props();

  const uid = $props.id();
  const inputId = `mcp-custom-${uid}`;
  const formId = `mcp-custom-form-${uid}`;

  // "Change address" on a saved server starts in the input, prefilled.
  const changingSaved = untrack(
    () => setup.mode === 'edit' && selectedCandidate(setup)?.source === 'saved'
  );
  let customOpen = $state(changingSaved);
  let customText = $state(changingSaved ? untrack(() => selectedCandidate(setup)?.target ?? '') : '');
  let showOthers = $state(false);
  let pendingOption = $state<string | null>(null);
  let inputEl = $state<HTMLInputElement | null>(null);
  let anotherEl = $state<HTMLButtonElement | null>(null);

  const candidate = $derived(selectedCandidate(setup));
  const isCommand = $derived(candidate?.transport === 'stdio');
  const noun = $derived(isCommand ? 'command' : 'address');
  const showCustom = $derived(customOpen || setup.candidates.length === 0);
  const others = $derived(setup.candidates.filter((c) => c.id !== setup.selected));
  const flagged = $derived(others.filter((c) => c.different_publisher));
  const othersVisible = $derived(others.length > 0 && (showOthers || !candidate));
  const officialDomain = $derived(
    candidate?.publisher?.kind === 'domain' && !candidate.different_publisher
      ? candidate.publisher.name
      : null
  );
  const unofficial = $derived(officialDomain ? `on ${officialDomain}` : `published by ${name}`);
  const currentOption = $derived(candidate?.options.find((o) => o.url === candidate.url)?.id);
  const writeAccess = $derived(
    Boolean(candidate && (candidate.options.length === 0 || currentOption === 'full'))
  );
  const note = $derived(builtinNote(setup.builtin, name));
  const publisher = $derived(candidate ? publisherLine(candidate) : null);
  const version = $derived(
    candidate && candidate.transport === 'stdio' ? pinnedVersion(candidate.args) : null
  );
  const primary = $derived(
    primaryAction(setup, { customText: showCustom ? customText : null })
  );
  const locked = $derived(runner.busy !== null);

  const heading = $derived.by(() => {
    if (setup.candidates.length === 0) return `I couldn't find a ${name} server`;
    if (showCustom) return changingSaved ? `Change the ${noun}` : `Use another ${noun}`;
    if (!candidate) return `Which ${name} server do you want?`;
    if (isCommand) return 'Allow this command to run on your Mac?';
    return `Is this the ${name} server you want?`;
  });

  const lead = $derived.by(() => {
    if (showCustom) return 'Enter its https address, or the command that starts it.';
    if (!candidate) return 'Choose one to see exactly where it goes.';
    if (isCommand) {
      return `${name} runs as a program here, with the same access to your files as you.`;
    }
    return 'Roger will connect to this address once you allow it.';
  });

  function optionText(option: McpAddressOption): { title: string; hint: string } {
    if (option.id === 'read_only') {
      return { title: 'Read only', hint: `Uses the read-only address ${name} publishes` };
    }
    const path = splitTarget(option.url).after || '/';
    return {
      title: 'Read and write',
      hint: `Changes the address to ${path}. Agents can also create and change things in ${name}`
    };
  }

  function otherTitle(other: McpSetupCandidate): string {
    return other.transport === 'stdio' ? other.target : hostOf(other.target);
  }

  function otherHint(other: McpSetupCandidate): string {
    const line = publisherLine(other);
    return line.name ? `${line.lead} ${line.name}.` : line.lead;
  }

  function select(candidateId: string, optionId?: string) {
    pendingOption = optionId ?? null;
    void runner
      .run('select', () =>
        orchestratorStore.mcpAction(setup.id, () =>
          api.selectMcpSetupCandidate(setup.id, {
            candidate_id: candidateId,
            ...(optionId ? { option_id: optionId } : {})
          })
        )
      )
      .then(() => {
        pendingOption = null;
        showOthers = false;
      });
  }

  async function openCustom() {
    customText = isCommand ? (candidate?.target ?? '') : '';
    customOpen = true;
    await tick();
    inputEl?.focus();
  }

  async function closeCustom() {
    customOpen = false;
    runner.error = null;
    await tick();
    anotherEl?.focus();
  }

  function useCustom() {
    const text = customText.trim();
    if (!text) return;
    void runner.run('custom', async () => {
      await orchestratorStore.mcpAction(setup.id, () =>
        api.setMcpSetupCustom(
          setup.id,
          /^https?:\/\//i.test(text) ? { url: text } : { command_line: text }
        )
      );
      customOpen = false;
    });
  }

  function allow(shown: string) {
    void runner.run(
      'allow',
      () => orchestratorStore.mcpAction(setup.id, () => api.approveMcpSetup(setup.id, shown)),
      (e) => {
        if (!(e instanceof ApiError) || e.status !== 409) return errorMessage(e);
        void orchestratorStore.loadMcpSetups();
        return `The ${noun} changed. Check it again.`;
      }
    );
  }
</script>

<McpSetupFrame {setup} {runner}>
  <div>
    <h2 tabindex="-1" data-step-heading>{heading}</h2>
    <p class="lead">{lead}</p>
  </div>

  {#if setup.lookup_error}
    <Banner tone="warning" noAutoFix compact>{setup.lookup_error}</Banner>
  {/if}

  {#if showCustom}
    <form
      id={formId}
      onsubmit={(e) => {
        e.preventDefault();
        useCustom();
      }}
    >
      <label class="lbl" for={inputId}>Address or command</label>
      <input
        id={inputId}
        bind:this={inputEl}
        class="field"
        type="text"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        placeholder="https://example.com/mcp"
        bind:value={customText}
      />
    </form>
  {:else if candidate && publisher}
    <div class="addr">
      {#if isCommand}
        <code class="selectable command">{#each splitCommand(candidate.target) as part}{#if part.strong}<strong>{part.text}</strong>{:else}{part.text}{/if}{/each}</code>
      {:else}
        {@const parts = splitTarget(candidate.target)}
        <code class="selectable">{parts.before}<strong>{parts.host}</strong>{parts.after}</code>
      {/if}
      <p>
        {publisher.lead}{#if publisher.name}{' '}<b>{publisher.name}</b>.{/if}
        {#if version}Fixed to version {version}, so it can’t update itself.{/if}
      </p>
    </div>

    {#if candidate.options.length > 0}
      <fieldset>
        <legend class="lbl">What agents can do</legend>
        <div class="stack">
          {#each candidate.options as option (option.id)}
            {@const text = optionText(option)}
            <McpSetupOption
              type="radio"
              name={`mcp-option-${uid}`}
              title={text.title}
              hint={text.hint}
              checked={(pendingOption ?? currentOption) === option.id}
              {locked}
              onPick={() => select(candidate.id, option.id)}
            />
          {/each}
        </div>
      </fieldset>
    {/if}

    {#if candidate.inputs.length > 0}
      <div>
        <p class="lbl">It asks for</p>
        <ul class="rows">
          {#each candidate.inputs as input (input.name)}
            <li class="row">
              <span class="row-label">{input.secret ? 'Secret' : 'Setting'}</span>
              <div class="row-value">
                <code>{input.name}</code>
                {#if input.description}<span class="row-detail">{input.description}</span>{/if}
              </div>
            </li>
          {/each}
        </ul>
        <p class="hint">You fill these in on the next step.</p>
      </div>
    {/if}

    {#if candidate.different_publisher}
      <p class="note warn">
        <b>From a different company.</b>
        It mentions {name}, but isn’t published by {name}. Check the {noun} before you allow it.
      </p>
    {/if}
    {#if isCommand}
      <p class="note warn">
        <b>Only continue if you trust the publisher.</b>
        Roger hasn’t checked what this program does.
      </p>
    {/if}
    {#if writeAccess}
      <p class="hint">
        Agents can make changes with this server without asking you when they run in bypass mode.
      </p>
    {/if}
    {#if note}
      <p class="note">{note}</p>
    {/if}
  {/if}

  {#if !showCustom && others.length > 0}
    {#if othersVisible}
      <div>
        <p class="lbl" id={`${uid}-others`}>Other matches</p>
        <ul class="stack" aria-labelledby={`${uid}-others`}>
          {#each others as other (other.id)}
            <li>
              <button
                type="button"
                class="match"
                aria-disabled={locked || undefined}
                onclick={() => select(other.id)}
              >
                <strong>{otherTitle(other)}</strong>
                <span>{otherHint(other)}</span>
                {#if other.different_publisher}
                  <span class="match-warn">From a different company</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      </div>
    {:else if flagged.length > 0}
      <p class="note warn">
        <b>
          {flagged.length === 1 ? '1 other match' : `${flagged.length} other matches`}, from a
          different company:
        </b>
        {flagged.map(otherTitle).join(', ')}
        {flagged.length === 1 ? 'mentions' : 'mention'}
        {name}, but {flagged.length === 1 ? 'isn’t' : 'aren’t'} {unofficial}.
        <button type="button" class="link" onclick={() => (showOthers = true)}>
          {others.length === 1 ? 'Show it' : 'Show them'}
        </button>
      </p>
    {:else}
      <p class="hint">
        {others.length === 1 ? '1 other match.' : `${others.length} other matches.`}
        <button type="button" class="link" onclick={() => (showOthers = true)}>
          {others.length === 1 ? 'Show it' : 'Show them'}
        </button>
      </p>
    {/if}
  {/if}

  {#snippet footer()}
    <Button variant="ghost" loading={runner.busy === 'dismiss'} onclick={onDismiss}>Not now</Button>
    <span class="foot-space"></span>
    {#if showCustom}
      {#if setup.candidates.length > 0}
        <Button variant="secondary" disabled={locked} onclick={() => void closeCustom()}>
          Cancel
        </Button>
      {/if}
    {:else}
      <Button
        bind:el={anotherEl}
        variant="secondary"
        disabled={locked}
        onclick={() => void openCustom()}
      >
        {isCommand ? 'Edit command' : 'Use another address'}
      </Button>
    {/if}
    {#if primary?.id === 'custom'}
      <Button
        type="submit"
        form={formId}
        variant="primary"
        loading={runner.busy === 'custom'}
        disabled={primary.disabled || (locked && runner.busy !== 'custom')}
      >
        {primary.label}
      </Button>
    {:else if primary && candidate}
      <Button
        variant="primary"
        loading={runner.busy === 'allow'}
        disabled={locked && runner.busy !== 'allow'}
        onclick={() => allow(candidate.target)}
      >
        {primary.label}
      </Button>
    {/if}
  {/snippet}
</McpSetupFrame>
