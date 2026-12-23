import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, test } from 'bun:test';
import {
  deriveAgentUpdateDisplay,
  formatAgentUpdateLine,
  summarizeUpdateOutcomes
} from '../src/lib/agentUpdates';
import type { AgentUpdateInfo, AgentUpdateOutcome } from '../src/lib/types';

function makeAgent(overrides: Partial<AgentUpdateInfo>): AgentUpdateInfo {
  return {
    id: 'claude',
    name: 'Claude Code',
    brand: 'claude',
    attached: true,
    installed_version: '2.1.348',
    latest_version: '2.1.348',
    update_available: false,
    components: [],
    ...overrides
  };
}

describe('deriveAgentUpdateDisplay', () => {
  test('returns null when no attached agent has an update', () => {
    expect(deriveAgentUpdateDisplay(null, false)).toBeNull();
    expect(
      deriveAgentUpdateDisplay(
        [
          makeAgent({ id: 'claude', brand: 'claude', update_available: false }),
          makeAgent({ id: 'agy', name: 'Antigravity', brand: 'gemini', update_available: false })
        ],
        false
      )
    ).toBeNull();
  });

  test('ignores unattached agents even if update_available is true', () => {
    expect(
      deriveAgentUpdateDisplay(
        [
          makeAgent({
            id: 'claude',
            brand: 'claude',
            attached: false,
            update_available: true
          })
        ],
        false
      )
    ).toBeNull();
  });

  test('shows only Claude icon when only Claude has an update', () => {
    const display = deriveAgentUpdateDisplay(
      [
        makeAgent({
          id: 'claude',
          name: 'Claude Code',
          brand: 'claude',
          installed_version: '0.117.0',
          latest_version: '0.118.0',
          update_available: true,
          components: [
            {
              name: 'claude-agent-acp',
              installed_version: '0.117.0',
              latest_version: '0.118.0',
              update_available: true
            }
          ]
        }),
        makeAgent({ id: 'agy', name: 'Antigravity', brand: 'gemini', update_available: false })
      ],
      false
    );

    expect(display).not.toBeNull();
    expect(display!.brands).toEqual(['claude']);
    expect(display!.label).toBe('Update available');
    expect(display!.tooltip).toBe('Claude ACP 0.117.0 → 0.118.0 — Click to update');
  });

  test('shows only Gemini icon when only Antigravity has an update', () => {
    const display = deriveAgentUpdateDisplay(
      [
        makeAgent({ id: 'claude', brand: 'claude', update_available: false }),
        makeAgent({
          id: 'agy',
          name: 'Antigravity',
          brand: 'gemini',
          installed_version: '1.5.28',
          latest_version: '1.5.30',
          update_available: true,
          components: [
            {
              name: 'agy',
              installed_version: '1.5.28',
              latest_version: '1.5.30',
              update_available: true
            }
          ]
        })
      ],
      false
    );

    expect(display).not.toBeNull();
    expect(display!.brands).toEqual(['gemini']);
    expect(display!.label).toBe('Update available');
    expect(display!.tooltip).toBe('Antigravity 1.5.28 → 1.5.30 — Click to update');
  });

  test('shows Claude then Gemini icons side-by-side when both need updates regardless of input order', () => {
    const display = deriveAgentUpdateDisplay(
      [
        makeAgent({
          id: 'agy',
          name: 'Antigravity',
          brand: 'gemini',
          installed_version: '1.5.28',
          latest_version: '1.5.30',
          update_available: true,
          components: [
            {
              name: 'agy',
              installed_version: '1.5.28',
              latest_version: '1.5.30',
              update_available: true
            }
          ]
        }),
        makeAgent({
          id: 'claude',
          name: 'Claude Code',
          brand: 'claude',
          installed_version: '2.1.341',
          latest_version: '2.1.348',
          update_available: true,
          components: [
            {
              name: 'claude',
              installed_version: '2.1.341',
              latest_version: '2.1.348',
              update_available: true
            }
          ]
        })
      ],
      false
    );

    expect(display).not.toBeNull();
    expect(display!.brands).toEqual(['claude', 'gemini']);
    expect(display!.label).toBe('Update available');
    expect(display!.tooltip).toBe(
      'Claude Code 2.1.341 → 2.1.348 · Antigravity 1.5.28 → 1.5.30 — Click to update'
    );
  });

  test('switches label and tooltip when updating is in progress', () => {
    const display = deriveAgentUpdateDisplay(
      [
        makeAgent({
          id: 'claude',
          name: 'Claude Code',
          brand: 'claude',
          installed_version: '2.1.341',
          latest_version: '2.1.348',
          update_available: true
        })
      ],
      true
    );

    expect(display).not.toBeNull();
    expect(display!.label).toBe('Updating…');
    expect(display!.tooltip).toBe('Updating Claude Code…');
  });
});

