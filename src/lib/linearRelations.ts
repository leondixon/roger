import type { LinearIssueRelation } from './types';

export interface LinearBlockingRel {
  identifier: string;
  title: string;
  stateName: string;
  stateType: string;
  isOpen: boolean;
}

export interface LinearBlockingRelations {
  blockedBy: LinearBlockingRel[];
  blocks: LinearBlockingRel[];
}

const CLOSED_STATE_TYPES = new Set(['completed', 'canceled', 'cancelled', 'duplicate']);

function isOpenStateType(stateType: string): boolean {
  return !CLOSED_STATE_TYPES.has(stateType.trim().toLowerCase());
}

function upsertRelation(map: Map<string, LinearBlockingRel>, entry: LinearBlockingRel) {
  const key = entry.identifier.toUpperCase();
  const existing = map.get(key);
  if (!existing || (!existing.isOpen && entry.isOpen)) {
    map.set(key, entry);
  }
}

function sortOpenFirst(entries: Iterable<LinearBlockingRel>): LinearBlockingRel[] {
  const open: LinearBlockingRel[] = [];
  const closed: LinearBlockingRel[] = [];
  for (const entry of entries) {
    if (entry.isOpen) open.push(entry);
    else closed.push(entry);
  }
  return [...open, ...closed];
}

export function extractLinearBlockingRelations(
  issueKey: string,
  relations: readonly LinearIssueRelation[] | undefined
): LinearBlockingRelations {
  const selfKey = issueKey.trim().toUpperCase();
  const blockedByMap = new Map<string, LinearBlockingRel>();
  const blocksMap = new Map<string, LinearBlockingRel>();

  for (const rel of relations ?? []) {
    const identifier = rel.issue_identifier.trim();
    const upperKey = identifier.toUpperCase();
    if (!upperKey || upperKey === selfKey) continue;

    const relType = rel.relation_type.trim().toLowerCase();
    let target: Map<string, LinearBlockingRel> | null = null;
    if (relType === 'blocks') {
      target = rel.inverse ? blockedByMap : blocksMap;
    } else if (relType === 'blocked_by') {
      target = rel.inverse ? blocksMap : blockedByMap;
    }
    if (!target) continue;

    upsertRelation(target, {
      identifier,
      title: rel.issue_title,
      stateName: rel.issue_state_name,
      stateType: rel.issue_state_type,
      isOpen: isOpenStateType(rel.issue_state_type)
    });
  }

  return {
    blockedBy: sortOpenFirst(blockedByMap.values()),
    blocks: sortOpenFirst(blocksMap.values())
  };
}
