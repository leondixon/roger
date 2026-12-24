import { describe, expect, test } from 'bun:test';
import { computeArtifactPreviewToken } from '../src/lib/api';
import {
  collectSuppressedArtifactIds,
  curateCardArtifacts,
  formatArtifactTimestamp,
  groupArtifactVersions,
  isArtifactSuppressed,
  pickPreferredArtifact,
  sortArtifactsNewestFirst
} from '../src/lib/orchestratorArtifacts';
import type { OrchArtifact, OrchArtifactKind } from '../src/lib/types';

function makeArtifact(
  id: string,
  kind: OrchArtifactKind,
  createdAt: string,
  overrides: Partial<OrchArtifact> = {}
): OrchArtifact {
  return {
    id,
    task_id: 'task_1',
    decision_id: null,
    kind,
    title: `${kind}-${id}`,
    path: null,
    content: `content-${id}`,
    created_at: createdAt,
    ...overrides
  };
}

describe('orchestratorArtifacts helpers', () => {
  test('sortArtifactsNewestFirst orders by timestamp descending, preserves microsecond precision, and deduplicates by id', () => {
    const oldest = makeArtifact('a1', 'spec', '2026-12-19T10:00:00.000000Z');
    const mid1 = makeArtifact('a2', 'mermaid', '2026-12-19T10:05:00.100000Z');
    const mid2 = makeArtifact('a3', 'mockup', '2026-12-19T10:05:00.900000Z');
    const newest = makeArtifact('a4', 'image', '2026-12-19T10:06:00.000000Z');
    const duplicate = makeArtifact('a3', 'mockup', '2026-12-19T10:05:00.900000Z');

    const sorted = sortArtifactsNewestFirst([oldest, mid1, duplicate, newest, mid2]);
    expect(sorted.map((a) => a.id)).toEqual(['a4', 'a3', 'a2', 'a1']);
  });

  test('pickPreferredArtifact respects visual/document priority order', () => {
    const doc = makeArtifact('doc1', 'doc', '2026-12-19T10:02:00Z');
    const spec = makeArtifact('spec1', 'spec', '2026-12-19T10:01:00Z');
    const diagram = makeArtifact('m1', 'mermaid', '2026-12-19T10:00:00Z');
    const mockup = makeArtifact('mk1', 'mockup', '2026-12-19T09:59:00Z');

    expect(pickPreferredArtifact([])).toBeNull();
    expect(pickPreferredArtifact([doc, spec])?.id).toBe('spec1');
    expect(pickPreferredArtifact([doc, spec, diagram])?.id).toBe('m1');
    expect(pickPreferredArtifact([doc, spec, diagram, mockup])?.id).toBe('mk1');
  });

  test('groupArtifactVersions folds revisions into one entry with oldest-first versions', () => {
    const setupV1 = makeArtifact('s1', 'spec', '2026-12-19T10:00:00Z', { title: 'Slack setup' });
    const manifestV1 = makeArtifact('m1', 'spec', '2026-12-19T10:00:01Z', { title: 'Manifest' });
    const setupV2 = makeArtifact('s2', 'spec', '2026-12-19T11:00:00Z', { title: ' slack  SETUP ' });
    const manifestV2 = makeArtifact('m2', 'spec', '2026-12-19T11:00:01Z', { title: 'Manifest (v2)' });
    const setupV3 = makeArtifact('s3', 'spec', '2026-12-19T12:00:00Z', { title: 'Slack setup — v3' });

    const groups = groupArtifactVersions([setupV2, manifestV1, setupV3, setupV1, manifestV2]);

    expect(groups.map((g) => g.latest.id)).toEqual(['s3', 'm2']);
    expect(groups.map((g) => g.versions.map((a) => a.id))).toEqual([
      ['s1', 's2', 's3'],
      ['m1', 'm2']
    ]);
  });

  test('groupArtifactVersions keeps different titles, kinds and tasks separate', () => {
    const at = '2026-12-19T10:00:00Z';
    const groups = groupArtifactVersions([
      makeArtifact('a', 'spec', at, { title: 'Plan' }),
      makeArtifact('b', 'doc', at, { title: 'Plan' }),
      makeArtifact('c', 'spec', at, { title: 'Plan', task_id: 'task_2' }),
      makeArtifact('d', 'spec', at, { title: 'Plan appendix' }),
      makeArtifact('e', 'spec', at, { title: 'IPv4' }),
      makeArtifact('f', 'spec', at, { title: 'IPv6' })
    ]);

    expect(groups).toHaveLength(6);
  });

  test('curateCardArtifacts counts revisions once and shows only the latest linked one', () => {
    const v1 = makeArtifact('p1', 'spec', '2026-12-19T10:00:00Z', {
      title: 'Plan',
      decision_id: 'd1'
    });
    const v2 = makeArtifact('p2', 'spec', '2026-12-19T11:00:00Z', {
      title: 'Plan',
      decision_id: 'd1'
    });
    const other = makeArtifact('o1', 'doc', '2026-12-19T09:00:00Z');

    const result = curateCardArtifacts({ taskArtifacts: [v1, v2, other], decisionId: 'd1' });

    expect(result.visible.map((a) => a.id)).toEqual(['p2']);
    expect(result.totalCount).toBe(2);
    expect(result.hiddenCount).toBe(1);
  });

  test('curateCardArtifacts returns empty state cleanly when a thread has no artifacts', () => {
    const result = curateCardArtifacts({ taskArtifacts: [] });
    expect(result).toEqual({
      visible: [],
      all: [],
      totalCount: 0,
      hiddenCount: 0,
      source: 'empty'
    });
  });

  test('curateCardArtifacts prefers explicit decision-linked artifacts and keeps multiple options of the same kind', () => {
    const olderSpec = makeArtifact('spec_old', 'spec', '2026-12-19T10:00:00Z');
    const olderDiagram = makeArtifact('diag_old', 'mermaid', '2026-12-19T10:01:00Z');
    const optA = makeArtifact('opt_a', 'mockup', '2026-12-19T10:05:00Z', {
      decision_id: 'dec_1',
      title: 'Option A: Compact'
    });
    const optB = makeArtifact('opt_b', 'mockup', '2026-12-19T10:05:02Z', {
      decision_id: 'dec_1',
      title: 'Option B: Expanded'
    });

    const result = curateCardArtifacts({
      taskArtifacts: [olderSpec, olderDiagram, optA, optB],
      decisionId: 'dec_1'
    });

    expect(result.source).toBe('decision');
    expect(result.visible.map((a) => a.id)).toEqual(['opt_b', 'opt_a']);
    expect(result.totalCount).toBe(4);
    expect(result.hiddenCount).toBe(2);
    expect(result.all.map((a) => a.id)).toEqual(['opt_b', 'opt_a', 'diag_old', 'spec_old']);
  });

  test('curateCardArtifacts merges explicit decisionArtifacts even if not yet present in taskArtifacts', () => {
    const olderDoc = makeArtifact('doc_1', 'doc', '2026-12-19T10:00:00Z');
    const linkedImg = makeArtifact('img_dec', 'image', '2026-12-19T10:02:00Z', {
      decision_id: 'dec_2'
    });

    const result = curateCardArtifacts({
      taskArtifacts: [olderDoc],
      decisionArtifacts: [linkedImg],
      decisionId: 'dec_2'
    });

    expect(result.source).toBe('decision');
    expect(result.visible.map((a) => a.id)).toEqual(['img_dec']);
    expect(result.totalCount).toBe(2);
    expect(result.hiddenCount).toBe(1);
  });

  test('curateCardArtifacts hides superseded v1 drafts of the same kind within the newest turn burst', () => {
    const diagramV1 = makeArtifact('diag_v1', 'mermaid', '2026-12-19T10:10:00Z', {
      title: 'Architecture v1'
    });
    const diagramV2 = makeArtifact('diag_v2', 'mermaid', '2026-12-19T10:10:40Z', {
      title: 'Architecture v2'
    });
    const mockupV1 = makeArtifact('mock_v1', 'mockup', '2026-12-19T10:10:10Z', {
      title: 'Mockup v1'
    });
    const mockupV2 = makeArtifact('mock_v2', 'mockup', '2026-12-19T10:10:50Z', {
      title: 'Mockup v2'
    });
    const spec = makeArtifact('spec_final', 'spec', '2026-12-19T10:10:55Z', {
      title: 'Final Spec'
    });

    const result = curateCardArtifacts({
      taskArtifacts: [diagramV1, mockupV1, diagramV2, mockupV2, spec]
    });

    expect(result.source).toBe('curated');
    expect(result.visible.map((a) => a.id)).toEqual(['spec_final', 'mock_v2', 'diag_v2']);
    expect(result.totalCount).toBe(3);
    expect(result.hiddenCount).toBe(0);
  });

  test('curateCardArtifacts isolates the newest turn burst and drops older turn artifacts', () => {
    // Earlier turn (10:00)
    const turn1Spec = makeArtifact('t1_spec', 'spec', '2026-12-19T10:00:00Z');
    const turn1Diagram = makeArtifact('t1_diag', 'mermaid', '2026-12-19T10:00:20Z');
    // Later completion turn (10:08 — 8 minutes later)
    const turn2Mockup = makeArtifact('t2_mock', 'mockup', '2026-12-19T10:08:00Z');
    const turn2Image = makeArtifact('t2_img', 'image', '2026-12-19T10:08:15Z');

    const result = curateCardArtifacts({
      taskArtifacts: [turn1Spec, turn1Diagram, turn2Mockup, turn2Image]
    });

    expect(result.source).toBe('curated');
    expect(result.visible.map((a) => a.id)).toEqual(['t2_img', 't2_mock']);
    expect(result.totalCount).toBe(4);
    expect(result.hiddenCount).toBe(2);
  });

  test('curateCardArtifacts excludes earlier decision-linked artifacts once a post-decision artifact exists', () => {
    const decisionDraft = makeArtifact('dec_spec', 'spec', '2026-12-19T10:05:00Z', {
      decision_id: 'dec_old'
    });
    // Published only 30s later during final completion turn (unlinked)
    const finalScreenshot = makeArtifact('final_img', 'image', '2026-12-19T10:05:30Z', {
      decision_id: null
    });

    const result = curateCardArtifacts({
      taskArtifacts: [decisionDraft, finalScreenshot]
    });

    expect(result.visible.map((a) => a.id)).toEqual(['final_img']);
    expect(result.totalCount).toBe(2);
    expect(result.hiddenCount).toBe(1);
  });

  test('curateCardArtifacts retains earlier decision artifact when no newer post-decision artifact exists', () => {
    const decisionDraft = makeArtifact('dec_spec', 'spec', '2026-12-19T10:05:00Z', {
      decision_id: 'dec_old'
    });

    const result = curateCardArtifacts({
      taskArtifacts: [decisionDraft]
    });

    expect(result.visible.map((a) => a.id)).toEqual(['dec_spec']);
    expect(result.totalCount).toBe(1);
    expect(result.hiddenCount).toBe(0);
  });

  test('curateCardArtifacts caps visible tabs to maxItems while preserving the preferred artifact', () => {
    const mockup = makeArtifact('mk', 'mockup', '2026-12-19T10:10:00Z');
    const url = makeArtifact('u', 'url', '2026-12-19T10:10:05Z');
    const doc = makeArtifact('d', 'doc', '2026-12-19T10:10:10Z');
    const spec = makeArtifact('s', 'spec', '2026-12-19T10:10:15Z');
    const diagram = makeArtifact('m', 'mermaid', '2026-12-19T10:10:20Z');

    const result = curateCardArtifacts({
      taskArtifacts: [mockup, url, doc, spec, diagram],
      maxItems: 3
    });

    expect(result.visible).toHaveLength(3);
    expect(result.visible.some((a) => a.id === 'mk')).toBe(true);
    expect(result.totalCount).toBe(5);
    expect(result.hiddenCount).toBe(2);
  });

  test('formatArtifactTimestamp formats relative intervals cleanly', () => {
    const now = Date.parse('2026-12-19T12:00:00Z');
    expect(formatArtifactTimestamp('2026-12-19T11:59:30Z', now)).toBe('just now');
    expect(formatArtifactTimestamp('2026-12-19T11:55:00Z', now)).toBe('5m ago');
    expect(formatArtifactTimestamp('2026-12-19T09:00:00Z', now)).toBe('3h ago');
    expect(formatArtifactTimestamp('2026-12-17T12:00:00Z', now)).toBe('2d ago');
    expect(formatArtifactTimestamp('not-a-date', now)).toBe('');
    expect(formatArtifactTimestamp(null, now)).toBe('');
  });

  test('computeArtifactPreviewToken matches backend HMAC-SHA256 vector and scopes per artifact', async () => {
    const token = await computeArtifactPreviewToken('test-secret', 'oart_abc-123');
    expect(token).toBe('5d7310c79b21ab73e9149b41c6812d57ce958eac2e7b32cd61cf27bc29a9b748');
    expect(token).not.toContain('test-secret');

    const otherToken = await computeArtifactPreviewToken('test-secret', 'oart_other');
    expect(otherToken).not.toBe(token);
  });

  test('collectSuppressedArtifactIds collects the current artifact and all revisions in its version group', () => {
    const planV1 = makeArtifact('oart_plan_1', 'spec', '2026-12-19T10:00:00Z', {
      title: 'Plan'
    });
    const planV2 = makeArtifact('oart_plan_2', 'spec', '2026-12-19T11:00:00Z', {
      title: 'Plan (v2)'
    });
    const mockup = makeArtifact('oart_mock_1', 'mockup', '2026-12-19T10:30:00Z', {
      title: 'Plan'
    });
    const otherSpec = makeArtifact('oart_other_1', 'spec', '2026-12-19T10:45:00Z', {
      title: 'Architecture notes'
    });

    const suppressed = collectSuppressedArtifactIds(planV2, [planV1, mockup, otherSpec]);
    expect([...suppressed].sort()).toEqual(['oart_plan_1', 'oart_plan_2']);
    expect(isArtifactSuppressed('oart_plan_1', suppressed)).toBe(true);
    expect(isArtifactSuppressed('oart_plan_2', suppressed)).toBe(true);
    expect(isArtifactSuppressed('oart_mock_1', suppressed)).toBe(false);
    expect(isArtifactSuppressed('oart_other_1', suppressed)).toBe(false);
  });

  test('collectSuppressedArtifactIds and isArtifactSuppressed handle null, undefined, and arrays', () => {
    expect(collectSuppressedArtifactIds(null, []).size).toBe(0);
    expect(collectSuppressedArtifactIds(undefined, []).size).toBe(0);

    const lone = makeArtifact('oart_solo', 'spec', '2026-12-19T10:00:00Z', { title: 'Solo' });
    const suppressed = collectSuppressedArtifactIds(lone, []);
    expect([...suppressed]).toEqual(['oart_solo']);

    expect(isArtifactSuppressed('oart_solo', null)).toBe(false);
    expect(isArtifactSuppressed('oart_solo', undefined)).toBe(false);
    expect(isArtifactSuppressed('oart_solo', ['oart_solo', 'oart_other'])).toBe(true);
    expect(isArtifactSuppressed('oart_missing', ['oart_solo'])).toBe(false);
  });
});
