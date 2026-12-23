import {
  deriveEmergingSubmoduleFromPath,
  matchPathToDomain,
  normalizeRepoRelativePath,
  resolveTaskRepoId
} from './repoDomainNetwork';
import { isReviewableTaskStatus } from './orchestratorReviewMeta';
import type {
  GitDiffFile,
  GitDiffResponse,
  OrchTask,
  ProjectRepoIndex,
  RepoDomainNode,
  RepoSubmodule
} from './types';

export type ChangeImpactState = 'added' | 'modified' | 'deleted';

export type ChangeImpactEdgeClass = 'co_changed' | 'one_hop' | 'untouched';

export interface SubmoduleChangeImpact {
  submoduleId: string;
  label: string;
  path: string;
  emerging: boolean;
  fileCount: number;
  additions: number;
  deletions: number;
  addedCount: number;
  modifiedCount: number;
  deletedCount: number;
  state: ChangeImpactState;
  files: GitDiffFile[];
}

export interface DomainChangeImpact {
  domainId: string;
  repoId: string;
  appId: string | null;
  fileCount: number;
  additions: number;
  deletions: number;
  addedCount: number;
  modifiedCount: number;
  deletedCount: number;
  state: ChangeImpactState;
  files: GitDiffFile[];
  submodules: Record<string, SubmoduleChangeImpact>;
  emergingSubmodules: SubmoduleChangeImpact[];
}

export interface RepoChangeImpactModel {
  repoId: string;
  repoName: string;
  taskId: string | null;
  title: string;
  branch: string | null;
  totalFiles: number;
  totalAdditions: number;
  totalDeletions: number;
  touchedDomainIds: string[];
  touchedAppIds: string[];
  totalDomains: number;
  byDomain: Record<string, DomainChangeImpact>;
  unmappedFiles: GitDiffFile[];
}

/**
 * Classify a git diff file status string into added, deleted, or modified.
 */
export function classifyDiffFileChangeKind(status: string): ChangeImpactState {
  const norm = status.trim().toUpperCase();
  if (norm === 'A' || norm === '?' || norm === '??' || norm === 'ADDED' || norm === 'UNTRACKED') {
    return 'added';
  }
  if (norm === 'D' || norm === 'DELETED') {
    return 'deleted';
  }
  return 'modified';
}

/**
 * Resolve an aggregate change state from per-kind file counts.
 * Only added -> 'added'; only deleted -> 'deleted'; otherwise 'modified'.
 */
export function resolveAggregateImpactState(
  addedCount: number,
  modifiedCount: number,
  deletedCount: number
): ChangeImpactState {
  if (addedCount > 0 && modifiedCount === 0 && deletedCount === 0) return 'added';
  if (deletedCount > 0 && addedCount === 0 && modifiedCount === 0) return 'deleted';
  return 'modified';
}