describe('formatAgentUpdateLine', () => {
  test('lists both outdated Claude components when both CLI and ACP are behind', () => {
    const agent = makeAgent({
      id: 'claude',
      name: 'Claude Code',
      brand: 'claude',
      update_available: true,
      components: [
        {
          name: 'claude-agent-acp',
          installed_version: '0.117.0',
          latest_version: '0.118.0',
          update_available: true
        },
        {
          name: 'claude',
          installed_version: '2.1.341',
          latest_version: '2.1.348',
          update_available: true
        }
      ]
    });

    expect(formatAgentUpdateLine(agent)).toBe(
      'Claude ACP 0.117.0 → 0.118.0, Claude Code 2.1.341 → 2.1.348'
    );
  });
});

describe('summarizeUpdateOutcomes', () => {
  const makeOutcome = (overrides: Partial<AgentUpdateOutcome>): AgentUpdateOutcome => ({
    id: 'claude',
    name: 'Claude Code',
    brand: 'claude',
    success: true,
    previous_version: '2.1.341',
    new_version: '2.1.348',
    detail: 'Updated Claude Code CLI to 2.1.348',
    ...overrides
  });

  test('handles empty outcomes', () => {
    expect(summarizeUpdateOutcomes([])).toEqual({
      variant: 'info',
      message: 'All attached ACP agents are up to date'
    });
  });

  test('summarizes full success', () => {
    expect(
      summarizeUpdateOutcomes([
        makeOutcome({ name: 'Claude Code', new_version: '2.1.348' }),
        makeOutcome({ id: 'agy', name: 'Antigravity', brand: 'gemini', new_version: '1.5.32' })
      ])
    ).toEqual({
      variant: 'success',
      message: 'Updated Claude Code (2.1.348) & Antigravity (1.5.32)'
    });
  });

  test('summarizes full failure', () => {
    expect(
      summarizeUpdateOutcomes([
        makeOutcome({ success: false, detail: 'npm install failed' })
      ])
    ).toEqual({
      variant: 'error',
      message: 'Update failed — Claude Code: npm install failed'
    });
  });

  test('summarizes partial success', () => {
    expect(
      summarizeUpdateOutcomes([
        makeOutcome({ name: 'Claude Code', success: true }),
        makeOutcome({
          id: 'agy',
          name: 'Antigravity',
          brand: 'gemini',
          success: false,
          detail: 'network error'
        })
      ])
    ).toEqual({
      variant: 'error',
      message: 'Updated Claude Code, but failed: Antigravity: network error'
    });
  });
});

describe('OrchestratorView CLI update wiring', () => {
  const orchPath = join(import.meta.dir, '../src/lib/components/OrchestratorView.svelte');

  test('reuses deriveAgentUpdateDisplay and BrandLogo without calling api.updateAgents directly', () => {
    const source = readFileSync(orchPath, 'utf8');
    expect(source).toContain("import { deriveAgentUpdateDisplay } from '../agentUpdates';");
    expect(source).toContain("import BrandLogo from './BrandLogo.svelte';");
    expect(source).toContain('deriveAgentUpdateDisplay(store.agentUpdates?.agents, store.updatingAgents)');
    expect(source).not.toContain('api.updateAgents');
  });

  test('renders the CLI update pill inside .orch-bottom-left with expected action and accessibility bindings', () => {
    const source = readFileSync(orchPath, 'utf8');
    const bottomLeftStart = source.indexOf('<div class="orch-bottom-left"');
    const bottomLeftEnd = source.indexOf('<!-- Bottom-Right Floating Threads Dock');
    expect(bottomLeftStart).toBeGreaterThan(-1);
    expect(bottomLeftEnd).toBeGreaterThan(bottomLeftStart);

    const cluster = source.slice(bottomLeftStart, bottomLeftEnd);
    expect(cluster).toContain('{#if agentUpdate}');
    expect(cluster).toContain('class="orch-update-pill cli-update-pill"');
    expect(cluster).toContain('disabled={store.updatingAgents}');
    expect(cluster).toContain('aria-busy={store.updatingAgents}');
    expect(cluster).toContain('aria-label={agentUpdate.ariaLabel}');
    expect(cluster).toContain('title={agentUpdate.tooltip}');
    expect(cluster).toContain('onclick={() => void store.updateOutdatedAgents()}');
    expect(cluster).toContain('<BrandLogo {brand} size={13} />');
  });

  test('bounds non-lifted .orch-bottom-left width against the 680px launcher pill and honors reduced motion', () => {
    const source = readFileSync(orchPath, 'utf8');
    const nonLiftedRule = source.match(/\.orch-bottom-left:not\(\.lifted\)\s*\{[^}]*\}/)?.[0] ?? '';
    expect(nonLiftedRule).toContain('max-width:');
    expect(nonLiftedRule).toContain('680px');

    const reducedMotion = source.slice(source.indexOf('@media (prefers-reduced-motion: reduce)'));
    expect(reducedMotion).toContain('.orch-update-pill :global(.orch-update-spin)');
    expect(reducedMotion).toContain('.orch-update-pill');
  });
});
