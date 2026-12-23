import { sortArtifactsNewestFirst } from './orchestratorArtifacts';
import type { OrchArtifact } from './types';

/** A workspace file opened read-only in the Orchestrator inspector. */
export interface OrchestratorFileTarget {
  kind: 'file';
  /** Thread whose folder the path is read from; `null` reads from Roger's own chat. */
  taskId: string | null;
  path: string;
  lineStart?: number;
  lineEnd?: number;
}

export function fileTargetsEqual(a: OrchestratorFileTarget, b: OrchestratorFileTarget): boolean {
  return (
    a.taskId === b.taskId &&
    a.path === b.path &&
    a.lineStart === b.lineStart &&
    a.lineEnd === b.lineEnd
  );
}

export function findArtifactForPath(
  artifacts: readonly OrchArtifact[],
  filePath: string,
  taskId: string | null
): OrchArtifact | null {
  const matches = artifacts.filter(
    (a) =>
      (!taskId || a.task_id === taskId) &&
      a.path &&
      (filePath === a.path || filePath.endsWith(`/${a.path}`))
  );
  return sortArtifactsNewestFirst(matches)[0] ?? null;
}

const IMAGE_PATH_RE = /\.(png|jpe?g|gif|webp|svg)$/i;

export function isImagePath(path: string): boolean {
  return IMAGE_PATH_RE.test(path);
}

/** Resolves a link or image found inside a document against that document's folder. */
export function resolveDocRelativePath(baseDocPath: string, target: string): string {
  const trimmed = target.trim();
  if (!trimmed) return '';
  if (trimmed.startsWith('/') || trimmed.startsWith('~/') || /^[A-Za-z]:[\\/]/.test(trimmed)) {
    return trimmed;
  }
  const base = baseDocPath.replace(/\\/g, '/');
  const isAbsolute = base.startsWith('/');
  const segments = base.split('/').filter(Boolean);
  segments.pop();
  // `..` never climbs above `/` or a Windows drive root.
  const drive = !isAbsolute && /^[A-Za-z]:$/.test(segments[0] ?? '') ? segments.shift()! : null;
  const rooted = isAbsolute || drive !== null;
  for (const part of trimmed.replace(/\\/g, '/').split('/')) {
    if (!part || part === '.') continue;
    if (part !== '..') segments.push(part);
    else if (segments.length > 0 && segments[segments.length - 1] !== '..') segments.pop();
    else if (!rooted) segments.push('..');
  }
  const joined = [drive, ...segments].filter(Boolean).join('/');
  return isAbsolute ? `/${joined}` : joined;
}
