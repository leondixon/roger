<script lang="ts">
  import type { McpAccessSelection } from '../../../mcpSetup';
  import McpSetupOption from './McpSetupOption.svelte';

  interface Props {
    selection: McpAccessSelection;
    repos: { path: string; label: string; suggested: boolean }[];
    agents: { id: string; label: string }[];
    show?: 'both' | 'repos' | 'agents';
    locked?: boolean;
    onChange: (next: McpAccessSelection) => void;
  }

  let { selection, repos, agents, show = 'both', locked = false, onChange }: Props = $props();

  const uid = $props.id();

  const toggled = (list: string[], value: string, on: boolean) =>
    on ? [...list.filter((v) => v !== value), value] : list.filter((v) => v !== value);
</script>

<div class="access" class:two={show === 'both'}>
  {#if show !== 'agents'}
    <fieldset>
      <legend class="lbl">Repos</legend>
      <div class="stack">
        {#each repos as repo (repo.path)}
          <McpSetupOption
            type="checkbox"
            name={`mcp-repo-${uid}`}
            title={repo.label}
            hint={repo.suggested ? 'Selected in the launcher' : undefined}
            checked={!selection.allRepos && selection.repos.includes(repo.path)}
            disabled={selection.allRepos}
            {locked}
            onPick={(on) => onChange({ ...selection, repos: toggled(selection.repos, repo.path, on) })}
          />
        {/each}
        <McpSetupOption
          type="checkbox"
          name={`mcp-repo-${uid}`}
          title="All repos"
          hint="Including ones you add later"
          checked={selection.allRepos}
          {locked}
          onPick={(on) => onChange({ ...selection, allRepos: on })}
        />
      </div>
    </fieldset>
  {/if}
  {#if show !== 'repos'}
    <fieldset>
      <legend class="lbl">Agents</legend>
      <div class="stack">
        {#each agents as agent (agent.id)}
          <McpSetupOption
            type="checkbox"
            name={`mcp-agent-${uid}`}
            title={agent.label}
            checked={selection.agents.includes(agent.id)}
            {locked}
            onPick={(on) =>
              onChange({ ...selection, agents: toggled(selection.agents, agent.id, on) })}
          />
        {/each}
      </div>
    </fieldset>
  {/if}
</div>

<style>
  .access {
    display: grid;
    gap: 18px;
    align-items: start;
  }

  @container (min-width: 480px) {
    .access.two {
      grid-template-columns: 1fr 1fr;
    }
  }
</style>
