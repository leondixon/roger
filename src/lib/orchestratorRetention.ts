import type { Project, ToolCallRecord } from './types';

export function repoIndexProjectSet(projects: readonly Pick<Project, 'id' | 'path'>[]): string {
  return JSON.stringify(projects.map((p) => [p.id, p.path]).sort());
}

export function keptTaskDetailIds(
  recent: readonly string[],
  pinned: ReadonlySet<string>,
  limit: number
): string[] {
  let spare = limit - recent.filter((id) => pinned.has(id)).length;
  return recent.filter((id) => pinned.has(id) || spare-- > 0);
}

/** why: outputs can hold megabytes of base64 screenshots, and no Orchestrator view of live work reads them. */
export function withoutToolOutput({ output: _output, ...toolCall }: ToolCallRecord): ToolCallRecord {
  return toolCall;
}
