import { describe, expect, test } from 'bun:test';
import { buildStoryEntries, resolveStoryEntry } from '../src/workbench/registry';
import {
  buildWorkbenchUrl,
  parseWorkbenchUrl,
  type WorkbenchStoryModule
} from '../src/workbench/types';

function makeLoader(title: string): () => Promise<WorkbenchStoryModule> {
  return async () => ({
    default: (() => {}) as unknown as WorkbenchStoryModule['default'],
    meta: {
      title,
      variants: ['default']
    }
  });
}

describe('parseWorkbenchUrl', () => {
  test('reads state from hash in chrome mode', () => {
    const parsed = parseWorkbenchUrl(
      '',
      '#story=orchestrator%2FOrchestratorDecisionCard&variant=plan&theme=light&accent=amber&width=640'
    );
    expect(parsed).toEqual({
      story: 'orchestrator/OrchestratorDecisionCard',
      variant: 'plan',
      isolated: false,
      theme: 'light',
      accent: 'Amber',
      width: 640
    });
  });

  test('reads state from query in isolated mode and prefers query over hash', () => {
    const parsed = parseWorkbenchUrl(
      '?isolated=1&story=ui/Button&variant=danger&theme=dark&accent=BLUE&width=960',
      '#story=other&variant=other&theme=light&width=420'
    );
    expect(parsed).toEqual({
      story: 'ui/Button',
      variant: 'danger',
      isolated: true,
      theme: 'dark',
      accent: 'Blue',
      width: 960
    });
  });

  test('accepts isolated=true and rejects invalid theme, accent, and width', () => {
    const parsed = parseWorkbenchUrl('?isolated=true&theme=sepia&accent=Neon&width=100', '');
    expect(parsed.isolated).toBe(true);
    expect(parsed.theme).toBeNull();
    expect(parsed.accent).toBeNull();
    expect(parsed.width).toBeNull();

    const tooWide = parseWorkbenchUrl('?width=5000', '');
    expect(tooWide.width).toBeNull();

    const fluid = parseWorkbenchUrl('?width=fluid', '');
    expect(fluid.width).toBeNull();

    const rounded = parseWorkbenchUrl('?width=512.7', '');
    expect(rounded.width).toBe(513);
  });
});

describe('buildWorkbenchUrl', () => {
  test('builds hash URL for chrome mode', () => {
    const url = buildWorkbenchUrl({
      story: 'orchestrator/OrchestratorDecisionCard',
      variant: 'default',
      theme: 'dark',
      accent: 'Indigo',
      width: 640
    });
    expect(url).toBe(
      '/workbench.html#story=orchestrator%2FOrchestratorDecisionCard&variant=default&theme=dark&accent=Indigo&width=640'
    );
  });

  test('returns bare workbench.html when empty', () => {
    expect(buildWorkbenchUrl({})).toBe('/workbench.html');
  });

  test('builds query URL for isolated mode', () => {
    const url = buildWorkbenchUrl({
      isolated: true,
      story: 'ui/Badge',
      variant: 'status',
      theme: 'light',
      accent: 'Graphite',
      width: 420.4
    });
    expect(url).toBe(
      '/workbench.html?isolated=1&story=ui%2FBadge&variant=status&theme=light&accent=Graphite&width=420'
    );
  });

  test('omits fluid width and keeps isolated flag', () => {
    expect(buildWorkbenchUrl({ isolated: true, width: null })).toBe('/workbench.html?isolated=1');
  });
});

describe('buildStoryEntries and resolveStoryEntry', () => {
  const entries = buildStoryEntries({
    '../lib/components/ui/Badge.workbench.svelte': makeLoader('Badge'),
    '../lib/components/orchestrator/OrchestratorDecisionCard.workbench.svelte':
      makeLoader('Decision Card'),
    '../lib/components/Modal.workbench.svelte': makeLoader('Modal')
  });

  test('derives id, slug, category, name and sorts deterministically', () => {
    expect(entries.map(({ id, slug, category, name }) => ({ id, slug, category, name }))).toEqual([
      {
        id: 'Modal',
        slug: 'modal',
        category: 'general',
        name: 'Modal'
      },
      {
        id: 'orchestrator/OrchestratorDecisionCard',
        slug: 'orchestrator/orchestratordecisioncard',
        category: 'orchestrator',
        name: 'OrchestratorDecisionCard'
      },
      {
        id: 'ui/Badge',
        slug: 'ui/badge',
        category: 'ui',
        name: 'Badge'
      }
    ]);
  });

  test('resolves by exact id, slug, name, and case-insensitive substring', () => {
    expect(resolveStoryEntry(entries, 'orchestrator/OrchestratorDecisionCard')?.id).toBe(
      'orchestrator/OrchestratorDecisionCard'
    );
    expect(resolveStoryEntry(entries, 'UI/BADGE')?.id).toBe('ui/Badge');
    expect(resolveStoryEntry(entries, 'modal')?.id).toBe('Modal');
    expect(resolveStoryEntry(entries, 'decisioncard')?.id).toBe(
      'orchestrator/OrchestratorDecisionCard'
    );
    expect(resolveStoryEntry(entries, 'nonexistent')).toBeNull();
    expect(resolveStoryEntry(entries, '')).toBeNull();
    expect(resolveStoryEntry(entries, null)).toBeNull();
  });
});
