import { findAssignmentHolder, holdsAssignment } from './orchestratorAssignments';
import {
  classifyThreadGroup,
  formatThreadAge,
  type ThreadHudGroupKey
} from './orchestratorThreadsHud';
import type {
  LinearAssignedErrorCode,
  LinearAssignedIssue,
  LinearAssigneeScope,
  LinearIssue,
  LinearIssueRef,
  OrchTask
} from './types';

export interface LinearPaneGroup {
  /** State type plus lowercased name, so teams sharing a state name share a group. */
  key: string;
  label: string;
  type: string;
  position: number;
  color: string;
  /** Pie fill of the status icon from 0 to 1, or null for the dashed backlog circle. */
  fill: number | null;
  issues: LinearAssignedIssue[];
}

export interface LinearThreadLink {
  task: OrchTask;
  state: ThreadHudGroupKey;
  label: string;
}

export type LinearFacet = 'projects' | 'initiatives';

/** Names are stored beside ids so a selection whose issues have all closed still has a label. */
export type LinearPaneFilters = Record<LinearFacet, LinearIssueRef[]>;

export interface LinearFilterOption extends LinearIssueRef {
  /** Issues with this option that also match the other facet's selection. */
  count: number;
  selected: boolean;
}

/** Selects issues with no project, or no initiative. */
export const LINEAR_NONE_ID = 'none';

const NONE_REFS: Record<LinearFacet, LinearIssueRef> = {
  projects: { id: LINEAR_NONE_ID, name: 'No project' },
  initiatives: { id: LINEAR_NONE_ID, name: 'No initiative' }
};

const STATE_TYPE_ORDER: readonly string[] = ['started', 'unstarted', 'triage', 'backlog'];

export interface IssueDependencySummary {
  blocksCount: number;
  blockedByKeys: string[];
  relatedKeys: string[];
  isReady: boolean;
}

const THREAD_LINK_LABELS: Record<ThreadHudGroupKey, string> = {
  attention: 'Needs card',
  working: 'Thread working',
  queued: 'Thread queued',
  blocked: 'Thread blocked',
  paused: 'Thread paused',
  completed: 'Thread done',
  ended: 'Thread failed'
};

const PRIORITY_LABELS: Record<number, string> = { 1: 'Urgent', 2: 'High', 3: 'Medium', 4: 'Low' };

function typeRank(type: string): number {
  const rank = STATE_TYPE_ORDER.indexOf(type);
  return rank === -1 ? STATE_TYPE_ORDER.length : rank;
}

function priorityRank(priority: number): number {
  return priority >= 1 && priority <= 4 ? priority : 5;
}

function compareIssues(a: LinearAssignedIssue, b: LinearAssignedIssue): number {
  return (
    priorityRank(a.priority) - priorityRank(b.priority) ||
    (Date.parse(b.updated_at) || 0) - (Date.parse(a.updated_at) || 0)
  );
}

export function groupLinearIssues(issues: readonly LinearAssignedIssue[]): LinearPaneGroup[] {
  const byKey = new Map<string, LinearPaneGroup>();
  for (const issue of issues) {
    const { type, name, position, color } = issue.state;
    const key = `${type}:${name.trim().toLowerCase()}`;
    const group = byKey.get(key);
    if (!group) {
      byKey.set(key, {
        key,
        label: name,
        type,
        position,
        color,
        fill: type === 'backlog' ? null : 0,
        issues: [issue]
      });
      continue;
    }
    group.position = Math.min(group.position, position);
    group.issues.push(issue);
  }

  const groups = [...byKey.values()].sort(
    (a, b) =>
      typeRank(a.type) - typeRank(b.type) ||
      a.type.localeCompare(b.type) ||
      a.position - b.position ||
      a.label.localeCompare(b.label)
  );
  const started = groups.filter((g) => g.type === 'started');
  started.forEach((group, index) => {
    // Later started states read as further along: half-filled first, three quarters last.
    group.fill = 0.5 + (started.length > 1 ? (0.25 * index) / (started.length - 1) : 0);
  });
  for (const group of groups) group.issues.sort(compareIssues);
  return groups;
}

