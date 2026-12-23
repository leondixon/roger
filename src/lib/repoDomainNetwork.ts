import type {
  OrchTask,
  OrchestratorCanvasMode,
  ProjectRepoIndex,
  RepoAppNode,
  RepoDomainEdge,
  RepoDomainNode,
  ToolCallRecord
} from './types';

export type DomainRelevanceTier = 'active' | 'owned' | 'neighbor' | 'dormant';
export type DomainActionKind = 'read' | 'edit' | 'exec';
export type SynapseActivityKind = 'read' | 'edit';
export type SynapseState = 'idle' | 'warm' | 'firing';
export type RepoViewFilter = 'auto' | 'all' | string;
export type AppViewFilter = 'all' | string;
export type OrbitViewMode = 'orbit' | 'orbit25' | 'orbit25light';
export type RepoNetworkViewMode = 'board' | 'graph' | OrbitViewMode;
export type ThreadHoverSource = 'dock' | 'canvas' | 'inspector';
export type BoardIsolationMode = 'edited' | 'touched_fallback' | 'none';

export const REPO_NETWORK_VIEW_MODE_STORAGE_KEY = 'roger.repoNetworkViewMode';

export const ORBIT_STYLE_STORAGE_KEY = 'roger.orbitStyle';

export const ORBIT_STYLES: readonly { mode: OrbitViewMode; label: string; hint: string }[] = [
  { mode: 'orbit', label: 'Classic Orbit', hint: 'Roger with the working crew around him' },
  { mode: 'orbit25', label: '2.5D Orbit', hint: 'Your repos as planets, with every thread' },
  { mode: 'orbit25light', label: '2.5D Light', hint: 'Smaller and calmer, only what needs you' }
];

const VIEW_MODES: readonly RepoNetworkViewMode[] = [
  'board',
  'graph',
  ...ORBIT_STYLES.map((style) => style.mode)
];

function readStoredViewMode(storageKey: string): RepoNetworkViewMode | null {
  try {
    if (typeof localStorage === 'undefined') return null;
    const raw = localStorage.getItem(storageKey);
    return VIEW_MODES.find((mode) => mode === raw) ?? null;
  } catch {
    return null;
  }
}

export function loadRepoNetworkViewMode(
  storageKey = REPO_NETWORK_VIEW_MODE_STORAGE_KEY
): RepoNetworkViewMode {
  return readStoredViewMode(storageKey) ?? 'board';
}

export function saveRepoNetworkViewMode(
  mode: RepoNetworkViewMode,
  storageKey = REPO_NETWORK_VIEW_MODE_STORAGE_KEY
): void {
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.setItem(storageKey, VIEW_MODES.includes(mode) ? mode : 'board');
  } catch {
    // ignore storage errors
  }
}

export function knownCanvasMode(raw: string): OrchestratorCanvasMode {
  return ORBIT_STYLES.find((style) => style.mode === raw)?.mode ?? 'network';
}

export function resolveInitialViewMode(
  preferred?: OrchestratorCanvasMode,
  storageKey = REPO_NETWORK_VIEW_MODE_STORAGE_KEY
): RepoNetworkViewMode {
  const stored = readStoredViewMode(storageKey);
  if (stored) return stored;
  return preferred && preferred !== 'network' ? preferred : 'board';
}

export function isOrbitViewMode(mode: RepoNetworkViewMode): mode is OrbitViewMode {
  return ORBIT_STYLES.some((style) => style.mode === mode);
}

export function isOrbit25ViewMode(mode: RepoNetworkViewMode): boolean {
  return mode === 'orbit25' || mode === 'orbit25light';
}

export function loadOrbitStyle(storageKey = ORBIT_STYLE_STORAGE_KEY): OrbitViewMode {
  const stored = readStoredViewMode(storageKey);
  return stored && isOrbitViewMode(stored) ? stored : 'orbit';
}

export function viewModeForCanvasSetting(
  setting: OrchestratorCanvasMode,
  current: RepoNetworkViewMode
): RepoNetworkViewMode {
  if (setting !== 'network') return setting;
  return isOrbitViewMode(current) ? 'board' : current;
}

export type GraphZoomLod = 'overview' | 'mid' | 'detail';

export const GRAPH_LOD_OVERVIEW_THRESHOLD = 0.55;
export const GRAPH_LOD_DETAIL_THRESHOLD = 1.15;
export const GRAPH_LOD_HYSTERESIS = 0.03;

/**
 * Resolve discrete Graph View level-of-detail tier from zoom scale with optional
 * hysteresis to prevent visual flapping when pinching across a boundary.
 */
export function resolveGraphZoomLod(scale: number, prevLod?: GraphZoomLod): GraphZoomLod {
  if (prevLod === 'overview') {
    if (scale < GRAPH_LOD_OVERVIEW_THRESHOLD + GRAPH_LOD_HYSTERESIS) return 'overview';
    return scale >= GRAPH_LOD_DETAIL_THRESHOLD ? 'detail' : 'mid';
  }
  if (prevLod === 'detail') {
    if (scale >= GRAPH_LOD_DETAIL_THRESHOLD - GRAPH_LOD_HYSTERESIS) return 'detail';
    return scale < GRAPH_LOD_OVERVIEW_THRESHOLD ? 'overview' : 'mid';
  }
  if (scale < GRAPH_LOD_OVERVIEW_THRESHOLD) return 'overview';
  if (scale >= GRAPH_LOD_DETAIL_THRESHOLD) return 'detail';
  return 'mid';
}

/**
 * Map a domain-canvas repo view filter to the Orchestrator launcher pill's target work project ID.
 * Selecting a specific repository targets that repo; 'auto' and 'all' return `null` (Auto).
 */
export function resolveLauncherProjectForRepoFilter(
  filter: RepoViewFilter,
  knownProjectIds?: readonly string[]
): string | null {
  if (!filter || filter === 'auto' || filter === 'all') return null;
  if (knownProjectIds && !knownProjectIds.includes(filter)) return null;
  return filter;
}

export interface LiveSynapseTransition {
  from: string;
  to: string;
  kind: SynapseActivityKind;
  taskIds: string[];
  count: number;
}

export interface DomainRecentAction {
  taskId: string;
  kind: DomainActionKind;
  label: string;
  path: string | null;
}

export interface DomainEmergingItem {
  id: string;
  label: string;
  path: string;
  fileCount: number;
  files: string[];
  taskIds: string[];
}

export interface DomainActivityState {
  domainId: string;
  /** Tasks whose crew robot is currently stationed at this domain (latest touched domain). */
  stationedTaskIds: string[];
  /** All active/waiting tasks that have read or edited files in this domain. */
  touchedByTaskIds: string[];
  /** Tasks that performed edits or have worktree modified files in this domain. */
  editingTaskIds: string[];
  reads: number;
  edits: number;
  execs: number;
  opsCount: number;
  /** Normalized heat intensity in [0, 1]. */
  heat: number;
  /** Approximate activity intensity per minute (display metric). */
  opsPerMin: number;
  touchedFiles: string[];
  /** Newly added sub-modules / integrations / files currently being created under this domain. */
  emergingSubmodules: DomainEmergingItem[];
  recentActions: DomainRecentAction[];
  /** True when 2+ parallel threads touch/edit the same domain boundary. */
  overlapRisk: boolean;
  overlapTaskIds: string[];
}

export interface RepoDomainView {
  node: RepoDomainNode;
  repoId: string;
  repoName: string;
  appId: string | null;
  appLabel: string | null;
  tier: DomainRelevanceTier;
  relevanceScore: number;
  activity: DomainActivityState;
  connectedDomainIds: string[];
}

export interface PositionedDomainNode {
  view: RepoDomainView;
  x: number;
  y: number;
  width: number;
  height: number;
  hasLeftEdge?: boolean;
  hasRightEdge?: boolean;
  zoneKey?: string;
}

export interface PositionedDomainEdge {
  id: string;
  from: string;
  to: string;
  repoId?: string;
  label: string;
  kind: string;
  path: string;
  active: boolean;
  synapseState: SynapseState;
  activityKind: SynapseActivityKind | null;
  overlapRisk: boolean;
  taskIds: string[];
  transient?: boolean;
}

export interface PositionedColumnLabel {
  id: string;
  repoId: string;
  label: string;
  x: number;
  y: number;
  domainIds?: string[];
}

