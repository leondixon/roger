import { readFileSync } from 'node:fs';
import { plugin } from 'bun';
import { describe, expect, test } from 'bun:test';
import { compile } from 'svelte/compiler';
import { render } from 'svelte/server';
import type { OrchArtifact } from '../src/lib/types';

plugin({
  name: 'svelte-ssr',
  setup(build) {
    build.onLoad({ filter: /\.svelte$/ }, ({ path }) => ({
      contents: compile(readFileSync(path, 'utf8'), { filename: path, generate: 'server' }).js.code,
      loader: 'js'
    }));
  }
});

const { default: ArtifactVersionTabs } = await import(
  '../src/lib/components/orchestrator/ArtifactVersionTabs.svelte'
);

function revision(id: string): OrchArtifact {
  return {
    id,
    task_id: 'task_1',
    decision_id: null,
    kind: 'spec',
    title: 'Plan',
    path: null,
    content: id,
    created_at: '2026-12-19T10:00:00Z'
  };
}

function renderTabs(ids: string[], activeId: string): string[] {
  const { body } = render(ArtifactVersionTabs, {
    props: { versions: ids.map(revision), activeId, panelId: 'panel', onSelect: () => {} }
  });
  return (body.match(/<button[\s\S]*?<\/button>/g) ?? []).map((button) => {
    const label = button.match(/v\d+/g)!.at(-1)!;
    return button.includes('aria-selected="true"') ? `[${label}]` : label;
  });
}

describe('ArtifactVersionTabs', () => {
  test('labels revisions v1..vN and marks the one being viewed', () => {
    expect(renderTabs(['a', 'b', 'c'], 'c')).toEqual(['v1', 'v2', '[v3]']);
    expect(renderTabs(['a', 'b', 'c'], 'a')).toEqual(['[v1]', 'v2', 'v3']);
  });

  test('renders no tab strip for a single version', () => {
    expect(renderTabs(['a'], 'a')).toEqual([]);
  });
});