function facetRefs(issue: LinearAssignedIssue, facet: LinearFacet): readonly LinearIssueRef[] {
  const { project } = issue;
  const refs = facet === 'projects' ? (project ? [project] : []) : (project?.initiatives ?? []);
  return refs.length > 0 ? refs : [NONE_REFS[facet]];
}

function matchesFacet(
  issue: LinearAssignedIssue,
  filters: LinearPaneFilters,
  facet: LinearFacet
): boolean {
  const selected = filters[facet];
  return (
    selected.length === 0 ||
    facetRefs(issue, facet).some((ref) => selected.some((s) => s.id === ref.id))
  );
}

export function filterLinearIssues(
  issues: readonly LinearAssignedIssue[],
  filters: LinearPaneFilters
): LinearAssignedIssue[] {
  return issues.filter(
    (issue) =>
      matchesFacet(issue, filters, 'projects') && matchesFacet(issue, filters, 'initiatives')
  );
}

function facetOptions(
  issues: readonly LinearAssignedIssue[],
  filters: LinearPaneFilters,
  facet: LinearFacet
): LinearFilterOption[] {
  const other: LinearFacet = facet === 'projects' ? 'initiatives' : 'projects';
  const byId = new Map<string, LinearFilterOption>();
  const option = ({ id, name }: LinearIssueRef) => {
    let found = byId.get(id);
    if (!found) {
      found = { id, name, count: 0, selected: false };
      byId.set(id, found);
    }
    return found;
  };

  for (const issue of issues) {
    const counted = matchesFacet(issue, filters, other);
    for (const ref of facetRefs(issue, facet)) {
      const entry = option(ref);
      if (counted) entry.count += 1;
    }
  }
  for (const ref of filters[facet]) option(ref).selected = true;

  // Never by count, so rows stay put while the user ticks them.
  return [...byId.values()].sort(
    (a, b) =>
      Number(a.id === LINEAR_NONE_ID) - Number(b.id === LINEAR_NONE_ID) ||
      a.name.localeCompare(b.name)
  );
}

export function buildLinearFilterOptions(
  issues: readonly LinearAssignedIssue[],
  filters: LinearPaneFilters
): Record<LinearFacet, LinearFilterOption[]> {
  return {
    projects: facetOptions(issues, filters, 'projects'),
    initiatives: facetOptions(issues, filters, 'initiatives')
  };
}

function parseRefs(value: unknown): LinearIssueRef[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((ref: unknown) =>
    typeof ref === 'object' &&
    ref &&
    'id' in ref &&
    typeof ref.id === 'string' &&
    'name' in ref &&
    typeof ref.name === 'string'
      ? [{ id: ref.id, name: ref.name }]
      : []
  );
}

/** Reads stored filters, dropping anything that isn't a well-formed ref. */
export function parseLinearFilters(value: unknown): LinearPaneFilters {
  const raw = typeof value === 'object' && value ? value : {};
  return {
    projects: parseRefs('projects' in raw ? raw.projects : null),
    initiatives: parseRefs('initiatives' in raw ? raw.initiatives : null)
  };
}

export function parseLinearAssigneeScope(value: unknown): LinearAssigneeScope {
  return value === 'all' ? 'all' : 'me';
}

export function toggleLinearFilter(
  filters: LinearPaneFilters,
  facet: LinearFacet,
  { id, name }: LinearIssueRef
): LinearPaneFilters {
  const selected = filters[facet];
  return {
    ...filters,
    [facet]: selected.some((s) => s.id === id)
      ? selected.filter((s) => s.id !== id)
      : [...selected, { id, name }]
  };
}

export function isLinearGroupExpanded(
  group: Pick<LinearPaneGroup, 'key' | 'type'>,
  overrides: Readonly<Record<string, boolean>>
): boolean {
  return overrides[group.key] ?? (group.type === 'started' || group.type === 'unstarted');
}

export function findLinearThreadLinks(
  tasks: readonly OrchTask[],
  identifier: string,
  cardTaskIds?: Readonly<Record<string, string>>
): LinearThreadLink[] {
  return tasks
    .filter((t) => t.work_key === identifier && holdsAssignment(t))
    .map((task) => {
      const state = classifyThreadGroup(task, cardTaskIds);
      return { task, state, label: THREAD_LINK_LABELS[state] };
    });
}

