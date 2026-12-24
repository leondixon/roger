import { describe, expect, test } from 'bun:test';
import { extractLinearBlockingRelations } from '../src/lib/linearRelations';
import type { LinearIssueRelation } from '../src/lib/types';

function rel(
  identifier: string,
  relationType: string,
  inverse: boolean,
  stateType = 'started',
  stateName = 'In Progress',
  title = identifier
): LinearIssueRelation {
  return {
    id: `${relationType}-${inverse}-${identifier}-${stateType}`,
    relation_type: relationType,
    issue_id: `id-${identifier}`,
    issue_identifier: identifier,
    issue_title: title,
    issue_state_name: stateName,
    issue_state_type: stateType,
    inverse
  };
}

describe('extractLinearBlockingRelations', () => {
  test('returns empty groups when relations are missing or empty', () => {
    expect(extractLinearBlockingRelations('ENG-10', undefined)).toEqual({
      blockedBy: [],
      blocks: []
    });
    expect(extractLinearBlockingRelations('ENG-10', [])).toEqual({
      blockedBy: [],
      blocks: []
    });
  });

  test('maps blocks and blocked_by with inverse flag matching backend rules', () => {
    const result = extractLinearBlockingRelations('ENG-10', [
      rel('ENG-1', 'blocks', false, 'started', 'In Progress', 'Downstream A'),
      rel('ENG-2', 'blocks', true, 'unstarted', 'Todo', 'Upstream B'),
      rel('ENG-3', 'blocked_by', false, 'backlog', 'Backlog', 'Upstream C'),
      rel('ENG-4', 'blocked_by', true, 'started', 'In Review', 'Downstream D'),
      rel('ENG-5', 'related', false, 'started', 'In Progress', 'Related E')
    ]);

    expect(result.blockedBy.map((r) => r.identifier)).toEqual(['ENG-2', 'ENG-3']);
    expect(result.blocks.map((r) => r.identifier)).toEqual(['ENG-1', 'ENG-4']);
  });

  test('handles case-insensitive relation types and ignores empty or self links', () => {
    const result = extractLinearBlockingRelations('eng-10', [
      rel('ENG-10', 'blocks', true),
      rel('eng-10', 'blocked_by', false),
      rel('   ', 'blocks', false),
      rel('ENG-7', 'BLOCKS', true, 'unstarted', 'Todo'),
      rel('ENG-8', 'Blocked_By', true, 'started', 'In Progress')
    ]);

    expect(result.blockedBy.map((r) => r.identifier)).toEqual(['ENG-7']);
    expect(result.blocks.map((r) => r.identifier)).toEqual(['ENG-8']);
  });

  test('keeps settled relations and sorts open items before completed/canceled/duplicate', () => {
    const result = extractLinearBlockingRelations('ENG-10', [
      rel('ENG-1', 'blocks', true, 'completed', 'Done'),
      rel('ENG-2', 'blocks', true, 'canceled', 'Canceled'),
      rel('ENG-3', 'blocks', true, 'started', 'In Progress'),
      rel('ENG-4', 'blocks', true, 'duplicate', 'Duplicate'),
      rel('ENG-5', 'blocks', true, 'unstarted', 'Todo'),
      rel('ENG-6', 'blocks', false, 'cancelled', 'Cancelled'),
      rel('ENG-7', 'blocks', false, 'started', 'In Progress')
    ]);

    expect(result.blockedBy.map((r) => [r.identifier, r.isOpen])).toEqual([
      ['ENG-3', true],
      ['ENG-5', true],
      ['ENG-1', false],
      ['ENG-2', false],
      ['ENG-4', false]
    ]);
    expect(result.blocks.map((r) => [r.identifier, r.isOpen])).toEqual([
      ['ENG-7', true],
      ['ENG-6', false]
    ]);
  });

  test('deduplicates by uppercase identifier and prefers open entries', () => {
    const result = extractLinearBlockingRelations('ENG-10', [
      rel('eng-2', 'blocks', true, 'completed', 'Done', 'Closed copy'),
      rel('ENG-2', 'blocked_by', false, 'started', 'In Progress', 'Open copy'),
      rel('ENG-3', 'blocks', false, 'started', 'In Progress', 'First open'),
      rel('eng-3', 'blocked_by', true, 'completed', 'Done', 'Late closed')
    ]);

    expect(result.blockedBy).toEqual([
      {
        identifier: 'ENG-2',
        title: 'Open copy',
        stateName: 'In Progress',
        stateType: 'started',
        isOpen: true
      }
    ]);
    expect(result.blocks).toEqual([
      {
        identifier: 'ENG-3',
        title: 'First open',
        stateName: 'In Progress',
        stateType: 'started',
        isOpen: true
      }
    ]);
  });
});