function normalizePosix(raw: string): string {
  return raw.trim().replace(/\\/g, '/').replace(/^\.\//, '').replace(/\/+$/, '');
}

/**
 * Match a repo-relative file path to the most specific submodule under a domain
 * by longest normalized `sub.path` prefix.
 */
export function matchFileToSubmodule(
  domain: RepoDomainNode,
  relPath: string
): RepoSubmodule | null {
  const cleanRel = normalizePosix(relPath);
  if (!cleanRel || domain.submodules.length === 0) return null;

  let best: RepoSubmodule | null = null;
  let bestLen = -1;
  for (const sub of domain.submodules) {
    const subPath = normalizePosix(sub.path);
    if (!subPath) continue;
    if (cleanRel === subPath || cleanRel.startsWith(`${subPath}/`)) {
      if (subPath.length > bestLen) {
        best = sub;
        bestLen = subPath.length;
      }
    }
  }
  return best;
}

function sortFilesByChurn(files: GitDiffFile[]): GitDiffFile[] {
  return files.slice().sort((a, b) => {
    const churnDiff = b.additions + b.deletions - (a.additions + a.deletions);
    if (churnDiff !== 0) return churnDiff;
    return a.path.localeCompare(b.path);
  });
}

function bumpCounters(
  target: {
    fileCount: number;
    additions: number;
    deletions: number;
    addedCount: number;
    modifiedCount: number;
    deletedCount: number;
    files: GitDiffFile[];
  },
  file: GitDiffFile,
  kind: ChangeImpactState
) {
  target.fileCount += 1;
  target.additions += Math.max(0, file.additions ?? 0);
  target.deletions += Math.max(0, file.deletions ?? 0);
  if (kind === 'added') target.addedCount += 1;
  else if (kind === 'deleted') target.deletedCount += 1;
  else target.modifiedCount += 1;
  target.files.push(file);
}

/**
 * Project a thread/worktree `GitDiffResponse` onto a `ProjectRepoIndex` to produce
 * per-domain and per-submodule blast-radius metrics with emerging new satellites.
 */
export function computeRepoChangeImpact(params: {
  index: ProjectRepoIndex;
  diff: GitDiffResponse;
  taskId?: string | null;
  title?: string;
  branch?: string | null;
}): RepoChangeImpactModel {
  const { index, diff } = params;
  const domainById = new Map<string, RepoDomainNode>();
  for (const d of index.domains) domainById.set(d.id, d);

  const byDomain: Record<string, DomainChangeImpact> = {};
  const unmappedFiles: GitDiffFile[] = [];
  const touchedAppSet = new Set<string>();
  let totalAdditions = 0;
  let totalDeletions = 0;

  for (const file of diff.files ?? []) {
    totalAdditions += Math.max(0, file.additions ?? 0);
    totalDeletions += Math.max(0, file.deletions ?? 0);

    const normalized =
      normalizeRepoRelativePath(file.path, index.repo_path, diff.repo_root) ??
      normalizePosix(file.path);
    const domainId = matchPathToDomain(index.domains, normalized);
    if (!domainId) {
      unmappedFiles.push(file);
      continue;
    }
    const domain = domainById.get(domainId);
    if (!domain) {
      unmappedFiles.push(file);
      continue;
    }

    let domainImpact = byDomain[domainId];
    if (!domainImpact) {
      domainImpact = {
        domainId,
        repoId: index.project_id,
        appId: domain.app_id ?? null,
        fileCount: 0,
        additions: 0,
        deletions: 0,
        addedCount: 0,
        modifiedCount: 0,
        deletedCount: 0,
        state: 'modified',
        files: [],
        submodules: {},
        emergingSubmodules: []
      };
      byDomain[domainId] = domainImpact;
    }
    if (domain.app_id) touchedAppSet.add(domain.app_id);

    const kind = classifyDiffFileChangeKind(file.status);
    bumpCounters(domainImpact, file, kind);

    const matchedSub = matchFileToSubmodule(domain, normalized);
    if (matchedSub) {
      let subImpact = domainImpact.submodules[matchedSub.id];
      if (!subImpact) {
        subImpact = {
          submoduleId: matchedSub.id,
          label: matchedSub.label,
          path: matchedSub.path,
          emerging: false,
          fileCount: 0,
          additions: 0,
          deletions: 0,
          addedCount: 0,
          modifiedCount: 0,
          deletedCount: 0,
          state: 'modified',
          files: []
        };
        domainImpact.submodules[matchedSub.id] = subImpact;
      }
      bumpCounters(subImpact, file, kind);
    } else if (kind === 'added') {
      const emerging = deriveEmergingSubmoduleFromPath(domain, normalized);
      if (emerging) {
        let emImpact = domainImpact.submodules[emerging.id];
        if (!emImpact) {
          emImpact = {
            submoduleId: emerging.id,
            label: emerging.label,
            path: emerging.path,
            emerging: true,
            fileCount: 0,
            additions: 0,
            deletions: 0,
            addedCount: 0,
            modifiedCount: 0,
            deletedCount: 0,
            state: 'added',
            files: []
          };
          domainImpact.submodules[emerging.id] = emImpact;
          domainImpact.emergingSubmodules.push(emImpact);
        }
        bumpCounters(emImpact, file, kind);
      }
    }
  }

  for (const domainImpact of Object.values(byDomain)) {
    domainImpact.state = resolveAggregateImpactState(
      domainImpact.addedCount,
      domainImpact.modifiedCount,
      domainImpact.deletedCount
    );
    domainImpact.files = sortFilesByChurn(domainImpact.files);
    for (const subImpact of Object.values(domainImpact.submodules)) {
      subImpact.state = resolveAggregateImpactState(
        subImpact.addedCount,
        subImpact.modifiedCount,
        subImpact.deletedCount
      );
      subImpact.files = sortFilesByChurn(subImpact.files);
    }
    domainImpact.emergingSubmodules.sort((a, b) => {
      const churnDiff = b.additions + b.deletions - (a.additions + a.deletions);
      if (churnDiff !== 0) return churnDiff;
      return a.label.localeCompare(b.label);
    });
  }

  return {
    repoId: index.project_id,
    repoName: index.repo_name,
    taskId: params.taskId ?? null,
    title: params.title?.trim() || params.branch?.trim() || diff.branch?.trim() || 'Change Impact',
    branch: params.branch ?? diff.branch ?? null,
    totalFiles: (diff.files ?? []).length,
    totalAdditions,
    totalDeletions,
    touchedDomainIds: Object.keys(byDomain),
    touchedAppIds: Array.from(touchedAppSet),
    totalDomains: index.domains.length,
    byDomain,
    unmappedFiles: sortFilesByChurn(unmappedFiles)
  };
}

/**
 * Classify a graph edge for Change Impact blast-radius rendering.
 */
export function classifyChangeImpactEdge(
  edge: { from: string; to: string; repoId?: string },
  impact: RepoChangeImpactModel | null
): ChangeImpactEdgeClass {
  if (!impact) return 'untouched';
  if (edge.repoId && edge.repoId !== impact.repoId) return 'untouched';
  const fromHit = Boolean(impact.byDomain[edge.from]);
  const toHit = Boolean(impact.byDomain[edge.to]);
  if (fromHit && toHit) return 'co_changed';
  if (fromHit || toHit) return 'one_hop';
  return 'untouched';
}

function repoBasename(p: string): string {
  const clean = normalizePosix(p);
  const idx = clean.lastIndexOf('/');
  return idx >= 0 ? clean.slice(idx + 1).toLowerCase() : clean.toLowerCase();
}

/**
 * Resolve the matching `ProjectRepoIndex` for a task and/or its diff response.
 */
export function resolveIndexForTaskDiff(
  task: OrchTask | null,
  diff: GitDiffResponse | null,
  indexes: readonly ProjectRepoIndex[]
): ProjectRepoIndex | null {
  if (indexes.length === 0) return null;
  if (task) {
    const repoId = resolveTaskRepoId(task, indexes);
    if (repoId) {
      const match = indexes.find((idx) => idx.project_id === repoId);
      if (match) return match;
    }
  }
  const root = diff?.repo_root ? normalizePosix(diff.repo_root).toLowerCase() : '';
  if (root) {
    const exact = indexes.find((idx) => normalizePosix(idx.repo_path).toLowerCase() === root);
    if (exact) return exact;
    const wtMarker = '/worktrees/';
    const wtIdx = root.indexOf(wtMarker);
    if (wtIdx >= 0) {
      const slug = root.slice(wtIdx + wtMarker.length).split('/')[0];
      if (slug) {
        const bySlug = indexes.find(
          (idx) => idx.repo_name.toLowerCase() === slug || repoBasename(idx.repo_path) === slug
        );
        if (bySlug) return bySlug;
      }
    }
    const rootBase = repoBasename(root);
    if (rootBase) {
      const byBase = indexes.find(
        (idx) =>
          idx.repo_name.toLowerCase() === rootBase || repoBasename(idx.repo_path) === rootBase
      );
      if (byBase) return byBase;
    }
  }
  return null;
}

function impactTaskPriority(task: OrchTask): number {
  if (isReviewableTaskStatus(task.status) && !task.acknowledged_at) return 0;
  if (task.status === 'running' || task.status === 'shipping') return 1;
  if (task.status === 'needs_decision' || task.status === 'needs_approval') return 2;
  return 3;
}

/**
 * Select tasks eligible for the main Graph canvas Change Impact picker:
 * matched to an indexed repo, has a branch or worktree, not merged, and not failed/cancelled.
 * Ordered: pending review first, then running, then waiting, then remaining by `updated_at` desc.
 */
export function selectImpactEligibleTasks(
  tasks: readonly OrchTask[],
  indexes: readonly ProjectRepoIndex[]
): OrchTask[] {
  if (indexes.length === 0) return [];
  return tasks
    .filter((task) => {
      if (task.merged_at) return false;
      if (task.status === 'failed' || task.status === 'cancelled') return false;
      if (!task.worktree_path && !task.branch) return false;
      return resolveTaskRepoId(task, indexes) !== null;
    })
    .sort((a, b) => {
      const pa = impactTaskPriority(a);
      const pb = impactTaskPriority(b);
      if (pa !== pb) return pa - pb;
      const ta = Date.parse(a.updated_at) || 0;
      const tb = Date.parse(b.updated_at) || 0;
      return tb - ta;
    });
}