export interface PositionedRepoZone {
  repoId: string;
  repoName: string;
  zoneKind?: 'repo' | 'app';
  appId?: string | null;
  appKind?: string | null;
  runtime?: string | null;
  primary?: boolean;
  architectureSummary: string;
  isActive: boolean;
  activeTaskCount: number;
  overlapCount: number;
  totalReads: number;
  totalEdits: number;
  totalDomains: number;
  focusedDomains: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PositionedCrossRepoBridge {
  id: string;
  fromRepoId: string;
  fromDomainId: string;
  fromLabel: string;
  toRepoId: string;
  toDomainId: string;
  toLabel: string;
  reason: string;
  path: string;
  active: boolean;
}

export interface RepoGraphLayout {
  width: number;
  height: number;
  nodes: PositionedDomainNode[];
  edges: PositionedDomainEdge[];
  columnLabels: PositionedColumnLabel[];
}

export interface UnifiedCanvasLayout {
  width: number;
  height: number;
  zones: PositionedRepoZone[];
  nodes: PositionedDomainNode[];
  edges: PositionedDomainEdge[];
  columnLabels: PositionedColumnLabel[];
  bridges: PositionedCrossRepoBridge[];
}

export interface BoardThreadIsolation {
  /** True only when a hovered thread matched at least one visible domain on the Board. */
  active: boolean;
  /** 'edited' when matching edited domains, 'touched_fallback' when falling back to read/stationed domains, 'none' when inactive or 0 matches. */
  mode: BoardIsolationMode;
  taskId: string | null;
  visibleDomainKeys: Set<string>;
  editedDomainKeys: Set<string>;
  visibleNodes: PositionedDomainNode[];
  visibleEdgeIds: Set<string>;
  visibleBridgeIds: Set<string>;
  visibleZoneKeys: Set<string>;
  visibleColumnLabelIds: Set<string>;
  visibleCountByZoneKey: Record<string, number>;
}

export interface PositionedSubdomainSatellite {
  id: string;
  parentDomainId: string;
  repoId: string;
  label: string;
  path: string;
  fileCount: number;
  emerging: boolean;
  cx: number;
  cy: number;
  radius: number;
  angle: number;
  labelAlign: 'left' | 'right' | 'center';
  spokePath: string;
}

export interface PositionedGraphHubNode {
  view: RepoDomainView;
  cx: number;
  cy: number;
  hubRadius: number;
  orbitRadius: number;
  clusterRadius: number;
  x: number;
  y: number;
  width: number;
  height: number;
  satellites: PositionedSubdomainSatellite[];
}

export interface PositionedGraphEdge extends PositionedDomainEdge {
  labelX: number;
  labelY: number;
}

export interface RepoObsidianGraphLayout {
  width: number;
  height: number;
  hubs: PositionedGraphHubNode[];
  edges: PositionedGraphEdge[];
}

export interface UnifiedObsidianCanvasLayout {
  width: number;
  height: number;
  zones: PositionedRepoZone[];
  hubs: PositionedGraphHubNode[];
  edges: PositionedGraphEdge[];
  bridges: PositionedCrossRepoBridge[];
}

export interface CrossRepoBridge {
  id: string;
  fromRepoId: string;
  fromDomainId: string;
  fromLabel: string;
  toRepoId: string;
  toDomainId: string;
  toLabel: string;
  reason: string;
}

export interface RepoNetworkFrame {
  index: ProjectRepoIndex;
  isActive: boolean;
  activeTaskIds: string[];
  selectedAppId: string | null;
  visibleDomains: RepoDomainView[];
  dormantDomains: RepoDomainView[];
  allDomains: RepoDomainView[];
  allEdges: RepoDomainEdge[];
  visibleEdges: RepoDomainEdge[];
  liveTransitions: LiveSynapseTransition[];
  overlapCount: number;
  totalReads: number;
  totalEdits: number;
}

export interface RepoNetworkModel {
  mode: 'resting' | 'single' | 'multi';
  frames: RepoNetworkFrame[];
  bridges: CrossRepoBridge[];
  totalActiveThreads: number;
  totalOverlapDomains: number;
  unmappedTaskIds: string[];
}

export interface LiveTaskActivityInput {
  activity?: string;
  toolCalls?: readonly ToolCallRecord[];
  modifiedFiles?: readonly string[];
  addedFiles?: readonly string[];
}

const LAYER_ORDER: Record<string, number> = {
  ui: 0,
  api: 1,
  core: 2,
  data: 3,
  infra: 4,
  tools: 5,
  docs: 6
};

export const LAYER_LABELS: Readonly<Record<string, string>> = {
  ui: 'Interface',
  api: 'API & Integrations',
  core: 'Core',
  data: 'Data & State',
  infra: 'Infra & Shell',
  tools: 'Tests & Tooling',
  docs: 'Docs'
};

/** Normalize a file path into a repo-relative POSIX path when possible. */
export function normalizeRepoRelativePath(
  rawPath: string,
  repoPath?: string | null,
  worktreePath?: string | null
): string | null {
  let clean = rawPath.trim().replace(/^["'`]|["'`]$/g, '').replace(/\\/g, '/');
  if (!clean || clean.includes('\n') || clean.startsWith('http://') || clean.startsWith('https://')) {
    return null;
  }
  // Strip trailing line/column suffixes like `:42:10` or `#L10-L20`
  clean = clean.replace(/#L\d+(?:-L?\d+)?$/i, '').replace(/:\d+(?::\d+)?$/, '');

  const prefixes = [worktreePath, repoPath]
    .filter((p): p is string => Boolean(p && p.trim()))
    .map((p) => p.trim().replace(/\\/g, '/').replace(/\/+$/, ''));

  for (const prefix of prefixes) {
    if (clean === prefix) return '';
    if (clean.startsWith(`${prefix}/`)) {
      return clean.slice(prefix.length + 1);
    }
  }

  // Handle common worktree paths even if worktreePath wasn't passed verbatim
  const wtMarker = '/worktrees/';
  const wtIdx = clean.indexOf(wtMarker);
  if (wtIdx >= 0) {
    // /.../worktrees/<repo>/<branch>/<rel-path>
    const after = clean.slice(wtIdx + wtMarker.length);
    const segs = after.split('/');
    if (segs.length >= 3) {
      return segs.slice(2).join('/');
    }
  }

  if (clean.startsWith('./')) {
    clean = clean.slice(2);
  }
  // Reject arbitrary unrelated absolute system paths (e.g. /usr/bin/..., /tmp/...)
  if (clean.startsWith('/')) {
    return null;
  }
  return clean;
}

export function matchGlob(pattern: string, relPath: string): boolean {
  const pat = pattern.trim().replace(/^\.\//, '');
  if (!pat) return false;
  if (pat === '*' || pat === '**' || pat === '**/*') return true;
  if (pat.endsWith('/**')) {
    const clean = pat.slice(0, -3).replace(/\/+$/, '');
    return relPath === clean || relPath.startsWith(`${clean}/`);
  }
  if (pat.endsWith('/*')) {
    const clean = pat.slice(0, -2).replace(/\/+$/, '');
    if (!relPath.startsWith(`${clean}/`)) return false;
    return !relPath.slice(clean.length + 1).includes('/');
  }
  if (pat.endsWith('/')) {
    return relPath.startsWith(pat);
  }
  if (!pat.includes('*')) {
    return relPath === pat || relPath.startsWith(`${pat}/`);
  }
  const parts = pat.split('*').filter(Boolean);
  let cursor = relPath;
  for (const part of parts) {
    const idx = cursor.indexOf(part);
    if (idx < 0) return false;
    cursor = cursor.slice(idx + part.length);
  }
  return true;
}

function globSpecificity(pattern: string): number {
  const trimmed = pattern.trim().replace(/\/\*\*$/, '').replace(/\/\*$/, '');
  const segs = trimmed.split('/').filter(Boolean).length;
  return segs * 100 + trimmed.length;
}

export function matchPathToDomain(
  domains: readonly RepoDomainNode[],
  relPath: string
): string | null {
  const normalized = relPath.trim().replace(/\\/g, '/').replace(/^\.\//, '');
  if (!normalized) return null;
  let bestId: string | null = null;
  let bestScore = -1;
  for (const domain of domains) {
    for (const glob of domain.globs) {
      if (matchGlob(glob, normalized)) {
        const score = globSpecificity(glob);
        if (score > bestScore) {
          bestScore = score;
          bestId = domain.id;
        }
      }
    }
  }
  return bestId;
}

export function classifyToolCallAction(tc: ToolCallRecord): DomainActionKind {
  if (tc.diff && tc.diff.trim().length > 0) return 'edit';
  const text = `${tc.kind} ${tc.title}`.toLowerCase();
  if (
    /\b(edit|write|create|patch|replace|modify|delete|remove|apply|save|update_file|write_file|edit_file|multi_replace)\b/.test(
      text
    )
  ) {
    return 'edit';
  }
  if (/\b(bash|shell|command|run_command|exec|terminal|cargo|bun|npm|pytest|git)\b/.test(text)) {
    return 'exec';
  }
  return 'read';
}

export function isFileCreationToolCall(tc: ToolCallRecord): boolean {
  if (tc.diff && (tc.diff.includes('--- /dev/null') || tc.diff.includes('new file mode'))) {
    return true;
  }
  const text = `${tc.kind} ${tc.title}`.toLowerCase();
  return /\b(write_file|write_to_file|create_file|create|new_file|add_file)\b/.test(text);
}

const SPECIAL_BRAND_LABELS: Readonly<Record<string, string>> = {
  github: 'GitHub',
  gitlab: 'GitLab',
  openai: 'OpenAI',
  oauth: 'OAuth',
  graphql: 'GraphQL',
  postgres: 'Postgres',
  postgresql: 'PostgreSQL',
  sqlite: 'SQLite',
  mcp: 'MCP',
  http: 'HTTP',
  api: 'API',
  sdk: 'SDK',
  cli: 'CLI',
  ui: 'UI',
  ws: 'WebSocket',
  jira: 'Jira',
  linear: 'Linear',
  slack: 'Slack',
  stripe: 'Stripe',
  notion: 'Notion',
  discord: 'Discord',
  sentry: 'Sentry',
  vercel: 'Vercel',
  figma: 'Figma'
};

function formatEmergingLabel(rawName: string): string {
  const noExt = rawName.replace(/\.[a-z0-9]{1,8}$/i, '');
  // Split camelCase, snake_case, kebab-case, and dot-separated names
  const words = noExt
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .split(/[-_.\s]+/)
    .filter(Boolean);
  if (words.length === 0) return rawName;
  return words
    .map((w) => {
      const lower = w.toLowerCase();
      if (SPECIAL_BRAND_LABELS[lower]) return SPECIAL_BRAND_LABELS[lower];
      return lower.charAt(0).toUpperCase() + lower.slice(1);
    })
    .join(' ');
}

/**
 * Derive a clean emerging child item (new subfolder/integration or new file) under a domain node.
 * Returns `null` for generic barrel files or already-indexed existing submodules/entry points.
 */
export function deriveEmergingSubmoduleFromPath(
  domain: RepoDomainNode,
  relPath: string
): { id: string; label: string; path: string } | null {
  const cleanRel = relPath.trim().replace(/\\/g, '/').replace(/^\.\//, '');
  if (!cleanRel) return null;

  // Find the most specific matching glob prefix for this domain
  let matchedPrefix = '';
  let bestSpec = -1;
  for (const g of domain.globs) {
    if (matchGlob(g, cleanRel)) {
      const spec = globSpecificity(g);
      if (spec > bestSpec) {
        bestSpec = spec;
        matchedPrefix = g
          .trim()
          .replace(/^\.\//, '')
          .replace(/\/\*\*$/, '')
          .replace(/\/\*$/, '')
          .replace(/\/+$/, '');
      }
    }
  }

  const remainder =
    matchedPrefix && cleanRel.startsWith(`${matchedPrefix}/`)
      ? cleanRel.slice(matchedPrefix.length + 1)
      : cleanRel;
  if (!remainder) return null;

  const existingSubPaths = new Set(domain.submodules.map((s) => s.path.toLowerCase()));
  const existingEntries = new Set(domain.entry_points.map((e) => e.toLowerCase()));

  const slashIdx = remainder.indexOf('/');
  if (slashIdx > 0) {
    const childDir = remainder.slice(0, slashIdx);
    const fullPath = matchedPrefix ? `${matchedPrefix}/${childDir}` : childDir;
    // If this subfolder already existed in the cached index, only surface if a distinctly named new file was added inside it
    if (existingSubPaths.has(fullPath.toLowerCase())) {
      const leafFile = remainder.split('/').pop() ?? '';
      const lowerLeaf = leafFile.toLowerCase();
      if (
        !leafFile ||
        existingEntries.has(cleanRel.toLowerCase()) ||
        /^(mod|index|lib|main|types|utils|helpers)\.[a-z0-9]+$/i.test(lowerLeaf) ||
        lowerLeaf.endsWith('.md')
      ) {
        return null;
      }
      return {
        id: `${domain.id}:add:${cleanRel.toLowerCase()}`,
        label: formatEmergingLabel(leafFile),
        path: cleanRel
      };
    }
    return {
      id: `${domain.id}:add:${fullPath.toLowerCase()}`,
      label: formatEmergingLabel(childDir),
      path: fullPath
    };
  }

  const lowerFile = remainder.toLowerCase();
  if (
    existingEntries.has(cleanRel.toLowerCase()) ||
    /^(mod|index|lib|main|types)\.[a-z0-9]+$/i.test(lowerFile) ||
    lowerFile.endsWith('.md')
  ) {
    return null;
  }

  return {
    id: `${domain.id}:add:${cleanRel.toLowerCase()}`,
    label: formatEmergingLabel(remainder),
    path: cleanRel
  };
}

function collectStringsFromInput(input: unknown, out: string[], depth = 0) {
  if (depth > 3 || input == null) return;
  if (typeof input === 'string') {
    out.push(input);
    return;
  }
  if (Array.isArray(input)) {
    for (const item of input.slice(0, 12)) {
      collectStringsFromInput(item, out, depth + 1);
    }
    return;
  }
  if (typeof input === 'object') {
    const obj = input as Record<string, unknown>;
    const pathKeys = [
      'path',
      'Path',
      'file_path',
      'filePath',
      'TargetFile',
      'AbsolutePath',
      'DirectoryPath',
      'SearchPath',
      'files',
      'paths',
      'command',
      'CommandLine',
      'cmd'
    ];
    for (const key of pathKeys) {
      if (key in obj) {
        collectStringsFromInput(obj[key], out, depth + 1);
      }
    }
  }
}

const PATH_TOKEN_RE = /(?:\/[A-Za-z0-9._@/-]+|(?:[A-Za-z0-9._-]+\/)+[A-Za-z0-9._-]+)/g;

/** Extract candidate repo-relative paths from a single tool call. */
export function extractPathsFromToolCall(
  tc: ToolCallRecord,
  repoPath?: string | null,
  worktreePath?: string | null
): string[] {
  const rawCandidates: string[] = [];
  collectStringsFromInput(tc.input, rawCandidates);
  if (tc.title) rawCandidates.push(tc.title);
  if (tc.diff) {
    for (const line of tc.diff.split('\n').slice(0, 40)) {
      const m = line.match(/^(?:\+\+\+ b\/|diff --git a\/\S+ b\/)(.+)$/);
      if (m?.[1]) rawCandidates.push(m[1].trim());
    }
  }

  const found = new Set<string>();
  for (const raw of rawCandidates) {
    const trimmed = raw.trim();
    const isLikelySinglePath = !/\s/.test(trimmed) || trimmed.startsWith('/');
    if (isLikelySinglePath) {
      const direct = normalizeRepoRelativePath(trimmed, repoPath, worktreePath);
      if (direct && (direct.includes('/') || /\.[a-z0-9]{1,6}$/i.test(direct))) {
        found.add(direct);
        continue;
      }
    }
    const matches = raw.match(PATH_TOKEN_RE);
    if (matches) {
      for (const token of matches.slice(0, 8)) {
        const rel = normalizeRepoRelativePath(token, repoPath, worktreePath);
        if (rel && rel.length >= 2 && !rel.startsWith('api/')) {
          found.add(rel);
        }
      }
    }
  }
  return Array.from(found);
}

/** Fallback text heuristic when a newly started task hasn't emitted a file path yet. */
export function inferDomainFromTaskText(
  domains: readonly RepoDomainNode[],
  task: Pick<OrchTask, 'title' | 'goal' | 'current_activity'>
): string | null {
  if (domains.length === 0) return null;
  const haystack = `${task.current_activity ?? ''} ${task.title} ${task.goal.slice(0, 320)}`.toLowerCase();
  let bestId: string | null = null;
  let bestScore = 0;

  for (const d of domains) {
    let score = 0;
    const labelTokens = d.label
      .toLowerCase()
      .split(/[^a-z0-9]+/)
      .filter((t) => t.length >= 3);
    for (const tok of labelTokens) {
      if (haystack.includes(tok)) score += 3;
    }
    const idTokens = d.id.split('-').filter((t) => t.length >= 3);
    for (const tok of idTokens) {
      if (haystack.includes(tok)) score += 2;
    }
    for (const entry of d.entry_points) {
      const file = entry.split('/').pop()?.toLowerCase();
      if (file && file.length >= 5 && haystack.includes(file)) score += 5;
    }
    if (score > bestScore) {
      bestScore = score;
      bestId = d.id;
    }
  }

  return bestId ?? domains[0].id;
}

function emptyActivity(domainId: string): DomainActivityState {
  return {
    domainId,
    stationedTaskIds: [],
    touchedByTaskIds: [],
    editingTaskIds: [],
    reads: 0,
    edits: 0,
    execs: 0,
    opsCount: 0,
    heat: 0,
    opsPerMin: 0,
    touchedFiles: [],
    emergingSubmodules: [],
    recentActions: [],
    overlapRisk: false,
    overlapTaskIds: []
  };
}

function isLiveTask(task: OrchTask): boolean {
  return task.status === 'running';
}

function isOverlapEligibleTask(task: OrchTask): boolean {
  return (
    task.status === 'running' ||
    task.status === 'needs_decision' ||
    task.status === 'needs_approval'
  );
}

/** Resolve which indexed project a task belongs to (explicit project_id, then path match). */
export function resolveTaskRepoId(
  task: OrchTask,
  indexes: readonly ProjectRepoIndex[]
): string | null {
  if (task.project_id && indexes.some((idx) => idx.project_id === task.project_id)) {
    return task.project_id;
  }
  if (task.worktree_path) {
    const wtNorm = task.worktree_path.replace(/\\/g, '/').toLowerCase();
    for (const idx of indexes) {
      const nameSlug = idx.repo_name.toLowerCase();
      if (wtNorm.includes(`/worktrees/${nameSlug}/`)) {
        return idx.project_id;
      }
    }
  }
  return null;
}

function computeCrossRepoBridges(frames: readonly RepoNetworkFrame[]): CrossRepoBridge[] {
  if (frames.length < 2) return [];
  const bridges: CrossRepoBridge[] = [];
  const seenPairs = new Set<string>();

  const bridgeKeywords = [
    'skills',
    'mcp',
    'api',
    'integrations',
    'payments',
    'billing',
    'auth',
    'agents',
    'webhooks',
    'contracts',
    'shared',
    'sdk'
  ];

  for (let i = 0; i < frames.length; i++) {
    for (let j = i + 1; j < frames.length; j++) {
      const a = frames[i];
      const b = frames[j];

      let matchedBridge: CrossRepoBridge | null = null;
      for (const da of a.allDomains) {
        const tokA = `${da.node.id} ${da.node.label}`.toLowerCase();
        for (const db of b.allDomains) {
          const tokB = `${db.node.id} ${db.node.label}`.toLowerCase();
          for (const kw of bridgeKeywords) {
            if (tokA.includes(kw) && tokB.includes(kw)) {
              matchedBridge = {
                id: `${a.index.project_id}:${da.node.id}->${b.index.project_id}:${db.node.id}`,
                fromRepoId: a.index.project_id,
                fromDomainId: da.node.id,
                fromLabel: da.node.label,
                toRepoId: b.index.project_id,
                toDomainId: db.node.id,
                toLabel: db.node.label,
                reason: `shared ${kw}`
              };
              break;
            }
          }
          if (matchedBridge) break;
        }
        if (matchedBridge) break;
      }

      if (matchedBridge) {
        const pairKey = `${a.index.project_id}::${b.index.project_id}`;
        if (!seenPairs.has(pairKey)) {
          seenPairs.add(pairKey);
          bridges.push(matchedBridge);
        }
      }
    }
  }

  return bridges.slice(0, 4);
}

export interface BuildRepoNetworkOptions {
  indexes: readonly ProjectRepoIndex[];
  tasks: readonly OrchTask[];
  liveActivityByTask: Readonly<Record<string, LiveTaskActivityInput>>;
  smartFocus?: boolean;
  /** `'auto'` adapts to active repos (or recent resting repos); `'all'` shows all indexed repos; otherwise a specific `project_id`. */
  repoFilter?: 'auto' | 'all' | string;
  /** When viewing a single monorepo, `'all'` shows Spatial App Zones; a specific `app_id` drills full-bleed into that app. */
  appFilter?: AppViewFilter;
  /** Per-repo set of project IDs where the user expanded dormant domains. */
  expandedDormantRepoIds?: ReadonlySet<string>;
}

/**
 * Pure derivation of the entire Live Repo Activity & Domain Network model:
 * - Zero-LLM mapping of streaming tool calls & worktree diffs onto domain boundaries
 * - Frequency heat & overlap collision risk detection
 * - Smart Focus relevance scoring (`active → owned → 1-hop neighbor → dormant`)
 * - Adaptive 1-repo / multi-repo / 0-thread resting mode selection
 */
export function buildRepoNetworkModel(opts: BuildRepoNetworkOptions): RepoNetworkModel {
  const {
    indexes,
    tasks,
    liveActivityByTask,
    smartFocus = true,
    repoFilter = 'auto',
    appFilter = 'all',
    expandedDormantRepoIds
  } = opts;

  const liveTasks = tasks.filter(isLiveTask);
  const overlapTasks = tasks.filter(isOverlapEligibleTask);
  const unmappedTaskIds: string[] = [];

  // Group tasks by indexed repo
  const liveTasksByRepo = new Map<string, OrchTask[]>();
  const overlapTasksByRepo = new Map<string, OrchTask[]>();
  const recentTasksByRepo = new Map<string, OrchTask[]>();

  for (const task of tasks) {
    const repoId = resolveTaskRepoId(task, indexes);
    if (!repoId) {
      if (isLiveTask(task)) unmappedTaskIds.push(task.id);
      continue;
    }
    const recent = recentTasksByRepo.get(repoId) ?? [];
    recent.push(task);
    recentTasksByRepo.set(repoId, recent);

    if (isOverlapEligibleTask(task)) {
      const ov = overlapTasksByRepo.get(repoId) ?? [];
      ov.push(task);
      overlapTasksByRepo.set(repoId, ov);
    }
    if (isLiveTask(task)) {
      const lv = liveTasksByRepo.get(repoId) ?? [];
      lv.push(task);
      liveTasksByRepo.set(repoId, lv);
    }
  }

  // Decide which repos are visible in the current adaptive view
  let selectedIndexes: ProjectRepoIndex[];
  if (repoFilter !== 'auto' && repoFilter !== 'all') {
    const found = indexes.find((idx) => idx.project_id === repoFilter);
    selectedIndexes = found ? [found] : indexes.slice(0, 3);
  } else if (repoFilter === 'all') {
    selectedIndexes = indexes.slice(0, 4);
  } else {
    const activeIndexes = indexes.filter((idx) => (liveTasksByRepo.get(idx.project_id)?.length ?? 0) > 0);
    if (activeIndexes.length > 0) {
      selectedIndexes = activeIndexes.slice(0, 4);
    } else {
      // Resting mode: show up to 3 most recently touched / active repos
      selectedIndexes = [...indexes]
        .sort((a, b) => {
          const aTasks = recentTasksByRepo.get(a.project_id)?.length ?? 0;
          const bTasks = recentTasksByRepo.get(b.project_id)?.length ?? 0;
          if (aTasks !== bTasks) return bTasks - aTasks;
          const aCommits = a.domains.reduce((sum, d) => sum + d.personal_commits_30d, 0);
          const bCommits = b.domains.reduce((sum, d) => sum + d.personal_commits_30d, 0);
          if (aCommits !== bCommits) return bCommits - aCommits;
          return b.total_files - a.total_files;
        })
        .slice(0, 3);
    }
  }

  const perRepoFocusCap =
    selectedIndexes.length >= 3 ? 5 : selectedIndexes.length === 2 ? 6 : 8;

  const frames: RepoNetworkFrame[] = selectedIndexes.map((index) => {
    const repoLiveTasks = liveTasksByRepo.get(index.project_id) ?? [];
    const repoOverlapTasks = overlapTasksByRepo.get(index.project_id) ?? [];
    const repoRecentTasks = recentTasksByRepo.get(index.project_id) ?? [];

    const activityByDomain = new Map<string, DomainActivityState>();
    const filesByDomain = new Map<string, Set<string>>();
    const touchedTasksByDomain = new Map<string, Set<string>>();
    const editingTasksByDomain = new Map<string, Set<string>>();
    const emergingByDomain = new Map<
      string,
      Map<string, { id: string; label: string; path: string; files: Set<string>; taskIds: Set<string> }>
    >();
    const transitionMap = new Map<
      string,
      { from: string; to: string; kind: SynapseActivityKind; taskIds: Set<string>; count: number }
    >();
    const domainById = new Map<string, RepoDomainNode>();

    const recordTransition = (
      fromId: string,
      toId: string,
      kind: SynapseActivityKind,
      taskId: string
    ) => {
      if (!fromId || !toId || fromId === toId) return;
      const key = fromId < toId ? `${fromId}::${toId}` : `${toId}::${fromId}`;
      let entry = transitionMap.get(key);
      if (!entry) {
        entry = {
          from: fromId,
          to: toId,
          kind,
          taskIds: new Set([taskId]),
          count: 1
        };
        transitionMap.set(key, entry);
      } else {
        // Keep latest observed flow direction & upgrade read -> edit if either direction edited
        entry.from = fromId;
        entry.to = toId;
        if (kind === 'edit') entry.kind = 'edit';
        entry.taskIds.add(taskId);
        entry.count += 1;
      }
    };

    for (const d of index.domains) {
      domainById.set(d.id, d);
      activityByDomain.set(d.id, emptyActivity(d.id));
      filesByDomain.set(d.id, new Set());
      touchedTasksByDomain.set(d.id, new Set());
      editingTasksByDomain.set(d.id, new Set());
      emergingByDomain.set(d.id, new Map());
    }

    const recordAddedPath = (domainId: string, relPath: string, taskId: string) => {
      const domainNode = domainById.get(domainId);
      if (!domainNode) return;
      const derived = deriveEmergingSubmoduleFromPath(domainNode, relPath);
      if (!derived) return;
      const bucket = emergingByDomain.get(domainId);
      if (!bucket) return;
      let entry = bucket.get(derived.id);
      if (!entry) {
        entry = {
          id: derived.id,
          label: derived.label,
          path: derived.path,
          files: new Set(),
          taskIds: new Set()
        };
        bucket.set(derived.id, entry);
      }
      entry.files.add(relPath);
      entry.taskIds.add(taskId);
    };

    // Track recently touched domains from non-live recent tasks to boost ownership relevance
    const recentTaskDomainHits = new Set<string>();
    for (const t of repoRecentTasks) {
      if (isLiveTask(t)) continue;
      const inferred = inferDomainFromTaskText(index.domains, t);
      if (inferred) recentTaskDomainHits.add(inferred);
    }

    // Process each active / attention task's streaming tool calls and worktree modified/added files
    for (const task of repoOverlapTasks) {
      const live = liveActivityByTask[task.id];
      const toolCalls = live?.toolCalls ?? [];
      const modifiedFiles = live?.modifiedFiles ?? [];
      const addedFiles = live?.addedFiles ?? [];
      let latestDomainId: string | null = null;
      let prevTransitionDomainId: string | null = null;

      // 1a. Worktree newly added files surface as live emerging sub-modules/items under their domain
      for (const af of addedFiles) {
        const rel = normalizeRepoRelativePath(af, index.repo_path, task.worktree_path) ?? af;
        const did = matchPathToDomain(index.domains, rel);
        if (!did) continue;
        recordAddedPath(did, rel, task.id);
        const act = activityByDomain.get(did);
        if (!act) continue;
        if (!filesByDomain.get(did)?.has(rel)) {
          act.edits += 1;
          act.opsCount += 2;
          filesByDomain.get(did)?.add(rel);
        }
        touchedTasksByDomain.get(did)?.add(task.id);
        editingTasksByDomain.get(did)?.add(task.id);
        if (prevTransitionDomainId && prevTransitionDomainId !== did) {
          recordTransition(prevTransitionDomainId, did, 'edit', task.id);
        }
        prevTransitionDomainId = did;
        latestDomainId = did;
      }

      // 1b. Worktree modified files count as edits on their domains
      for (const mf of modifiedFiles) {
        const rel = normalizeRepoRelativePath(mf, index.repo_path, task.worktree_path) ?? mf;
        const did = matchPathToDomain(index.domains, rel);
        if (!did) continue;
        const act = activityByDomain.get(did);
        if (!act) continue;
        if (!filesByDomain.get(did)?.has(rel)) {
          act.edits += 1;
          act.opsCount += 2;
          filesByDomain.get(did)?.add(rel);
        }
        touchedTasksByDomain.get(did)?.add(task.id);
        editingTasksByDomain.get(did)?.add(task.id);
        if (prevTransitionDomainId && prevTransitionDomainId !== did) {
          recordTransition(prevTransitionDomainId, did, 'edit', task.id);
        }
        prevTransitionDomainId = did;
        latestDomainId = did;
      }

      // 2. Streaming tool calls map reads/edits/execs & newly written files with zero LLM overhead
      for (const tc of toolCalls) {
        const kind = classifyToolCallAction(tc);
        const synKind: SynapseActivityKind = kind === 'edit' ? 'edit' : 'read';
        const isCreating = isFileCreationToolCall(tc);
        const paths = extractPathsFromToolCall(tc, index.repo_path, task.worktree_path);
        const matchedDomains = new Set<string>();

        for (const p of paths) {
          const did = matchPathToDomain(index.domains, p);
          if (did) {
            matchedDomains.add(did);
            filesByDomain.get(did)?.add(p);
            if (isCreating) {
              recordAddedPath(did, p, task.id);
            }
          }
        }

        if (matchedDomains.size === 0 && isLiveTask(task)) {
          const fallback = inferDomainFromTaskText(index.domains, {
            title: tc.title || task.title,
            goal: task.goal,
            current_activity: live?.activity || task.current_activity
          });
          if (fallback) matchedDomains.add(fallback);
        }

        for (const did of matchedDomains) {
          const act = activityByDomain.get(did);
          if (!act) continue;
          if (kind === 'edit') {
            act.edits += 1;
            act.opsCount += 3;
            editingTasksByDomain.get(did)?.add(task.id);
          } else if (kind === 'exec') {
            act.execs += 1;
            act.opsCount += 1;
          } else {
            act.reads += 1;
            act.opsCount += 1;
          }
          touchedTasksByDomain.get(did)?.add(task.id);
          if (act.recentActions.length < 12) {
            act.recentActions.push({
              taskId: task.id,
              kind,
              label: tc.title || tc.kind || kind,
              path: paths[0] ?? null
            });
          }
          if (prevTransitionDomainId && prevTransitionDomainId !== did) {
            recordTransition(prevTransitionDomainId, did, synKind, task.id);
          }
          prevTransitionDomainId = did;
          latestDomainId = did;
        }
      }

      // 3. Station running/queued task's crew robot at its latest active domain (or text fallback)
      if (isLiveTask(task)) {
        const stationId =
          latestDomainId ??
          inferDomainFromTaskText(index.domains, {
            title: task.title,
            goal: task.goal,
            current_activity: live?.activity || task.current_activity
          });
        if (stationId) {
          const act = activityByDomain.get(stationId);
          if (act) {
            if (!act.stationedTaskIds.includes(task.id)) {
              act.stationedTaskIds.push(task.id);
            }
            touchedTasksByDomain.get(stationId)?.add(task.id);
            if (act.opsCount === 0) {
              act.opsCount = 1;
            }
          }
        }
      }
    }

    // Finalize domain activity stats & overlap risk detection
    let overlapCount = 0;
    let totalReads = 0;
    let totalEdits = 0;
    for (const d of index.domains) {
      const act = activityByDomain.get(d.id)!;
      act.touchedFiles = Array.from(filesByDomain.get(d.id) ?? []).slice(0, 14);
      act.emergingSubmodules = Array.from(emergingByDomain.get(d.id)?.values() ?? [])
        .map((e) => ({
          id: e.id,
          label: e.label,
          path: e.path,
          fileCount: e.files.size,
          files: Array.from(e.files).sort(),
          taskIds: Array.from(e.taskIds)
        }))
        .sort((a, b) => b.fileCount - a.fileCount || a.label.localeCompare(b.label));
      act.touchedByTaskIds = Array.from(touchedTasksByDomain.get(d.id) ?? []);
      act.editingTaskIds = Array.from(editingTasksByDomain.get(d.id) ?? []);

      // Overlap collision risk: 2+ threads touching the same domain with at least one editing OR 2+ crew robots stationed simultaneously
      const multiStationed = act.stationedTaskIds.length >= 2;
      const multiTouchWithEdit = act.touchedByTaskIds.length >= 2 && act.editingTaskIds.length >= 1;
      act.overlapRisk = multiStationed || multiTouchWithEdit;
      if (act.overlapRisk) {
        act.overlapTaskIds = Array.from(
          new Set([...act.editingTaskIds, ...act.stationedTaskIds, ...act.touchedByTaskIds])
        );
        overlapCount += 1;
      }

      // Smooth normalized heat [0, 1]
      const rawHeat =
        act.edits * 0.22 +
        act.reads * 0.08 +
        act.execs * 0.06 +
        act.stationedTaskIds.length * 0.34;
      act.heat = Math.min(1, Number(rawHeat.toFixed(2)));
      act.opsPerMin = act.opsCount > 0 ? Math.max(1, Math.round(act.opsCount * 1.4)) : 0;
      totalReads += act.reads;
      totalEdits += act.edits;
    }

    // Adjacency map for 1-hop neighbor relevance
    const adjacency = new Map<string, Set<string>>();
    for (const d of index.domains) adjacency.set(d.id, new Set());
    for (const edge of index.edges) {
      adjacency.get(edge.from)?.add(edge.to);
      adjacency.get(edge.to)?.add(edge.from);
    }

    // Smart Relevance tiering: Active -> Owned -> 1-hop Neighbor -> Dormant
    const primaryIds = new Set<string>();
    const activeIds = new Set<string>();
    const ownedIds = new Set<string>();

    for (const d of index.domains) {
      const act = activityByDomain.get(d.id)!;
      if (act.stationedTaskIds.length > 0 || act.touchedByTaskIds.length > 0) {
        activeIds.add(d.id);
        primaryIds.add(d.id);
      } else if (d.personal_commits_30d > 0 || recentTaskDomainHits.has(d.id)) {
        ownedIds.add(d.id);
        primaryIds.add(d.id);
      }
    }

    const neighborIds = new Set<string>();
    for (const pid of primaryIds) {
      for (const n of adjacency.get(pid) ?? []) {
        if (!primaryIds.has(n)) neighborIds.add(n);
      }
    }

    const appById = new Map<string, RepoAppNode>();
    for (const app of index.apps ?? []) {
      appById.set(app.id, app);
    }

    const isSingleMonorepo =
      selectedIndexes.length === 1 &&
      Boolean(index.is_monorepo) &&
      (index.apps?.length ?? 0) > 1;
    const selectedAppId =
      isSingleMonorepo && appFilter && appFilter !== 'all' && appById.has(appFilter)
        ? appFilter
        : null;

    const allDomainsUnfiltered: RepoDomainView[] = index.domains.map((node) => {
      const act = activityByDomain.get(node.id)!;
      let tier: DomainRelevanceTier = 'dormant';
      let relevanceScore = node.file_count;

      if (activeIds.has(node.id)) {
        tier = 'active';
        relevanceScore = 10_000 + act.opsCount * 50 + act.stationedTaskIds.length * 200;
      } else if (ownedIds.has(node.id)) {
        tier = 'owned';
        relevanceScore =
          5_000 +
          node.personal_commits_30d * 40 +
          (recentTaskDomainHits.has(node.id) ? 300 : 0) +
          node.file_count;
      } else if (neighborIds.has(node.id)) {
        tier = 'neighbor';
        relevanceScore = 2_000 + node.total_commits_30d * 10 + node.file_count;
      }

      const appId = node.app_id ?? null;
      const appLabel = appId ? (appById.get(appId)?.label ?? null) : null;

      return {
        node,
        repoId: index.project_id,
        repoName: index.repo_name,
        appId,
        appLabel,
        tier,
        relevanceScore,
        activity: act,
        connectedDomainIds: Array.from(adjacency.get(node.id) ?? [])
      };
    });

    allDomainsUnfiltered.sort((a, b) => b.relevanceScore - a.relevanceScore);

    const allDomains = selectedAppId
      ? allDomainsUnfiltered.filter((d) => d.appId === selectedAppId)
      : allDomainsUnfiltered;

    const scopedDomainIds = new Set(allDomains.map((d) => d.node.id));
    const allEdges = selectedAppId
      ? index.edges.filter((e) => scopedDomainIds.has(e.from) && scopedDomainIds.has(e.to))
      : index.edges;

    const forceShowAllForRepo =
      !smartFocus || Boolean(expandedDormantRepoIds?.has(index.project_id));

    let visibleDomains: RepoDomainView[];
    let dormantDomains: RepoDomainView[];

    if (forceShowAllForRepo) {
      visibleDomains = allDomains;
      dormantDomains = [];
    } else if (isSingleMonorepo && !selectedAppId) {
      // Give each monorepo app its own Smart Focus budget so primary apps stay crisp side-by-side
      const visibleSet = new Set<string>();
      const byApp = new Map<string, RepoDomainView[]>();
      for (const d of allDomains) {
        const key = d.appId ?? '__root__';
        const list = byApp.get(key) ?? [];
        list.push(d);
        byApp.set(key, list);
      }
      for (const [aid, list] of byApp.entries()) {
        const appMeta = appById.get(aid);
        const cap = appMeta?.primary ? 8 : 4;
        const mustShow = list.filter((d) => d.tier === 'active');
        const candidates = list.filter((d) => d.tier === 'owned' || d.tier === 'neighbor');
        const dormant = list.filter((d) => d.tier === 'dormant');
        const picked = [...mustShow];
        const targetCount = Math.max(mustShow.length, cap);
        for (const c of candidates) {
          if (picked.length >= targetCount) break;
          picked.push(c);
        }
        if (picked.length === 0) {
          for (const d of dormant.slice(0, Math.min(cap, 6))) {
            picked.push(d);
          }
        }
        for (const p of picked) visibleSet.add(p.node.id);
      }
      visibleDomains = allDomains.filter((d) => visibleSet.has(d.node.id));
      dormantDomains = allDomains.filter((d) => !visibleSet.has(d.node.id));
    } else {
      const effectiveCap = selectedAppId ? 12 : perRepoFocusCap;
      const mustShow = allDomains.filter((d) => d.tier === 'active');
      const candidates = allDomains.filter((d) => d.tier === 'owned' || d.tier === 'neighbor');
      const dormant = allDomains.filter((d) => d.tier === 'dormant');

      const picked = [...mustShow];
      const targetCount = Math.max(mustShow.length, effectiveCap);

      for (const c of candidates) {
        if (picked.length >= targetCount) break;
        picked.push(c);
      }
      // Fallback when a repo has 0 git commits and 0 active tasks: show top structural domains
      if (picked.length === 0) {
        for (const d of dormant.slice(0, Math.min(effectiveCap, 6))) {
          picked.push(d);
        }
      }

      const visibleSet = new Set(picked.map((d) => d.node.id));
      visibleDomains = allDomains.filter((d) => visibleSet.has(d.node.id));
      dormantDomains = allDomains.filter((d) => !visibleSet.has(d.node.id));
    }

    const visibleIds = new Set(visibleDomains.map((d) => d.node.id));
    const visibleEdges = allEdges.filter(
      (e) => visibleIds.has(e.from) && visibleIds.has(e.to)
    );
    const liveTransitions: LiveSynapseTransition[] = Array.from(transitionMap.values())
      .filter((tr) => scopedDomainIds.has(tr.from) && scopedDomainIds.has(tr.to))
      .map((tr) => ({
        from: tr.from,
        to: tr.to,
        kind: tr.kind,
        taskIds: Array.from(tr.taskIds),
        count: tr.count
      }))
      .sort((a, b) => b.count - a.count);

    return {
      index,
      isActive: repoLiveTasks.length > 0,
      activeTaskIds: repoLiveTasks.map((t) => t.id),
      selectedAppId,
      visibleDomains,
      dormantDomains,
      allDomains,
      allEdges,
      visibleEdges,
      liveTransitions,
      overlapCount,
      totalReads,
      totalEdits
    };
  });

  const totalOverlapDomains = frames.reduce((sum, f) => sum + f.overlapCount, 0);
  const bridges = computeCrossRepoBridges(frames);

  const mode: RepoNetworkModel['mode'] =
    liveTasks.length === 0
      ? 'resting'
      : frames.length > 1
        ? 'multi'
        : 'single';

  return {
    mode,
    frames,
    bridges,
    totalActiveThreads: liveTasks.length,
    totalOverlapDomains,
    unmappedTaskIds
  };
}

const COLUMN_LAYER_SHORT: Readonly<Record<string, string>> = {
  ui: 'Interface',
  api: 'API',
  core: 'Core',
  data: 'Data',
  infra: 'Infra',
  tools: 'Tooling',
  docs: 'Docs'
};

function summarizeColumnLayerLabel(col: readonly RepoDomainView[]): string {
  const counts = new Map<string, number>();
  for (const d of col) {
    const key = d.node.layer || 'core';
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const ordered = Array.from(counts.entries())
    .sort((a, b) => {
      if (b[1] !== a[1]) return b[1] - a[1];
      return (LAYER_ORDER[a[0]] ?? 3) - (LAYER_ORDER[b[0]] ?? 3);
    })
    .slice(0, 2)
    .map(([layer]) => COLUMN_LAYER_SHORT[layer] ?? layer.toUpperCase());
  return ordered.join(' · ') || 'Domains';
}

function buildCurvedEdgePath(
  a: Pick<PositionedDomainNode, 'x' | 'y' | 'width' | 'height'>,
  b: Pick<PositionedDomainNode, 'x' | 'y' | 'width' | 'height'>
): { path: string; aSide: 'left' | 'right' | 'vert'; bSide: 'left' | 'right' | 'vert' } {
  const ax = a.x + a.width / 2;
  const ay = a.y + a.height / 2;
  const bx = b.x + b.width / 2;
  const by = b.y + b.height / 2;
  const dx = bx - ax;
  const dy = by - ay;

  // Prefer horizontal neural ports whenever columns differ
  if (Math.abs(dx) >= Math.abs(dy) * 0.55) {
    const x1 = dx >= 0 ? a.x + a.width : a.x;
    const y1 = ay;
    const x2 = dx >= 0 ? b.x : b.x + b.width;
    const y2 = by;
    const dir = dx >= 0 ? 1 : -1;
    const spread = Math.max(44, Math.abs(x2 - x1) * 0.46);
    const cx1 = x1 + spread * dir;
    const cx2 = x2 - spread * dir;
    return {
      path: `M ${x1.toFixed(1)} ${y1.toFixed(1)} C ${cx1.toFixed(1)} ${y1.toFixed(1)}, ${cx2.toFixed(1)} ${y2.toFixed(1)}, ${x2.toFixed(1)} ${y2.toFixed(1)}`,
      aSide: dx >= 0 ? 'right' : 'left',
      bSide: dx >= 0 ? 'left' : 'right'
    };
  }

  const x1 = ax;
  const y1 = dy >= 0 ? a.y + a.height : a.y;
  const x2 = bx;
  const y2 = dy >= 0 ? b.y : b.y + b.height;
  const cy1 = y1 + (y2 - y1) * 0.45;
  const cy2 = y2 - (y2 - y1) * 0.45;
  return {
    path: `M ${x1.toFixed(1)} ${y1.toFixed(1)} C ${x1.toFixed(1)} ${cy1.toFixed(1)}, ${x2.toFixed(1)} ${cy2.toFixed(1)}, ${x2.toFixed(1)} ${y2.toFixed(1)}`,
    aSide: 'vert',
    bSide: 'vert'
  };
}

/**
 * Deterministic, activity-invariant neural-network graph layout for a single repository.
 * Coordinates depend strictly on static structural metadata (`layer`, edge degree, `file_count`, `id`)
 * so live agent reads, edits, heat, and emerging files NEVER shift or reshuffle domain nodes.
 */
export function layoutRepoGraph(
  domains: readonly RepoDomainView[],
  edges: readonly RepoDomainEdge[],
  opts?: { compact?: boolean; liveTransitions?: readonly LiveSynapseTransition[] }
): RepoGraphLayout {
  const compact = Boolean(opts?.compact);
  const liveTransitions = opts?.liveTransitions ?? [];
  const nodeW = compact ? 172 : 188;
  const nodeH = compact ? 66 : 70;
  const colGap = compact ? 58 : 76;
  const rowGap = compact ? 22 : 24;
  const padX = compact ? 32 : 44;
  const padY = compact ? 44 : 52;

  if (domains.length === 0) {
    return { width: 320, height: 180, nodes: [], edges: [], columnLabels: [] };
  }

  // Static edge connectivity degree for deterministic structural ordering (activity-invariant)
  const staticDegree = new Map<string, number>();
  for (const d of domains) staticDegree.set(d.node.id, 0);
  for (const e of edges) {
    if (staticDegree.has(e.from)) staticDegree.set(e.from, (staticDegree.get(e.from) ?? 0) + 1);
    if (staticDegree.has(e.to)) staticDegree.set(e.to, (staticDegree.get(e.to) ?? 0) + 1);
  }

  const sorted = [...domains].sort((a, b) => {
    const la = LAYER_ORDER[a.node.layer] ?? 3;
    const lb = LAYER_ORDER[b.node.layer] ?? 3;
    if (la !== lb) return la - lb;
    const degDiff = (staticDegree.get(b.node.id) ?? 0) - (staticDegree.get(a.node.id) ?? 0);
    if (degDiff !== 0) return degDiff;
    if (b.node.file_count !== a.node.file_count) return b.node.file_count - a.node.file_count;
    return a.node.id.localeCompare(b.node.id);
  });

  const colCount =
    sorted.length <= 2
      ? sorted.length
      : sorted.length <= 4
        ? 2
        : sorted.length <= 9
          ? 3
          : sorted.length <= 28
            ? 4
            : 5;

  const columns: RepoDomainView[][] = Array.from({ length: colCount }, () => []);
  const maxPerCol = Math.ceil(sorted.length / colCount);

  for (let i = 0; i < sorted.length; i++) {
    const colIdx = Math.min(colCount - 1, Math.floor(i / maxPerCol));
    columns[colIdx].push(sorted[i]);
  }

  const colHeights = columns.map((col) =>
    col.length === 0 ? 0 : col.length * nodeH + (col.length - 1) * rowGap
  );

  const contentW = colCount * nodeW + Math.max(0, colCount - 1) * colGap;
  const contentH = Math.max(...colHeights, nodeH);
  const width = contentW + padX * 2;
  const height = contentH + padY * 2;

  const nodes: PositionedDomainNode[] = [];
  const byId = new Map<string, PositionedDomainNode>();
  const columnLabels: PositionedColumnLabel[] = [];
  const repoId = domains[0]?.repoId ?? '';

  for (let c = 0; c < columns.length; c++) {
    const col = columns[c];
    if (col.length === 0) continue;
    const colH = colHeights[c];
    const startY = padY + (contentH - colH) / 2;
    const x = padX + c * (nodeW + colGap);

    columnLabels.push({
      id: `${repoId}:col:${c}`,
      repoId,
      label: summarizeColumnLayerLabel(col),
      x: x + 2,
      y: Math.max(12, startY - 24),
      domainIds: col.map((d) => `${repoId}::${d.node.id}`)
    });

    for (let r = 0; r < col.length; r++) {
      const view = col[r];
      const y = startY + r * (nodeH + rowGap);
      const positioned: PositionedDomainNode = {
        view,
        x,
        y,
        width: nodeW,
        height: nodeH,
        hasLeftEdge: false,
        hasRightEdge: false
      };
      nodes.push(positioned);
      byId.set(view.node.id, positioned);
    }
  }

  // Index live transitions by unordered node pair for fast synapse matching
  const transitionByPair = new Map<string, LiveSynapseTransition>();
  for (const tr of liveTransitions) {
    const key = tr.from < tr.to ? `${tr.from}::${tr.to}` : `${tr.to}::${tr.from}`;
    transitionByPair.set(key, tr);
  }

  const coveredTransitionPairs = new Set<string>();
  const positionedEdges: PositionedDomainEdge[] = [];

  for (let i = 0; i < edges.length; i++) {
    const e = edges[i];
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) continue;

    const pairKey = e.from < e.to ? `${e.from}::${e.to}` : `${e.to}::${e.from}`;
    const tr = transitionByPair.get(pairKey);
    if (tr) coveredTransitionPairs.add(pairKey);

    // Check shared active task touching both endpoints
    const sharedTasks = a.view.activity.touchedByTaskIds.filter((tid) =>
      b.view.activity.touchedByTaskIds.includes(tid)
    );
    const aActive =
      a.view.activity.stationedTaskIds.length > 0 || a.view.activity.heat > 0.15;
    const bActive =
      b.view.activity.stationedTaskIds.length > 0 || b.view.activity.heat > 0.15;

    let synapseState: SynapseState = 'idle';
    let activityKind: SynapseActivityKind | null = null;
    let taskIds: string[] = [];

    if (tr) {
      synapseState = 'firing';
      activityKind = tr.kind;
      taskIds = tr.taskIds;
    } else if (sharedTasks.length > 0) {
      synapseState = 'firing';
      const anyEdit = sharedTasks.some(
        (tid) =>
          a.view.activity.editingTaskIds.includes(tid) ||
          b.view.activity.editingTaskIds.includes(tid)
      );
      activityKind = anyEdit ? 'edit' : 'read';
      taskIds = sharedTasks;
    } else if (aActive || bActive) {
      synapseState = 'warm';
      activityKind =
        a.view.activity.edits > 0 || b.view.activity.edits > 0 ? 'edit' : 'read';
      taskIds = Array.from(
        new Set([
          ...a.view.activity.stationedTaskIds,
          ...b.view.activity.stationedTaskIds,
          ...a.view.activity.touchedByTaskIds,
          ...b.view.activity.touchedByTaskIds
        ])
      );
    }

    // Orient firing path along actual agent movement direction when a live transition exists
    const flowFrom = tr ? (byId.get(tr.from) ?? a) : a;
    const flowTo = tr ? (byId.get(tr.to) ?? b) : b;
    const geom = buildCurvedEdgePath(flowFrom, flowTo);
    if (geom.aSide === 'left') flowFrom.hasLeftEdge = true;
    else if (geom.aSide === 'right') flowFrom.hasRightEdge = true;
    if (geom.bSide === 'left') flowTo.hasLeftEdge = true;
    else if (geom.bSide === 'right') flowTo.hasRightEdge = true;

    const overlapRisk =
      synapseState !== 'idle' &&
      (a.view.activity.overlapRisk || b.view.activity.overlapRisk);

    positionedEdges.push({
      id: `${repoId}:${e.from}->${e.to}-${i}`,
      from: tr ? tr.from : e.from,
      to: tr ? tr.to : e.to,
      repoId,
      label: e.label,
      kind: e.kind,
      path: geom.path,
      active: synapseState !== 'idle',
      synapseState,
      activityKind,
      overlapRisk,
      taskIds
    });
  }

  // Emit subtle transient live-activity synapses when a thread traverses two domains with no static edge
  let transientCount = 0;
  for (const tr of liveTransitions) {
    if (transientCount >= 12) break;
    const pairKey = tr.from < tr.to ? `${tr.from}::${tr.to}` : `${tr.to}::${tr.from}`;
    if (coveredTransitionPairs.has(pairKey)) continue;
    const a = byId.get(tr.from);
    const b = byId.get(tr.to);
    if (!a || !b) continue;
    const geom = buildCurvedEdgePath(a, b);
    if (geom.aSide === 'left') a.hasLeftEdge = true;
    else if (geom.aSide === 'right') a.hasRightEdge = true;
    if (geom.bSide === 'left') b.hasLeftEdge = true;
    else if (geom.bSide === 'right') b.hasRightEdge = true;

    positionedEdges.push({
      id: `${repoId}:live:${tr.from}->${tr.to}`,
      from: tr.from,
      to: tr.to,
      repoId,
      label: tr.kind === 'edit' ? 'live edit flow' : 'live read flow',
      kind: 'live_flow',
      path: geom.path,
      active: true,
      synapseState: 'firing',
      activityKind: tr.kind,
      overlapRisk: a.view.activity.overlapRisk || b.view.activity.overlapRisk,
      taskIds: tr.taskIds,
      transient: true
    });
    transientCount += 1;
  }

  return { width, height, nodes, edges: positionedEdges, columnLabels };
}

interface MonorepoAppBucket {
  app: RepoAppNode;
  domains: RepoDomainView[];
  focusedCount: number;
  edges: RepoDomainEdge[];
  liveTransitions: LiveSynapseTransition[];
  activeTaskIds: string[];
  overlapCount: number;
  totalReads: number;
  totalEdits: number;
}

function partitionMonorepoAppBuckets(frame: RepoNetworkFrame): MonorepoAppBucket[] {
  const apps = frame.index.apps ?? [];
  if (!frame.index.is_monorepo || apps.length <= 1 || frame.selectedAppId) {
    return [];
  }

  const visibleSet = new Set(frame.visibleDomains.map((d) => d.node.id));
  const domainsByApp = new Map<string, RepoDomainView[]>();
  for (const d of frame.allDomains) {
    const key = d.appId ?? apps[0].id;
    const list = domainsByApp.get(key) ?? [];
    list.push(d);
    domainsByApp.set(key, list);
  }

  const orderedApps = [...apps].sort((a, b) => {
    const pa = a.primary ? 0 : 1;
    const pb = b.primary ? 0 : 1;
    if (pa !== pb) return pa - pb;
    const kindOrder = (k: string) =>
      k === 'app' ? 0 : k === 'package_group' ? 1 : k === 'infra' ? 2 : 3;
    const ka = kindOrder(a.kind);
    const kb = kindOrder(b.kind);
    if (ka !== kb) return ka - kb;
    return b.file_count - a.file_count;
  });

  const buckets: MonorepoAppBucket[] = [];
  for (const app of orderedApps) {
    const appDomains = domainsByApp.get(app.id) ?? [];
    if (appDomains.length === 0) continue;
    const idSet = new Set(appDomains.map((d) => d.node.id));
    const appEdges = frame.allEdges.filter((e) => idSet.has(e.from) && idSet.has(e.to));
    const appTransitions = frame.liveTransitions.filter(
      (tr) => idSet.has(tr.from) && idSet.has(tr.to)
    );
    const taskSet = new Set<string>();
    let overlapCount = 0;
    let totalReads = 0;
    let totalEdits = 0;
    let focusedCount = 0;
    for (const d of appDomains) {
      if (visibleSet.has(d.node.id)) focusedCount += 1;
      for (const tid of d.activity.stationedTaskIds) taskSet.add(tid);
      if (d.activity.overlapRisk) overlapCount += 1;
      totalReads += d.activity.reads;
      totalEdits += d.activity.edits;
    }
    buckets.push({
      app,
      domains: appDomains,
      focusedCount,
      edges: appEdges,
      liveTransitions: appTransitions,
      activeTaskIds: Array.from(taskSet),
      overlapCount,
      totalReads,
      totalEdits
    });
  }
  return buckets;
}

/**
 * Unified spatial canvas layout supporting single-repo (frameless open canvas),
 * single-monorepo (Spatial App Zones with cross-app bridges), and multi-repo
 * (side-by-side spatial zones with cross-repo synaptic bridges).
 * Always positions ALL domains per repo at static coordinates so Smart Focus can dim
 * untouched nodes in place with zero board movement.
 */
export function layoutUnifiedNetworkCanvas(
  frames: readonly RepoNetworkFrame[],
  bridges: readonly CrossRepoBridge[]
): UnifiedCanvasLayout {
  if (frames.length === 0) {
    return {
      width: 640,
      height: 360,
      zones: [],
      nodes: [],
      edges: [],
      columnLabels: [],
      bridges: []
    };
  }

  if (frames.length === 1) {
    const frame = frames[0];
    const appBuckets = partitionMonorepoAppBuckets(frame);
    if (appBuckets.length >= 2) {
      const zoneGapX = 96;
      const zoneGapY = 84;
      const outerPadX = 56;
      const outerPadY = 72;
      const zonePad = 18;
      const maxPerRow = appBuckets.length <= 2 ? appBuckets.length : appBuckets.length === 4 ? 2 : 3;

      const subLayouts = appBuckets.map((bucket) => ({
        bucket,
        layout: layoutRepoGraph(bucket.domains, bucket.edges, {
          compact: true,
          liveTransitions: bucket.liveTransitions
        })
      }));

      const rows: Array<typeof subLayouts> = [];
      for (let i = 0; i < subLayouts.length; i += maxPerRow) {
        rows.push(subLayouts.slice(i, i + maxPerRow));
      }

      const zones: PositionedRepoZone[] = [];
      const allNodes: PositionedDomainNode[] = [];
      const allEdges: PositionedDomainEdge[] = [];
      const allLabels: PositionedColumnLabel[] = [];
      const anchorByApp = new Map<string, PositionedDomainNode>();

      let cursorY = outerPadY;
      let maxWorldX = 0;

      for (const row of rows) {
        let cursorX = outerPadX;
        const rowMaxH = Math.max(...row.map((r) => r.layout.height), 220);

        for (const { bucket, layout } of row) {
          const offsetX = cursorX;
          const offsetY = cursorY + Math.round((rowMaxH - layout.height) / 2);

          const zoneKey = `${frame.index.project_id}::${bucket.app.id}`;
          zones.push({
            repoId: frame.index.project_id,
            repoName: bucket.app.label,
            zoneKind: 'app',
            appId: bucket.app.id,
            appKind: bucket.app.kind,
            runtime: bucket.app.runtime ?? null,
            primary: Boolean(bucket.app.primary),
            architectureSummary: bucket.app.summary,
            isActive: bucket.activeTaskIds.length > 0,
            activeTaskCount: bucket.activeTaskIds.length,
            overlapCount: bucket.overlapCount,
            totalReads: bucket.totalReads,
            totalEdits: bucket.totalEdits,
            totalDomains: bucket.domains.length,
            focusedDomains: bucket.focusedCount,
            x: offsetX - zonePad,
            y: offsetY - zonePad,
            width: layout.width + zonePad * 2,
            height: layout.height + zonePad * 2
          });

          const localNodes = new Map<string, PositionedDomainNode>();
          let bestAnchor: PositionedDomainNode | null = null;
          for (const n of layout.nodes) {
            const shifted: PositionedDomainNode = {
              ...n,
              x: n.x + offsetX,
              y: n.y + offsetY,
              zoneKey
            };
            allNodes.push(shifted);
            localNodes.set(n.view.node.id, shifted);
            if (!bestAnchor || shifted.view.node.file_count > bestAnchor.view.node.file_count) {
              bestAnchor = shifted;
            }
          }
          if (bestAnchor) anchorByApp.set(bucket.app.id, bestAnchor);

          for (const lbl of layout.columnLabels) {
            allLabels.push({
              ...lbl,
              id: `${bucket.app.id}:${lbl.id}`,
              x: lbl.x + offsetX,
              y: lbl.y + offsetY
            });
          }

          for (const edge of layout.edges) {
            const a = localNodes.get(edge.from);
            const b = localNodes.get(edge.to);
            if (!a || !b) continue;
            const geom = buildCurvedEdgePath(a, b);
            allEdges.push({
              ...edge,
              path: geom.path
            });
          }

          cursorX += layout.width + zoneGapX;
          maxWorldX = Math.max(maxWorldX, offsetX + layout.width + zonePad);
        }

        cursorY += rowMaxH + zoneGapY;
      }

      const appBridges: PositionedCrossRepoBridge[] = [];
      for (const ae of frame.index.app_edges ?? []) {
        const a = anchorByApp.get(ae.from);
        const b = anchorByApp.get(ae.to);
        if (!a || !b) continue;
        const geom = buildCurvedEdgePath(a, b);
        const active =
          a.view.activity.stationedTaskIds.length > 0 ||
          b.view.activity.stationedTaskIds.length > 0 ||
          a.view.activity.heat > 0.15 ||
          b.view.activity.heat > 0.15;
        appBridges.push({
          id: `app-bridge:${ae.from}->${ae.to}`,
          fromRepoId: frame.index.project_id,
          fromDomainId: a.view.node.id,
          fromLabel: a.view.appLabel ?? a.view.node.label,
          toRepoId: frame.index.project_id,
          toDomainId: b.view.node.id,
          toLabel: b.view.appLabel ?? b.view.node.label,
          reason: ae.label || 'depends on',
          path: geom.path,
          active
        });
      }

      return {
        width: Math.max(640, maxWorldX + outerPadX),
        height: Math.max(360, cursorY - zoneGapY + outerPadY + zonePad),
        zones,
        nodes: allNodes,
        edges: allEdges,
        columnLabels: allLabels,
        bridges: appBridges
      };
    }

    const single = layoutRepoGraph(frame.allDomains, frame.allEdges, {
      compact: false,
      liveTransitions: frame.liveTransitions
    });
    return {
      width: single.width,
      height: single.height,
      zones: [],
      nodes: single.nodes,
      edges: single.edges,
      columnLabels: single.columnLabels,
      bridges: []
    };
  }

  const zoneGapX = 112;
  const zoneGapY = 88;
  const outerPadX = 56;
  const outerPadY = 64;
  const zonePad = 18;
  const maxPerRow = frames.length === 4 ? 2 : frames.length;

  const subLayouts = frames.map((frame) => ({
    frame,
    layout: layoutRepoGraph(frame.allDomains, frame.allEdges, {
      compact: true,
      liveTransitions: frame.liveTransitions
    })
  }));

  // Compute grid rows so 2–3 repos flow side-by-side and 4 repos form a clean 2x2 spatial canvas
  const rows: Array<typeof subLayouts> = [];
  for (let i = 0; i < subLayouts.length; i += maxPerRow) {
    rows.push(subLayouts.slice(i, i + maxPerRow));
  }

  const zones: PositionedRepoZone[] = [];
  const allNodes: PositionedDomainNode[] = [];
  const allEdges: PositionedDomainEdge[] = [];
  const allLabels: PositionedColumnLabel[] = [];
  const worldNodeMap = new Map<string, PositionedDomainNode>();

  let cursorY = outerPadY;
  let maxWorldX = 0;

  for (const row of rows) {
    let cursorX = outerPadX;
    const rowMaxH = Math.max(...row.map((r) => r.layout.height), 220);

    for (const { frame, layout } of row) {
      const offsetX = cursorX;
      const offsetY = cursorY + Math.round((rowMaxH - layout.height) / 2);

      const zoneKey = `${frame.index.project_id}::repo`;
      zones.push({
        repoId: frame.index.project_id,
        repoName: frame.index.repo_name,
        architectureSummary: frame.index.architecture_summary,
        isActive: frame.isActive,
        activeTaskCount: frame.activeTaskIds.length,
        overlapCount: frame.overlapCount,
        totalReads: frame.totalReads,
        totalEdits: frame.totalEdits,
        totalDomains: frame.allDomains.length,
        focusedDomains: frame.visibleDomains.length,
        x: offsetX - zonePad,
        y: offsetY - zonePad,
        width: layout.width + zonePad * 2,
        height: layout.height + zonePad * 2
      });

      const localNodes = new Map<string, PositionedDomainNode>();
      for (const n of layout.nodes) {
        const shifted: PositionedDomainNode = {
          ...n,
          x: n.x + offsetX,
          y: n.y + offsetY,
          zoneKey
        };
        allNodes.push(shifted);
        localNodes.set(n.view.node.id, shifted);
        worldNodeMap.set(`${frame.index.project_id}::${n.view.node.id}`, shifted);
      }

      for (const lbl of layout.columnLabels) {
        allLabels.push({
          ...lbl,
          x: lbl.x + offsetX,
          y: lbl.y + offsetY
        });
      }

      // Recompute shifted Bezier paths directly from shifted node coordinates
      for (const edge of layout.edges) {
        const a = localNodes.get(edge.from);
        const b = localNodes.get(edge.to);
        if (!a || !b) continue;
        const geom = buildCurvedEdgePath(a, b);
        allEdges.push({
          ...edge,
          path: geom.path
        });
      }

      cursorX += layout.width + zoneGapX;
      maxWorldX = Math.max(maxWorldX, offsetX + layout.width + zonePad);
    }

    cursorY += rowMaxH + zoneGapY;
  }

  const positionedBridges: PositionedCrossRepoBridge[] = [];
  for (const bridge of bridges) {
    const a = worldNodeMap.get(`${bridge.fromRepoId}::${bridge.fromDomainId}`);
    const b = worldNodeMap.get(`${bridge.toRepoId}::${bridge.toDomainId}`);
    if (!a || !b) continue;
    const geom = buildCurvedEdgePath(a, b);
    if (geom.aSide === 'left') a.hasLeftEdge = true;
    else if (geom.aSide === 'right') a.hasRightEdge = true;
    if (geom.bSide === 'left') b.hasLeftEdge = true;
    else if (geom.bSide === 'right') b.hasRightEdge = true;
    const active =
      a.view.activity.stationedTaskIds.length > 0 ||
      b.view.activity.stationedTaskIds.length > 0 ||
      a.view.activity.heat > 0.15 ||
      b.view.activity.heat > 0.15;

    positionedBridges.push({
      ...bridge,
      path: geom.path,
      active
    });
  }

  return {
    width: Math.max(640, maxWorldX + outerPadX),
    height: Math.max(360, cursorY - zoneGapY + outerPadY + zonePad),
    zones,
    nodes: allNodes,
    edges: allEdges,
    columnLabels: allLabels,
    bridges: positionedBridges
  };
}

function emptyBoardThreadIsolation(taskId: string | null): BoardThreadIsolation {
  return {
    active: false,
    mode: 'none',
    taskId,
    visibleDomainKeys: new Set(),
    editedDomainKeys: new Set(),
    visibleNodes: [],
    visibleEdgeIds: new Set(),
    visibleBridgeIds: new Set(),
    visibleZoneKeys: new Set(),
    visibleColumnLabelIds: new Set(),
    visibleCountByZoneKey: {}
  };
}

/**
 * Resolve which Board-view cards, edges, bridges, zones, and column headers remain visible
 * when hovering a thread. Prefers edited domains; falls back to read/stationed domains when
 * the thread has no edits yet. Returns inactive (`mode: 'none'`) if 0 domains match in view
 * so the canvas never blanks out.
 */
export function resolveBoardThreadIsolation(
  layout: UnifiedCanvasLayout | null,
  hoveredTaskId: string | null
): BoardThreadIsolation {
  if (!layout || !hoveredTaskId) {
    return emptyBoardThreadIsolation(hoveredTaskId);
  }

  const editedDomainKeys = new Set<string>();
  const touchedDomainKeys = new Set<string>();

  for (const n of layout.nodes) {
    const key = `${n.view.repoId}::${n.view.node.id}`;
    if (n.view.activity.editingTaskIds.includes(hoveredTaskId)) {
      editedDomainKeys.add(key);
    }
    if (
      n.view.activity.stationedTaskIds.includes(hoveredTaskId) ||
      n.view.activity.touchedByTaskIds.includes(hoveredTaskId)
    ) {
      touchedDomainKeys.add(key);
    }
  }

  let mode: BoardIsolationMode;
  let visibleDomainKeys: Set<string>;
  if (editedDomainKeys.size > 0) {
    mode = 'edited';
    visibleDomainKeys = new Set(editedDomainKeys);
  } else if (touchedDomainKeys.size > 0) {
    mode = 'touched_fallback';
    visibleDomainKeys = touchedDomainKeys;
  } else {
    return emptyBoardThreadIsolation(hoveredTaskId);
  }

  const knownZoneKeys = new Set(layout.zones.map((z) => `${z.repoId}::${z.appId ?? 'repo'}`));
  const visibleNodes: PositionedDomainNode[] = [];
  const visibleZoneKeys = new Set<string>();
  const visibleCountByZoneKey: Record<string, number> = {};

  for (const n of layout.nodes) {
    const key = `${n.view.repoId}::${n.view.node.id}`;
    if (!visibleDomainKeys.has(key)) continue;
    visibleNodes.push(n);
    const derivedZoneKey =
      n.zoneKey ??
      (n.view.appId && knownZoneKeys.has(`${n.view.repoId}::${n.view.appId}`)
        ? `${n.view.repoId}::${n.view.appId}`
        : knownZoneKeys.has(`${n.view.repoId}::repo`)
          ? `${n.view.repoId}::repo`
          : undefined);
    if (derivedZoneKey && knownZoneKeys.has(derivedZoneKey)) {
      visibleZoneKeys.add(derivedZoneKey);
      visibleCountByZoneKey[derivedZoneKey] = (visibleCountByZoneKey[derivedZoneKey] ?? 0) + 1;
    }
  }

  const visibleColumnLabelIds = new Set<string>();
  for (const col of layout.columnLabels) {
    if (col.domainIds && col.domainIds.length > 0) {
      if (col.domainIds.some((k) => visibleDomainKeys.has(k))) {
        visibleColumnLabelIds.add(col.id);
      }
    } else if (visibleNodes.some((n) => n.view.repoId === col.repoId)) {
      visibleColumnLabelIds.add(col.id);
    }
  }

  const visibleEdgeIds = new Set<string>();
  for (const edge of layout.edges) {
    const rid = edge.repoId ?? '';
    const bothVisible =
      visibleDomainKeys.has(`${rid}::${edge.from}`) &&
      visibleDomainKeys.has(`${rid}::${edge.to}`);
    if (!bothVisible) continue;
    if (edge.transient && !edge.taskIds.includes(hoveredTaskId)) continue;
    visibleEdgeIds.add(edge.id);
  }

  const visibleBridgeIds = new Set<string>();
  for (const bridge of layout.bridges) {
    const bothVisible =
      visibleDomainKeys.has(`${bridge.fromRepoId}::${bridge.fromDomainId}`) &&
      visibleDomainKeys.has(`${bridge.toRepoId}::${bridge.toDomainId}`);
    if (bothVisible) {
      visibleBridgeIds.add(bridge.id);
    }
  }

  return {
    active: true,
    mode,
    taskId: hoveredTaskId,
    visibleDomainKeys,
    editedDomainKeys,
    visibleNodes,
    visibleEdgeIds,
    visibleBridgeIds,
    visibleZoneKeys,
    visibleColumnLabelIds,
    visibleCountByZoneKey
  };
}

const TWO_PI = Math.PI * 2;
// Reserve a generous bottom window [30°, 150°] under each circular domain hub so
// orbital satellites never collide with wide domain title labels.
const ORBIT_ARC_MIN = (152 * Math.PI) / 180; // ~2.653 rad (8 o'clock)
const ORBIT_ARC_MAX = (388 * Math.PI) / 180; // ~6.772 rad (4 o'clock + 360°)

function clampNum(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function normalizeIntoOrbitArc(angle: number): number {
  let a = ((angle % TWO_PI) + TWO_PI) % TWO_PI;
  if (a < ORBIT_ARC_MIN) a += TWO_PI;
  return clampNum(a, ORBIT_ARC_MIN + 0.14, ORBIT_ARC_MAX - 0.14);
}

function satelliteLabelAlign(angle: number): 'left' | 'right' | 'center' {
  const c = Math.cos(angle);
  if (Math.abs(c) < 0.28) return 'center';
  return c >= 0 ? 'left' : 'right';
}

function buildSpokePath(
  hubCx: number,
  hubCy: number,
  hubRadius: number,
  satCx: number,
  satCy: number,
  satRadius: number,
  angle: number
): string {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const x1 = hubCx + cos * (hubRadius + 2);
  const y1 = hubCy + sin * (hubRadius + 2);
  const x2 = satCx - cos * (satRadius + 2);
  const y2 = satCy - sin * (satRadius + 2);
  return `M ${x1.toFixed(1)} ${y1.toFixed(1)} L ${x2.toFixed(1)} ${y2.toFixed(1)}`;
}

function buildObsidianEdgePath(
  a: Pick<PositionedGraphHubNode, 'cx' | 'cy' | 'hubRadius' | 'view'>,
  b: Pick<PositionedGraphHubNode, 'cx' | 'cy' | 'hubRadius' | 'view'>,
  obstacles: readonly Pick<PositionedGraphHubNode, 'cx' | 'cy' | 'clusterRadius' | 'view'>[],
  graphCenter: { x: number; y: number }
): { path: string; labelX: number; labelY: number } {
  const dx = b.cx - a.cx;
  const dy = b.cy - a.cy;
  const dist = Math.hypot(dx, dy) || 1;
  const ux = dx / dist;
  const uy = dy / dist;
  // Unit perpendicular vector
  const px = -uy;
  const py = ux;

  const startOffset = Math.min(a.hubRadius + 3, dist * 0.35);
  const endOffset = Math.min(b.hubRadius + 3, dist * 0.35);
  const x1 = a.cx + ux * startOffset;
  const y1 = a.cy + uy * startOffset;
  const x2 = b.cx - ux * endOffset;
  const y2 = b.cy - uy * endOffset;
  const midX = (x1 + x2) / 2;
  const midY = (y1 + y2) / 2;

  // Obstacle avoidance: push quadratic control point away from any third hub sitting near the chord
  let avoidPush = 0;
  let obstacleHits = 0;
  for (const c of obstacles) {
    if (
      (c.view.repoId === a.view.repoId && c.view.node.id === a.view.node.id) ||
      (c.view.repoId === b.view.repoId && c.view.node.id === b.view.node.id)
    ) {
      continue;
    }
    const vx = c.cx - a.cx;
    const vy = c.cy - a.cy;
    const proj = (vx * ux + vy * uy) / dist;
    if (proj <= 0.1 || proj >= 0.9) continue;
    const perp = vx * px + vy * py;
    const clearance = c.clusterRadius + 16;
    if (Math.abs(perp) < clearance) {
      obstacleHits += 1;
      const pushDir = perp >= 0 ? -1 : 1;
      const needed = (clearance - Math.abs(perp)) * 1.25;
      avoidPush += pushDir * needed;
    }
  }

  let bend: number;
  if (obstacleHits > 0) {
    bend = clampNum(avoidPush, -Math.min(180, dist * 0.48), Math.min(180, dist * 0.48));
  } else {
    // Subtle organic curvature gently bundled toward graph center so edges never look rigid or tangled
    const toCenterPerp = (graphCenter.x - midX) * px + (graphCenter.y - midY) * py;
    const baseMag = clampNum(dist * 0.12, 16, 46);
    if (Math.abs(toCenterPerp) >= 8) {
      bend = Math.sign(toCenterPerp) * baseMag;
    } else {
      const deterministicSign = a.view.node.id.localeCompare(b.view.node.id) <= 0 ? 1 : -1;
      bend = deterministicSign * baseMag;
    }
  }

  const qx = midX + px * bend;
  const qy = midY + py * bend;

  // Exact quadratic Bezier midpoint at t = 0.5
  const labelX = 0.25 * x1 + 0.5 * qx + 0.25 * x2;
  const labelY = 0.25 * y1 + 0.5 * qy + 0.25 * y2;

  return {
    path: `M ${x1.toFixed(1)} ${y1.toFixed(1)} Q ${qx.toFixed(1)} ${qy.toFixed(1)} ${x2.toFixed(1)} ${y2.toFixed(1)}`,
    labelX,
    labelY
  };
}

function buildHubSatellites(
  view: RepoDomainView,
  cx: number,
  cy: number,
  hubRadius: number,
  orbitRadius: number,
  outwardAngle: number,
  compact: boolean
): PositionedSubdomainSatellite[] {
  const satellites: PositionedSubdomainSatellite[] = [];
  const staticSubs = view.node.submodules;
  const k = staticSubs.length;

  const usedAngles: number[] = [];

  if (k > 0) {
    const safeOut = normalizeIntoOrbitArc(outwardAngle);
    const angles: number[] = [];

    if (k === 1) {
      angles.push(safeOut);
    } else if (k <= 5) {
      const step = compact ? 0.72 : 0.78;
      const totalSpan = Math.min(ORBIT_ARC_MAX - ORBIT_ARC_MIN - 0.16, (k - 1) * step);
      let start = safeOut - totalSpan / 2;
      let end = safeOut + totalSpan / 2;
      if (start < ORBIT_ARC_MIN + 0.08) {
        start = ORBIT_ARC_MIN + 0.08;
        end = start + totalSpan;
      } else if (end > ORBIT_ARC_MAX - 0.08) {
        end = ORBIT_ARC_MAX - 0.08;
        start = end - totalSpan;
      }
      const actualStep = totalSpan / (k - 1);
      for (let i = 0; i < k; i++) {
        angles.push(start + i * actualStep);
      }
    } else {
      const usableMin = ORBIT_ARC_MIN + 0.06;
      const usableMax = ORBIT_ARC_MAX - 0.06;
      const actualStep = (usableMax - usableMin) / (k - 1);
      for (let i = 0; i < k; i++) {
        angles.push(usableMin + i * actualStep);
      }
    }

    for (let i = 0; i < k; i++) {
      const sub = staticSubs[i];
      const angle = angles[i];
      usedAngles.push(angle);
      const radius = compact
        ? clampNum(4.2 + Math.sqrt(Math.max(1, sub.file_count)) * 0.55, 4.2, 6.8)
        : clampNum(4.8 + Math.sqrt(Math.max(1, sub.file_count)) * 0.65, 4.8, 7.8);
      const satCx = cx + Math.cos(angle) * orbitRadius;
      const satCy = cy + Math.sin(angle) * orbitRadius;
      satellites.push({
        id: sub.id,
        parentDomainId: view.node.id,
        repoId: view.repoId,
        label: sub.label,
        path: sub.path,
        fileCount: sub.file_count,
        emerging: false,
        cx: satCx,
        cy: satCy,
        radius,
        angle,
        labelAlign: satelliteLabelAlign(angle),
        spokePath: buildSpokePath(cx, cy, hubRadius, satCx, satCy, radius, angle)
      });
    }
  }

  // Live emerging submodules sit cleanly on an outer upper-arc slot without shifting static nodes
  const emerging = view.activity.emergingSubmodules;
  if (emerging.length > 0) {
    const emOrbit = orbitRadius > 0 ? orbitRadius + (compact ? 12 : 15) : hubRadius + (compact ? 24 : 30);
    const candidateAngles = [
      (235 * Math.PI) / 180,
      (305 * Math.PI) / 180,
      (200 * Math.PI) / 180,
      (340 * Math.PI) / 180,
      (270 * Math.PI) / 180
    ];
    for (let i = 0; i < emerging.length && i < 4; i++) {
      const em = emerging[i];
      let angle = candidateAngles[i % candidateAngles.length];
      // Nudge slightly if sitting directly behind an existing static satellite
      if (usedAngles.some((ua) => Math.abs(ua - angle) < 0.16)) {
        angle += 0.2;
      }
      const radius = compact ? 5 : 5.8;
      const satCx = cx + Math.cos(angle) * emOrbit;
      const satCy = cy + Math.sin(angle) * emOrbit;
      satellites.push({
        id: em.id,
        parentDomainId: view.node.id,
        repoId: view.repoId,
        label: em.label,
        path: em.path,
        fileCount: em.fileCount,
        emerging: true,
        cx: satCx,
        cy: satCy,
        radius,
        angle,
        labelAlign: satelliteLabelAlign(angle),
        spokePath: buildSpokePath(cx, cy, hubRadius, satCx, satCy, radius, angle)
      });
    }
  }

  return satellites;
}

/**
 * Deterministic, activity-invariant Obsidian-style architecture graph layout for a single repository.
 * - Large circular Domain Hub nodes sized by structural weight (`file_count` + static edge degree)
 * - Smaller Sub-Domain Satellite nodes cleanly orbiting their parent domain hub (never tangling with cross-domain edges)
 * - Concentric / architectural-layer constellation with deterministic collision relaxation guaranteeing zero overlap
 * - Obstacle-avoiding curved cross-domain arcs for zero-spaghetti readability
 */
export function layoutObsidianGraph(
  domains: readonly RepoDomainView[],
  edges: readonly RepoDomainEdge[],
  opts?: { compact?: boolean; liveTransitions?: readonly LiveSynapseTransition[] }
): RepoObsidianGraphLayout {
  const compact = Boolean(opts?.compact);
  const liveTransitions = opts?.liveTransitions ?? [];

  if (domains.length === 0) {
    return { width: 320, height: 180, hubs: [], edges: [] };
  }

  // Static edge degree (activity-invariant)
  const staticDegree = new Map<string, number>();
  for (const d of domains) staticDegree.set(d.node.id, 0);
  for (const e of edges) {
    if (staticDegree.has(e.from)) staticDegree.set(e.from, (staticDegree.get(e.from) ?? 0) + 1);
    if (staticDegree.has(e.to)) staticDegree.set(e.to, (staticDegree.get(e.to) ?? 0) + 1);
  }

  interface DraftHub {
    view: RepoDomainView;
    degree: number;
    hubRadius: number;
    orbitRadius: number;
    clusterRadius: number;
    cx: number;
    cy: number;
  }

  const drafts: DraftHub[] = domains.map((view) => {
    const degree = staticDegree.get(view.node.id) ?? 0;
    const subCount = view.node.submodules.length;
    const hubRadius = compact
      ? clampNum(20 + Math.sqrt(Math.max(1, view.node.file_count)) * 1.15 + Math.min(4, degree) * 1.3, 21, 32)
      : clampNum(24 + Math.sqrt(Math.max(1, view.node.file_count)) * 1.35 + Math.min(4, degree) * 1.6, 25, 38);

    const orbitRadius =
      subCount > 0
        ? hubRadius + (compact ? 25 : 31) + (subCount >= 6 ? (compact ? 7 : 9) : 0)
        : 0;

    // Reserve breathing room for satellite dots & bottom domain label
    const clusterRadius =
      subCount > 0
        ? orbitRadius + (compact ? 18 : 22)
        : hubRadius + (compact ? 28 : 34);

    return {
      view,
      degree,
      hubRadius,
      orbitRadius,
      clusterRadius,
      cx: 0,
      cy: 0
    };
  });

  const aspect = 1.28;
  const clusterGap = compact ? 30 : 42;
  const ringGap = compact ? 42 : 56;
  const n = drafts.length;

  const sortByLayer = (a: DraftHub, b: DraftHub): number => {
    const la = LAYER_ORDER[a.view.node.layer] ?? 3;
    const lb = LAYER_ORDER[b.view.node.layer] ?? 3;
    if (la !== lb) return la - lb;
    if (b.degree !== a.degree) return b.degree - a.degree;
    if (b.view.node.file_count !== a.view.node.file_count) {
      return b.view.node.file_count - a.view.node.file_count;
    }
    return a.view.node.id.localeCompare(b.view.node.id);
  };

  if (n === 1) {
    drafts[0].cx = 0;
    drafts[0].cy = 0;
  } else if (n === 2) {
    const ordered = [...drafts].sort(sortByLayer);
    const sep = (ordered[0].clusterRadius + ordered[1].clusterRadius + clusterGap * 1.4) / 2;
    ordered[0].cx = -sep;
    ordered[0].cy = 0;
    ordered[1].cx = sep;
    ordered[1].cy = 0;
  } else if (n <= 7) {
    // Single structured architectural constellation ring
    const ring = [...drafts].sort(sortByLayer);
    const weights = ring.map((h) => h.clusterRadius * 2 + clusterGap);
    const totalArc = weights.reduce((s, w) => s + w, 0);
    const baseR = Math.max(totalArc / TWO_PI, Math.max(...ring.map((h) => h.clusterRadius)) * 1.45);
    const rx = baseR * Math.sqrt(aspect);
    const ry = baseR / Math.sqrt(aspect);

    let angleCursor = -Math.PI * 0.78;
    for (let i = 0; i < ring.length; i++) {
      const span = (weights[i] / totalArc) * TWO_PI;
      const theta = angleCursor + span / 2;
      ring[i].cx = Math.cos(theta) * rx;
      ring[i].cy = Math.sin(theta) * ry;
      angleCursor += span;
    }
  } else {
    // Two concentric architectural rings: central high-degree hubs inside, layer-ordered domains outside
    const innerCount = n <= 9 ? 1 : n <= 13 ? 2 : n <= 18 ? 3 : 4;
    const centralRanked = [...drafts].sort((a, b) => {
      const coreBonusA =
        a.view.node.layer === 'core' || a.view.node.layer === 'data' || a.view.node.layer === 'api'
          ? 1.5
          : 0;
      const coreBonusB =
        b.view.node.layer === 'core' || b.view.node.layer === 'data' || b.view.node.layer === 'api'
          ? 1.5
          : 0;
      const scoreA = a.degree * 3 + coreBonusA;
      const scoreB = b.degree * 3 + coreBonusB;
      if (scoreB !== scoreA) return scoreB - scoreA;
      if (b.view.node.file_count !== a.view.node.file_count) {
        return b.view.node.file_count - a.view.node.file_count;
      }
      return a.view.node.id.localeCompare(b.view.node.id);
    });

    const innerSet = new Set(centralRanked.slice(0, innerCount).map((h) => h.view.node.id));
    const innerRing = drafts.filter((h) => innerSet.has(h.view.node.id)).sort(sortByLayer);
    const outerRing = drafts.filter((h) => !innerSet.has(h.view.node.id)).sort(sortByLayer);

    // Position inner hubs
    if (innerRing.length === 1) {
      innerRing[0].cx = 0;
      innerRing[0].cy = 0;
    } else if (innerRing.length === 2) {
      const sep = (innerRing[0].clusterRadius + innerRing[1].clusterRadius + clusterGap * 1.2) / 2;
      innerRing[0].cx = -sep;
      innerRing[0].cy = -10;
      innerRing[1].cx = sep;
      innerRing[1].cy = 10;
    } else {
      const inWeights = innerRing.map((h) => h.clusterRadius * 2 + clusterGap);
      const inTotal = inWeights.reduce((s, w) => s + w, 0);
      const inR = Math.max(inTotal / TWO_PI, Math.max(...innerRing.map((h) => h.clusterRadius)) * 1.35);
      const inRx = inR * 1.18;
      const inRy = inR / 1.12;
      let cursor = -Math.PI / 2;
      for (let i = 0; i < innerRing.length; i++) {
        const span = (inWeights[i] / inTotal) * TWO_PI;
        const theta = cursor + span / 2;
        innerRing[i].cx = Math.cos(theta) * inRx;
        innerRing[i].cy = Math.sin(theta) * inRy;
        cursor += span;
      }
    }

    const maxInnerExtent = Math.max(
      ...innerRing.map((h) => Math.hypot(h.cx, h.cy) + h.clusterRadius),
      0
    );
    const maxOuterCluster = Math.max(...outerRing.map((h) => h.clusterRadius), 40);

    // Position outer architectural ring cleanly outside inner extent
    const outWeights = outerRing.map((h) => h.clusterRadius * 2 + clusterGap);
    const outTotal = outWeights.reduce((s, w) => s + w, 0);
    const circRadius = outTotal / TWO_PI;
    const minRy = maxInnerExtent + maxOuterCluster + ringGap;
    const ry = Math.max(minRy, circRadius / Math.sqrt(aspect));
    const rx = Math.max(ry * aspect, circRadius * Math.sqrt(aspect));

    let cursor = -Math.PI * 0.82;
    for (let i = 0; i < outerRing.length; i++) {
      const span = (outWeights[i] / outTotal) * TWO_PI;
      const theta = cursor + span / 2;
      // Subtle alternating radial stagger for an organic Obsidian constellation silhouette
      const stagger = outerRing.length >= 6 ? (i % 2 === 0 ? 12 : -10) : 0;
      outerRing[i].cx = Math.cos(theta) * (rx + stagger);
      outerRing[i].cy = Math.sin(theta) * (ry + stagger);
      cursor += span;
    }
  }

  // Deterministic collision relaxation pass: strictly guarantees zero overlap between domain clusters
  const orderedForRelax = [...drafts].sort(sortByLayer);
  const minClearanceGap = compact ? 18 : 26;
  for (let iter = 0; iter < 36; iter++) {
    let moved = false;
    for (let i = 0; i < orderedForRelax.length; i++) {
      for (let j = i + 1; j < orderedForRelax.length; j++) {
        const a = orderedForRelax[i];
        const b = orderedForRelax[j];
        const dx = b.cx - a.cx;
        const dy = b.cy - a.cy;
        const dist = Math.hypot(dx, dy);
        const minDist = a.clusterRadius + b.clusterRadius + minClearanceGap;
        if (dist < minDist) {
          const overlap = (minDist - dist) / 2 + 0.5;
          const angle = dist > 0.001 ? Math.atan2(dy, dx) : (i + j) * 0.85;
          const ox = Math.cos(angle) * overlap;
          const oy = Math.sin(angle) * overlap;
          a.cx -= ox;
          a.cy -= oy;
          b.cx += ox;
          b.cy += oy;
          moved = true;
        }
      }
    }
    if (!moved) break;
  }

  // Compute constellation center before building outward-fanned orbital satellites
  const avgCx = drafts.reduce((s, h) => s + h.cx, 0) / drafts.length;
  const avgCy = drafts.reduce((s, h) => s + h.cy, 0) / drafts.length;

  // Build preliminary satellites and compute tight canvas bounding box
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;

  const prelimHubs = orderedForRelax.map((d) => {
    const outDist = Math.hypot(d.cx - avgCx, d.cy - avgCy);
    const outAngle = outDist > 12 ? Math.atan2(d.cy - avgCy, d.cx - avgCx) : -Math.PI / 2;
    const satellites = buildHubSatellites(
      d.view,
      d.cx,
      d.cy,
      d.hubRadius,
      d.orbitRadius,
      outAngle,
      compact
    );

    minX = Math.min(minX, d.cx - Math.max(d.hubRadius + 46, d.clusterRadius));
    maxX = Math.max(maxX, d.cx + Math.max(d.hubRadius + 46, d.clusterRadius));
    minY = Math.min(minY, d.cy - d.clusterRadius);
    maxY = Math.max(maxY, d.cy + Math.max(d.hubRadius + 42, d.clusterRadius));

    for (const sat of satellites) {
      if (sat.emerging) continue;
      minX = Math.min(minX, sat.cx - sat.radius - 18);
      maxX = Math.max(maxX, sat.cx + sat.radius + 18);
      minY = Math.min(minY, sat.cy - sat.radius - 18);
      maxY = Math.max(maxY, sat.cy + sat.radius + 18);
    }

    return { draft: d, satellites };
  });

  const padX = compact ? 52 : 76;
  const padY = compact ? 48 : 68;
  const shiftX = padX - minX;
  const shiftY = padY - minY;
  const width = Math.max(360, Math.round(maxX - minX + padX * 2));
  const height = Math.max(260, Math.round(maxY - minY + padY * 2));

  const hubs: PositionedGraphHubNode[] = [];
  const byId = new Map<string, PositionedGraphHubNode>();
  const repoId = domains[0]?.repoId ?? '';

  for (const { draft, satellites } of prelimHubs) {
    const cx = draft.cx + shiftX;
    const cy = draft.cy + shiftY;
    const shiftedSats: PositionedSubdomainSatellite[] = satellites.map((s) => {
      const satCx = s.cx + shiftX;
      const satCy = s.cy + shiftY;
      return {
        ...s,
        cx: satCx,
        cy: satCy,
        spokePath: buildSpokePath(cx, cy, draft.hubRadius, satCx, satCy, s.radius, s.angle)
      };
    });

    const hub: PositionedGraphHubNode = {
      view: draft.view,
      cx,
      cy,
      hubRadius: draft.hubRadius,
      orbitRadius: draft.orbitRadius,
      clusterRadius: draft.clusterRadius,
      x: cx - draft.hubRadius,
      y: cy - draft.hubRadius,
      width: draft.hubRadius * 2,
      height: draft.hubRadius * 2,
      satellites: shiftedSats
    };
    hubs.push(hub);
    byId.set(draft.view.node.id, hub);
  }

  const shiftedCenter = { x: avgCx + shiftX, y: avgCy + shiftY };

  // Build obstacle-avoiding curved cross-domain edges with live synapse states
  const transitionByPair = new Map<string, LiveSynapseTransition>();
  for (const tr of liveTransitions) {
    const key = tr.from < tr.to ? `${tr.from}::${tr.to}` : `${tr.to}::${tr.from}`;
    transitionByPair.set(key, tr);
  }

  const coveredTransitionPairs = new Set<string>();
  const positionedEdges: PositionedGraphEdge[] = [];

  for (let i = 0; i < edges.length; i++) {
    const e = edges[i];
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) continue;

    const pairKey = e.from < e.to ? `${e.from}::${e.to}` : `${e.to}::${e.from}`;
    const tr = transitionByPair.get(pairKey);
    if (tr) coveredTransitionPairs.add(pairKey);

    const sharedTasks = a.view.activity.touchedByTaskIds.filter((tid) =>
      b.view.activity.touchedByTaskIds.includes(tid)
    );
    const aActive =
      a.view.activity.stationedTaskIds.length > 0 || a.view.activity.heat > 0.15;
    const bActive =
      b.view.activity.stationedTaskIds.length > 0 || b.view.activity.heat > 0.15;

    let synapseState: SynapseState = 'idle';
    let activityKind: SynapseActivityKind | null = null;
    let taskIds: string[] = [];

    if (tr) {
      synapseState = 'firing';
      activityKind = tr.kind;
      taskIds = tr.taskIds;
    } else if (sharedTasks.length > 0) {
      synapseState = 'firing';
      const anyEdit = sharedTasks.some(
        (tid) =>
          a.view.activity.editingTaskIds.includes(tid) ||
          b.view.activity.editingTaskIds.includes(tid)
      );
      activityKind = anyEdit ? 'edit' : 'read';
      taskIds = sharedTasks;
    } else if (aActive || bActive) {
      synapseState = 'warm';
      activityKind =
        a.view.activity.edits > 0 || b.view.activity.edits > 0 ? 'edit' : 'read';
      taskIds = Array.from(
        new Set([
          ...a.view.activity.stationedTaskIds,
          ...b.view.activity.stationedTaskIds,
          ...a.view.activity.touchedByTaskIds,
          ...b.view.activity.touchedByTaskIds
        ])
      );
    }

    const flowFrom = tr ? (byId.get(tr.from) ?? a) : a;
    const flowTo = tr ? (byId.get(tr.to) ?? b) : b;
    const geom = buildObsidianEdgePath(flowFrom, flowTo, hubs, shiftedCenter);
    const overlapRisk =
      synapseState !== 'idle' &&
      (a.view.activity.overlapRisk || b.view.activity.overlapRisk);

    positionedEdges.push({
      id: `${repoId}:graph:${e.from}->${e.to}-${i}`,
      from: tr ? tr.from : e.from,
      to: tr ? tr.to : e.to,
      repoId,
      label: e.label,
      kind: e.kind,
      path: geom.path,
      labelX: geom.labelX,
      labelY: geom.labelY,
      active: synapseState !== 'idle',
      synapseState,
      activityKind,
      overlapRisk,
      taskIds
    });
  }

  // Emit subtle transient live-activity arcs when a thread traverses two domains with no static edge
  let transientCount = 0;
  for (const tr of liveTransitions) {
    if (transientCount >= 12) break;
    const pairKey = tr.from < tr.to ? `${tr.from}::${tr.to}` : `${tr.to}::${tr.from}`;
    if (coveredTransitionPairs.has(pairKey)) continue;
    const a = byId.get(tr.from);
    const b = byId.get(tr.to);
    if (!a || !b) continue;
    const geom = buildObsidianEdgePath(a, b, hubs, shiftedCenter);

    positionedEdges.push({
      id: `${repoId}:graph:live:${tr.from}->${tr.to}`,
      from: tr.from,
      to: tr.to,
      repoId,
      label: tr.kind === 'edit' ? 'live edit flow' : 'live read flow',
      kind: 'live_flow',
      path: geom.path,
      labelX: geom.labelX,
      labelY: geom.labelY,
      active: true,
      synapseState: 'firing',
      activityKind: tr.kind,
      overlapRisk: a.view.activity.overlapRisk || b.view.activity.overlapRisk,
      taskIds: tr.taskIds,
      transient: true
    });
    transientCount += 1;
  }

  return { width, height, hubs, edges: positionedEdges };
}

/**
 * Unified spatial Obsidian-style Graph canvas layout supporting both single-repo
 * (frameless open constellation) and multi-repo (side-by-side spatial zones with curved cross-repo bridges).
 */
export function layoutUnifiedObsidianCanvas(
  frames: readonly RepoNetworkFrame[],
  bridges: readonly CrossRepoBridge[]
): UnifiedObsidianCanvasLayout {
  if (frames.length === 0) {
    return {
      width: 640,
      height: 360,
      zones: [],
      hubs: [],
      edges: [],
      bridges: []
    };
  }

  if (frames.length === 1) {
    const frame = frames[0];
    const appBuckets = partitionMonorepoAppBuckets(frame);
    if (appBuckets.length >= 2) {
      const zoneGapX = 96;
      const zoneGapY = 84;
      const outerPadX = 56;
      const outerPadY = 72;
      const zonePad = 20;
      const maxPerRow = appBuckets.length <= 2 ? appBuckets.length : appBuckets.length === 4 ? 2 : 3;

      const subLayouts = appBuckets.map((bucket) => ({
        bucket,
        layout: layoutObsidianGraph(bucket.domains, bucket.edges, {
          compact: true,
          liveTransitions: bucket.liveTransitions
        })
      }));

      const rows: Array<typeof subLayouts> = [];
      for (let i = 0; i < subLayouts.length; i += maxPerRow) {
        rows.push(subLayouts.slice(i, i + maxPerRow));
      }

      const zones: PositionedRepoZone[] = [];
      const allHubs: PositionedGraphHubNode[] = [];
      const allEdges: PositionedGraphEdge[] = [];
      const anchorByApp = new Map<string, PositionedGraphHubNode>();

      let cursorY = outerPadY;
      let maxWorldX = 0;

      for (const row of rows) {
        let cursorX = outerPadX;
        const rowMaxH = Math.max(...row.map((r) => r.layout.height), 260);

        for (const { bucket, layout } of row) {
          const offsetX = cursorX;
          const offsetY = cursorY + Math.round((rowMaxH - layout.height) / 2);

          zones.push({
            repoId: frame.index.project_id,
            repoName: bucket.app.label,
            zoneKind: 'app',
            appId: bucket.app.id,
            appKind: bucket.app.kind,
            runtime: bucket.app.runtime ?? null,
            primary: Boolean(bucket.app.primary),
            architectureSummary: bucket.app.summary,
            isActive: bucket.activeTaskIds.length > 0,
            activeTaskCount: bucket.activeTaskIds.length,
            overlapCount: bucket.overlapCount,
            totalReads: bucket.totalReads,
            totalEdits: bucket.totalEdits,
            totalDomains: bucket.domains.length,
            focusedDomains: bucket.focusedCount,
            x: offsetX - zonePad,
            y: offsetY - zonePad,
            width: layout.width + zonePad * 2,
            height: layout.height + zonePad * 2
          });

          const localHubs: PositionedGraphHubNode[] = [];
          const localHubById = new Map<string, PositionedGraphHubNode>();
          let bestAnchor: PositionedGraphHubNode | null = null;

          for (const h of layout.hubs) {
            const cx = h.cx + offsetX;
            const cy = h.cy + offsetY;
            const shiftedSats = h.satellites.map((s) => {
              const satCx = s.cx + offsetX;
              const satCy = s.cy + offsetY;
              return {
                ...s,
                cx: satCx,
                cy: satCy,
                spokePath: buildSpokePath(cx, cy, h.hubRadius, satCx, satCy, s.radius, s.angle)
              };
            });
            const shifted: PositionedGraphHubNode = {
              ...h,
              cx,
              cy,
              x: cx - h.hubRadius,
              y: cy - h.hubRadius,
              satellites: shiftedSats
            };
            allHubs.push(shifted);
            localHubs.push(shifted);
            localHubById.set(h.view.node.id, shifted);
            if (!bestAnchor || shifted.view.node.file_count > bestAnchor.view.node.file_count) {
              bestAnchor = shifted;
            }
          }
          if (bestAnchor) anchorByApp.set(bucket.app.id, bestAnchor);

          const zoneCenter = {
            x: offsetX + layout.width / 2,
            y: offsetY + layout.height / 2
          };

          for (const edge of layout.edges) {
            const a = localHubById.get(edge.from);
            const b = localHubById.get(edge.to);
            if (!a || !b) continue;
            const geom = buildObsidianEdgePath(a, b, localHubs, zoneCenter);
            allEdges.push({
              ...edge,
              path: geom.path,
              labelX: geom.labelX,
              labelY: geom.labelY
            });
          }

          cursorX += layout.width + zoneGapX;
          maxWorldX = Math.max(maxWorldX, offsetX + layout.width + zonePad);
        }

        cursorY += rowMaxH + zoneGapY;
      }

      const worldWidth = Math.max(640, maxWorldX + outerPadX);
      const worldHeight = Math.max(360, cursorY - zoneGapY + outerPadY + zonePad);
      const worldCenter = { x: worldWidth / 2, y: worldHeight / 2 };

      const appBridges: PositionedCrossRepoBridge[] = [];
      for (const ae of frame.index.app_edges ?? []) {
        const a = anchorByApp.get(ae.from);
        const b = anchorByApp.get(ae.to);
        if (!a || !b) continue;
        const geom = buildObsidianEdgePath(a, b, allHubs, worldCenter);
        const active =
          a.view.activity.stationedTaskIds.length > 0 ||
          b.view.activity.stationedTaskIds.length > 0 ||
          a.view.activity.heat > 0.15 ||
          b.view.activity.heat > 0.15;
        appBridges.push({
          id: `app-bridge:${ae.from}->${ae.to}`,
          fromRepoId: frame.index.project_id,
          fromDomainId: a.view.node.id,
          fromLabel: a.view.appLabel ?? a.view.node.label,
          toRepoId: frame.index.project_id,
          toDomainId: b.view.node.id,
          toLabel: b.view.appLabel ?? b.view.node.label,
          reason: ae.label || 'depends on',
          path: geom.path,
          active
        });
      }

      return {
        width: worldWidth,
        height: worldHeight,
        zones,
        hubs: allHubs,
        edges: allEdges,
        bridges: appBridges
      };
    }

    const single = layoutObsidianGraph(frame.allDomains, frame.allEdges, {
      compact: false,
      liveTransitions: frame.liveTransitions
    });
    return {
      width: single.width,
      height: single.height,
      zones: [],
      hubs: single.hubs,
      edges: single.edges,
      bridges: []
    };
  }

  const zoneGapX = 112;
  const zoneGapY = 88;
  const outerPadX = 56;
  const outerPadY = 64;
  const zonePad = 18;
  const maxPerRow = frames.length === 4 ? 2 : frames.length;

  const subLayouts = frames.map((frame) => ({
    frame,
    layout: layoutObsidianGraph(frame.allDomains, frame.allEdges, {
      compact: true,
      liveTransitions: frame.liveTransitions
    })
  }));

  const rows: Array<typeof subLayouts> = [];
  for (let i = 0; i < subLayouts.length; i += maxPerRow) {
    rows.push(subLayouts.slice(i, i + maxPerRow));
  }

  const zones: PositionedRepoZone[] = [];
  const allHubs: PositionedGraphHubNode[] = [];
  const allEdges: PositionedGraphEdge[] = [];
  const worldHubMap = new Map<string, PositionedGraphHubNode>();

  let cursorY = outerPadY;
  let maxWorldX = 0;

  for (const row of rows) {
    let cursorX = outerPadX;
    const rowMaxH = Math.max(...row.map((r) => r.layout.height), 260);

    for (const { frame, layout } of row) {
      const offsetX = cursorX;
      const offsetY = cursorY + Math.round((rowMaxH - layout.height) / 2);

      zones.push({
        repoId: frame.index.project_id,
        repoName: frame.index.repo_name,
        architectureSummary: frame.index.architecture_summary,
        isActive: frame.isActive,
        activeTaskCount: frame.activeTaskIds.length,
        overlapCount: frame.overlapCount,
        totalReads: frame.totalReads,
        totalEdits: frame.totalEdits,
        totalDomains: frame.allDomains.length,
        focusedDomains: frame.visibleDomains.length,
        x: offsetX - zonePad,
        y: offsetY - zonePad,
        width: layout.width + zonePad * 2,
        height: layout.height + zonePad * 2
      });

      const localHubs: PositionedGraphHubNode[] = [];
      const localHubById = new Map<string, PositionedGraphHubNode>();

      for (const h of layout.hubs) {
        const cx = h.cx + offsetX;
        const cy = h.cy + offsetY;
        const shiftedSats = h.satellites.map((s) => {
          const satCx = s.cx + offsetX;
          const satCy = s.cy + offsetY;
          return {
            ...s,
            cx: satCx,
            cy: satCy,
            spokePath: buildSpokePath(cx, cy, h.hubRadius, satCx, satCy, s.radius, s.angle)
          };
        });
        const shifted: PositionedGraphHubNode = {
          ...h,
          cx,
          cy,
          x: cx - h.hubRadius,
          y: cy - h.hubRadius,
          satellites: shiftedSats
        };
        allHubs.push(shifted);
        localHubs.push(shifted);
        localHubById.set(h.view.node.id, shifted);
        worldHubMap.set(`${frame.index.project_id}::${h.view.node.id}`, shifted);
      }

      const zoneCenter = {
        x: offsetX + layout.width / 2,
        y: offsetY + layout.height / 2
      };

      for (const edge of layout.edges) {
        const a = localHubById.get(edge.from);
        const b = localHubById.get(edge.to);
        if (!a || !b) continue;
        const geom = buildObsidianEdgePath(a, b, localHubs, zoneCenter);
        allEdges.push({
          ...edge,
          path: geom.path,
          labelX: geom.labelX,
          labelY: geom.labelY
        });
      }

      cursorX += layout.width + zoneGapX;
      maxWorldX = Math.max(maxWorldX, offsetX + layout.width + zonePad);
    }

    cursorY += rowMaxH + zoneGapY;
  }

  const worldWidth = Math.max(640, maxWorldX + outerPadX);
  const worldHeight = Math.max(360, cursorY - zoneGapY + outerPadY + zonePad);
  const worldCenter = { x: worldWidth / 2, y: worldHeight / 2 };

  const positionedBridges: PositionedCrossRepoBridge[] = [];
  for (const bridge of bridges) {
    const a = worldHubMap.get(`${bridge.fromRepoId}::${bridge.fromDomainId}`);
    const b = worldHubMap.get(`${bridge.toRepoId}::${bridge.toDomainId}`);
    if (!a || !b) continue;
    const geom = buildObsidianEdgePath(a, b, allHubs, worldCenter);
    const active =
      a.view.activity.stationedTaskIds.length > 0 ||
      b.view.activity.stationedTaskIds.length > 0 ||
      a.view.activity.heat > 0.15 ||
      b.view.activity.heat > 0.15;

    positionedBridges.push({
      ...bridge,
      path: geom.path,
      active
    });
  }

  return {
    width: worldWidth,
    height: worldHeight,
    zones,
    hubs: allHubs,
    edges: allEdges,
    bridges: positionedBridges
  };
}