export function findLinearThreadLink(
  tasks: readonly OrchTask[],
  identifier: string,
  cardTaskIds?: Readonly<Record<string, string>>
): LinearThreadLink | null {
  const task = findAssignmentHolder(tasks, identifier);
  if (!task) return null;
  const state = classifyThreadGroup(task, cardTaskIds);
  return { task, state, label: THREAD_LINK_LABELS[state] };
}

function isOpenLinearStateType(stateType: string): boolean {
  const normalized = stateType.trim().toLowerCase();
  return normalized !== 'completed' && normalized !== 'canceled' && normalized !== 'cancelled';
}

export function summarizeIssueDependencies(
  issue: Pick<LinearAssignedIssue, 'identifier' | 'relations' | 'children'>
): IssueDependencySummary {
  const selfKey = issue.identifier.trim().toUpperCase();
  const blocks = new Set<string>();
  const blockedBy = new Set<string>();
  const related = new Set<string>();

  for (const rel of issue.relations ?? []) {
    const otherKey = rel.issue_identifier.trim().toUpperCase();
    if (!otherKey || otherKey === selfKey || !isOpenLinearStateType(rel.issue_state_type)) {
      continue;
    }
    const relType = rel.relation_type.trim().toLowerCase();
    if (relType === 'blocks') {
      if (rel.inverse) blockedBy.add(otherKey);
      else blocks.add(otherKey);
    } else if (relType === 'blocked_by') {
      if (rel.inverse) blocks.add(otherKey);
      else blockedBy.add(otherKey);
    } else if (relType === 'related') {
      related.add(otherKey);
    }
  }

  for (const child of issue.children ?? []) {
    const childKey = child.identifier.trim().toUpperCase();
    if (!childKey || childKey === selfKey || !isOpenLinearStateType(child.state_type)) {
      continue;
    }
    blockedBy.add(childKey);
  }

  const blockedByKeys = [...blockedBy];
  return {
    blocksCount: blocks.size,
    blockedByKeys,
    relatedKeys: [...related],
    isReady: blockedByKeys.length === 0
  };
}

export function linearPriorityLabel(
  issue: Pick<LinearAssignedIssue, 'priority' | 'priority_label'>
): string {
  if (!PRIORITY_LABELS[issue.priority]) return '';
  return issue.priority_label?.trim() || PRIORITY_LABELS[issue.priority];
}

export function formatLinearPillText(
  groups: readonly LinearPaneGroup[],
  loaded: boolean
): string {
  if (!loaded) return 'Linear';
  const total = groups.reduce((sum, g) => sum + g.issues.length, 0);
  const started = groups.find((g) => g.type === 'started');
  if (!started) return `${total} Linear`;
  return `${started.issues.length} ${started.label.toLowerCase()} · ${total} Linear`;
}

export function formatLinearAge(loadedAt: number, nowMs: number): string {
  if (loadedAt <= 0) return '';
  const label = formatThreadAge(
    { updated_at: new Date(loadedAt).toISOString(), created_at: '' },
    nowMs
  );
  return label === 'now' ? 'just now' : `${label} ago`;
}

/** The launcher's attach path takes a `LinearIssue`; the backend re-reads the body by identifier. */
export function toAttachableLinearIssue(issue: LinearAssignedIssue): LinearIssue {
  return {
    id: issue.id,
    identifier: issue.identifier,
    title: issue.title,
    url: issue.url,
    status: issue.state.name,
    priority: issue.priority,
    priority_label: linearPriorityLabel(issue),
    team: issue.team_key,
    updated_at: issue.updated_at
  };
}

/** Anything without a recognised `code`, including network failures, counts as `upstream`. */
export function parseLinearErrorCode(body: unknown): LinearAssignedErrorCode {
  const code = typeof body === 'object' && body && 'code' in body ? body.code : null;
  return code === 'not_configured' || code === 'auth' || code === 'rate_limited'
    ? code
    : 'upstream';
}
