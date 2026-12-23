import type { OrchArtifact } from './types';

const SHELL_EXTENSIONS = ['.sh', '.bash', '.zsh', '.command'] as const;
const ALLOWED_SHELLS = new Set(['bash', 'zsh', 'sh', 'dash', 'ksh', 'fish']);

export function hasShellScriptExtension(name: string | null | undefined): boolean {
  if (!name) return false;
  const lower = name.trim().toLowerCase();
  return SHELL_EXTENSIONS.some((ext) => lower.endsWith(ext));
}

/**
 * Parses a leading `#!` shebang line and returns an allowlisted shell interpreter
 * (`bash`, `zsh`, `sh`, `dash`, `ksh`, `fish`), or `null` if not a shell shebang.
 */
export function detectShellShebang(content: string | null | undefined): string | null {
  if (!content) return null;
  const cleaned = content.replace(/^\uFEFF/, '');
  const nlIdx = cleaned.indexOf('\n');
  const firstLine = (nlIdx >= 0 ? cleaned.slice(0, nlIdx) : cleaned).trim();
  if (!firstLine.startsWith('#!')) return null;

  const rest = firstLine.slice(2).trim();
  if (!rest) return null;
  const tokens = rest.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return null;

  const baseName = (tok: string) => tok.split('/').pop()?.toLowerCase() ?? tok.toLowerCase();
  const first = baseName(tokens[0]);

  let candidate: string | undefined;
  if (first === 'env') {
    const nonFlag = tokens.slice(1).find((t) => !t.startsWith('-'));
    candidate = nonFlag ? baseName(nonFlag) : undefined;
  } else {
    candidate = first;
  }

  return candidate && ALLOWED_SHELLS.has(candidate) ? candidate : null;
}

/**
 * Returns true if an Orchestrator artifact is a runnable shell script (`.sh` / `.bash` /
 * `.zsh` / `.command` extension on title or path, or a shell shebang in its content).
 */
export function isShellScriptArtifact(
  artifact: Pick<OrchArtifact, 'kind' | 'title' | 'path' | 'content'> | null | undefined,
  loadedContent?: string | null
): boolean {
  if (!artifact) return false;
  if (artifact.kind !== 'doc' && artifact.kind !== 'spec') return false;
  if (hasShellScriptExtension(artifact.title)) return true;
  if (hasShellScriptExtension(artifact.path)) return true;
  const text = loadedContent ?? artifact.content;
  return detectShellShebang(text) !== null;
}

/**
 * Resolves the shell interpreter name (`bash`, `zsh`, `sh`, etc.) for display and manual commands.
 */
export function resolveShellInterpreter(
  content: string | null | undefined,
  pathOrTitle?: string | null
): string {
  const fromShebang = detectShellShebang(content);
  if (fromShebang) return fromShebang;
  if (pathOrTitle?.trim().toLowerCase().endsWith('.zsh')) return 'zsh';
  return 'bash';
}

/** POSIX single-quote escaping safe for any path or argument. */
export function shellQuoteArg(arg: string): string {
  if (/^[A-Za-z0-9_./:@%+=,-]+$/.test(arg)) return arg;
  return `'${arg.replace(/'/g, `'\\''`)}'`;
}

/** Builds a safe copyable fallback command like `bash '/path/to/my script.sh'`. */
export function buildManualRunCommand(
  diskPath: string | null | undefined,
  interpreter = 'bash'
): string | null {
  const trimmed = diskPath?.trim();
  if (!trimmed) return null;
  const safeInterp = ALLOWED_SHELLS.has(interpreter) ? interpreter : 'bash';
  return `${safeInterp} ${shellQuoteArg(trimmed)}`;
}

export function formatCwdShort(cwd: string | null | undefined): string {
  if (!cwd) return '';
  const trimmed = cwd.trim();
  if (!trimmed) return '';
  const normalized = trimmed.replace(/\\/g, '/');
  const homeMatch = normalized.match(/^\/(?:Users|home)\/[^/]+(\/.*)?$/);
  if (homeMatch) {
    const rest = homeMatch[1] ?? '';
    if (!rest || rest === '/') return '~';
    const parts = rest.split('/').filter(Boolean);
    if (parts.length <= 2) return `~/${parts.join('/')}`;
    return `~/…/${parts.slice(-2).join('/')}`;
  }
  const parts = normalized.split('/').filter(Boolean);
  if (parts.length <= 2) return normalized;
  return `…/${parts.slice(-2).join('/')}`;
}

export function formatCwdSourceLabel(
  source: 'helium' | 'workspace' | 'explicit' | 'home' | string | null | undefined
): string {
  switch (source) {
    case 'helium':
      return 'Selected by Helium';
    case 'workspace':
      return 'Task workspace';
    case 'explicit':
      return 'Custom directory';
    case 'home':
      return 'Home directory';
    default:
      return 'Working directory';
  }
}

export function formatScriptExitStatus(
  status: string | null | undefined,
  exitCode: number | null | undefined
): { tone: 'running' | 'success' | 'error'; label: string } {
  if (status === 'running') {
    return { tone: 'running', label: 'Running' };
  }
  if (exitCode === 0) {
    return { tone: 'success', label: '✓ Exited 0' };
  }
  if (exitCode !== null && exitCode !== undefined) {
    return { tone: 'error', label: `✗ Exited ${exitCode}` };
  }
  return { tone: 'error', label: 'Exited' };
}
