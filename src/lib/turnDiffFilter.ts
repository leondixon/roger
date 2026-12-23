function normalizePath(path: string): string {
  return path.trim().replace(/\\/g, '/').replace(/^\.\//, '').replace(/\/+$/, '');
}

function basename(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

/**
 * Whether a repo-relative diff path is one of the files a turn touched. Turn paths come from tool
 * calls and may be absolute or relative to a sub-directory, so suffix matches count. Bare filenames
 * fall back to basename; paths with directories never do, to avoid matching every `index.ts`.
 */
export function matchesTurnFile(diffPath: string, turnFiles: string[]): boolean {
  const target = normalizePath(diffPath);
  if (!target) return false;
  return turnFiles.some((raw) => {
    const turn = normalizePath(raw);
    if (!turn) return false;
    if (turn === target) return true;
    if (turn.endsWith(`/${target}`) || target.endsWith(`/${turn}`)) return true;
    return !turn.includes('/') && basename(target) === turn;
  });
}

export function filterByTurnFiles<T>(
  items: T[],
  turnFiles: string[],
  pathsOf: (item: T) => string[]
): T[] {
  return items.filter((item) => pathsOf(item).some((p) => matchesTurnFile(p, turnFiles)));
}
