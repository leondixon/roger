import { describe, expect, test } from 'bun:test';
import { diffPlanDocuments, type PlanDiffSection } from '../src/lib/orchestratorPlanDiff';
import {
  findDisplaySectionByHeading,
  findDisplaySectionById,
  groupPlanDisplaySections,
  pickDefaultPlanSectionId
} from '../src/lib/orchestratorPlanSections';

function makeDiffSection(overrides: Partial<PlanDiffSection> & { id: string; level: number; heading: string }): PlanDiffSection {
  return {
    slug: overrides.id,
    previousHeading: overrides.heading,
    status: 'unchanged',
    blocks: [],
    rawBody: '',
    previousRawBody: '',
    additions: 0,
    deletions: 0,
    ...overrides
  };
}

describe('orchestratorPlanSections', () => {
  test('folds ### subsections under parent ## sections and preserves child metadata', () => {
    const diff = diffPlanDocuments(
      [
        '## Architecture',
        'Top-level summary.',
        '',
        '### State Layer',
        'Keep state in store.',
        '',
        '### View Layer',
        'Render with Svelte.',
        '',
        '## Rollout',
        'Ship in one step.'
      ].join('\n'),
      [
        '## Architecture',
        'Top-level summary.',
        '',
        '### State Layer',
        'Keep state in store.',
        '',
        '### View Layer',
        'Render with Svelte 5 runes.',
        '',
        '## Rollout',
        'Ship in one step.'
      ].join('\n')
    );

    const grouped = groupPlanDisplaySections(diff.sections);
    expect(grouped.map((s) => s.heading)).toEqual(['Architecture', 'Rollout']);
    expect(grouped[0].childSectionIds.length).toBe(2);
    expect(grouped[0].childHeadings).toEqual(['State Layer', 'View Layer']);
    expect(grouped[0].rawBody).toContain('Top-level summary.');
    expect(grouped[0].rawBody).toContain('### State Layer\n\nKeep state in store.');
    expect(grouped[0].rawBody).toContain('### View Layer\n\nRender with Svelte 5 runes.');
    expect(grouped[0].previousRawBody).toContain('### View Layer\n\nRender with Svelte.');
    expect(grouped[0].status).toBe('updated');
    expect(grouped[1].status).toBe('unchanged');
  });

  test('upgrades parent status when a folded ### subsection is added or removed', () => {
    const withAdded = groupPlanDisplaySections([
      makeDiffSection({ id: 's1', level: 2, heading: 'Parent', status: 'unchanged', rawBody: 'Intro.', previousRawBody: 'Intro.' }),
      makeDiffSection({ id: 's2', level: 3, heading: 'New Child', status: 'added', rawBody: 'Added body.', previousRawBody: null, previousHeading: null })
    ]);
    expect(withAdded[0].status).toBe('updated');
    expect(withAdded[0].rawBody).toBe('Intro.\n\n### New Child\n\nAdded body.');
    expect(withAdded[0].previousRawBody).toBe('Intro.');

    const withRemoved = groupPlanDisplaySections([
      makeDiffSection({ id: 's1', level: 2, heading: 'Parent', status: 'unchanged', rawBody: 'Intro.', previousRawBody: 'Intro.' }),
      makeDiffSection({ id: 's2', level: 3, heading: 'Old Child', status: 'removed', rawBody: '', previousRawBody: 'Gone body.' })
    ]);
    expect(withRemoved[0].status).toBe('updated');
    expect(withRemoved[0].rawBody).toBe('Intro.');
    expect(withRemoved[0].previousRawBody).toBe('Intro.\n\n### Old Child\n\nGone body.');

    const removedWithLiveChild = groupPlanDisplaySections([
      makeDiffSection({ id: 's1', level: 2, heading: 'Renamed Parent', status: 'removed', rawBody: '', previousRawBody: 'Old intro.' }),
      makeDiffSection({ id: 's2', level: 3, heading: 'Kept Child', status: 'unchanged', rawBody: 'Kept body.', previousRawBody: 'Kept body.' })
    ]);
    expect(removedWithLiveChild[0].status).toBe('updated');
    expect(removedWithLiveChild[0].rawBody).toBe('### Kept Child\n\nKept body.');
    expect(removedWithLiveChild[0].previousRawBody).toBe('Old intro.\n\n### Kept Child\n\nKept body.');
  });

  test('upgrades added parent when folded child existed before', () => {
    const grouped = groupPlanDisplaySections([
      makeDiffSection({ id: 'p', level: 2, heading: 'Design', status: 'added', rawBody: 'New intro.', previousRawBody: null, previousHeading: null }),
      makeDiffSection({ id: 'c', level: 3, heading: 'Login', status: 'unchanged', rawBody: 'Same text.', previousRawBody: 'Same text.' })
    ]);
    expect(grouped[0].status).toBe('updated');
    expect(grouped[0].rawBody).toBe('New intro.\n\n### Login\n\nSame text.');
    expect(grouped[0].previousRawBody).toBe('### Login\n\nSame text.');
  });

  test('handles leading ### before ##, only # headings, only ### headings, and empty parent body', () => {
    const leadingChild = groupPlanDisplaySections([
      makeDiffSection({ id: 'l1', level: 3, heading: 'Preamble', rawBody: 'Before any H2.' }),
      makeDiffSection({ id: 'l2', level: 3, heading: 'Notes', rawBody: 'Also before H2.' }),
      makeDiffSection({ id: 'p1', level: 2, heading: 'Main', rawBody: '' }),
      makeDiffSection({ id: 'c1', level: 3, heading: 'Details', rawBody: 'Child body.' })
    ]);
    expect(leadingChild.map((s) => s.heading)).toEqual(['Preamble', 'Notes', 'Main']);
    expect(leadingChild[2].childSectionIds).toEqual(['c1']);
    expect(leadingChild[2].rawBody).toBe('### Details\n\nChild body.');

    const onlyH1 = groupPlanDisplaySections([
      makeDiffSection({ id: 'h1a', level: 1, heading: 'Backend', rawBody: 'Rust changes.' }),
      makeDiffSection({ id: 'h1b', level: 1, heading: 'Frontend', rawBody: 'Svelte changes.' })
    ]);
    expect(onlyH1.map((s) => s.heading)).toEqual(['Backend', 'Frontend']);
    expect(onlyH1[0].childSectionIds).toEqual([]);

    const onlyH3 = groupPlanDisplaySections([
      makeDiffSection({ id: 'h3a', level: 3, heading: 'Alpha', rawBody: 'A' }),
      makeDiffSection({ id: 'h3b', level: 3, heading: 'Beta', rawBody: 'B' })
    ]);
    expect(onlyH3.map((s) => s.heading)).toEqual(['Alpha', 'Beta']);
    expect(onlyH3[0].childSectionIds).toEqual([]);
  });

  test('tracks distinct previousHeading on folded children and preserves previousRawBody', () => {
    const grouped = groupPlanDisplaySections([
      makeDiffSection({ id: 'p1', level: 2, heading: 'API', status: 'unchanged', rawBody: '', previousRawBody: '' }),
      makeDiffSection({
        id: 'c1',
        level: 3,
        heading: 'Endpoints v2',
        previousHeading: 'Endpoints',
        status: 'updated',
        rawBody: 'GET /v2',
        previousRawBody: 'GET /v1'
      })
    ]);
    expect(grouped[0].childHeadings).toEqual(['Endpoints v2', 'Endpoints']);
    expect(grouped[0].rawBody).toBe('### Endpoints v2\n\nGET /v2');
    expect(grouped[0].previousRawBody).toBe('### Endpoints\n\nGET /v1');
  });

  test('finds display sections by parent/child ID and exact/normalized heading', () => {
    const grouped = groupPlanDisplaySections([
      makeDiffSection({ id: 'p1', level: 2, heading: '1. Architecture Overview', previousHeading: 'Old Overview' }),
      makeDiffSection({ id: 'c1', level: 3, heading: '2. State Store', previousHeading: 'Store Design' }),
      makeDiffSection({ id: 'p2', level: 2, heading: 'Testing Strategy' })
    ]);

    expect(findDisplaySectionById(grouped, 'p1')?.id).toBe('p1');
    expect(findDisplaySectionById(grouped, 'c1')?.id).toBe('p1');
    expect(findDisplaySectionById(grouped, 'missing')).toBeNull();
    expect(findDisplaySectionById(grouped, null)).toBeNull();

    expect(findDisplaySectionByHeading(grouped, '1. Architecture Overview')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, 'Old Overview')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, '2. State Store')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, 'Store Design')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, 'architecture overview')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, 'state store')?.id).toBe('p1');
    expect(findDisplaySectionByHeading(grouped, 'testing strategy')?.id).toBe('p2');
    expect(findDisplaySectionByHeading(grouped, 'nonexistent')).toBeNull();
    expect(findDisplaySectionByHeading(grouped, '')).toBeNull();
  });

  test('picks default plan section ID based on revision state', () => {
    expect(pickDefaultPlanSectionId([], { hasPreviousVersion: false })).toBeNull();
    expect(pickDefaultPlanSectionId([], { hasPreviousVersion: true })).toBeNull();

    const sections = groupPlanDisplaySections([
      makeDiffSection({ id: 's1', level: 2, heading: 'Intro', status: 'unchanged' }),
      makeDiffSection({ id: 's2', level: 2, heading: 'Changed', status: 'updated' }),
      makeDiffSection({ id: 's3', level: 2, heading: 'Added', status: 'added' })
    ]);
    expect(pickDefaultPlanSectionId(sections, { hasPreviousVersion: false })).toBe('s1');
    expect(pickDefaultPlanSectionId(sections, { hasPreviousVersion: true })).toBe('s2');

    const allUnchanged = groupPlanDisplaySections([
      makeDiffSection({ id: 'u1', level: 2, heading: 'One', status: 'unchanged' }),
      makeDiffSection({ id: 'u2', level: 2, heading: 'Two', status: 'unchanged' })
    ]);
    expect(pickDefaultPlanSectionId(allUnchanged, { hasPreviousVersion: true })).toBe('u1');
  });
});
