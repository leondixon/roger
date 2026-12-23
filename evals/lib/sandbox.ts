import path from 'node:path';
import type { AgentCli } from '../types';

export interface SandboxPaths {
  cli: AgentCli;
  home: string;
  tmp: string;
  /** Harness temp root holding the runs, shared deps and warm targets. */
  root: string;
  runs: string;
  run: string;
  /** This run's own TMPDIR, inside `root`. */
  runTmp: string;
  repoRoot: string;
  /** Entries already in the shared temp folders: other people's files, some holding real fixes. */
  existingTemp: string[];
}

const quote = (value: string) => `"${value.replace(/[\\"]/g, '\\$&')}"`;
const escapeRegex = (value: string) => value.replace(/[.*+?^${}()|[\]\\"]/g, '\\$&');
const subpath = (value: string) => `(subpath ${quote(value)})`;

export function buildProfile({ cli, home, tmp, root, runs, run, runTmp, repoRoot, existingTemp }: SandboxPaths): string {
  const writable = [
    run,
    '/dev',
    tmp,
    '/private/tmp',
    `${home}/.gemini/antigravity-cli`,
    `${home}/.claude`,
    `${home}/.cargo`,
    `${home}/.gemini/config/projects`,
    `${home}/Library/Caches`,
    `${home}/Library/Keychains`
  ];
  const hidden = [
    `${home}/Documents`,
    `${home}/.agents`,
    `${home}/Library/Application Support/Clankers`,
    `${home}/.gemini/config/plugins`,
    repoRoot
  ];
  // Claude Code names its scratch folder after the cwd, so a run's own ends in `-runs-<id>`.
  const claudeScratch = '^/private/tmp/claude-[0-9]+/';
  const own = `${subpath(run)} ${subpath(runTmp)}`;
  const otherData = [
    `(regex #"^${escapeRegex(runs)}/[^/]+/")`,
    `(regex #"^${escapeRegex(`${root}/tmp`)}/[^/]+/")`,
    // The harness's git copies hold other runs' staged diffs.
    subpath(`${root}/git`),
    // Session logs and loose files of every other Claude session.
    `(regex #"${claudeScratch}[^/]")`,
    // Listed one by one: macOS `mktemp` ignores TMPDIR, so a pattern would also hide a run's own.
    ...existingTemp.map(subpath)
  ];
  const lines = [
    '(version 1)',
    '(allow default)',
    '(deny file-write*)',
    `(allow file-write* ${writable.map(subpath).join(' ')} (regex #"^${escapeRegex(home)}/\\.claude\\.json"))`,
    // Seatbelt takes the last matching rule: the whole temp root is closed, then this run reopened.
    `(deny file-write* ${subpath(root)})`,
    `(allow file-write* ${own})`,
    `(deny file-read* ${hidden.map(subpath).join(' ')} (literal ${quote(`${home}/.gemini/config/mcp_config.json`)}))`,
    `(deny file-read-data ${otherData.join(' ')})`,
    // `file-read-data` is named again: a `file-read*` allow does not override a specific deny.
    `(allow file-read* file-read-data ${own} (regex #"${claudeScratch}[^/]*-runs-${escapeRegex(path.basename(run))}(/|$)"))`,
    cli === 'agy'
      ? `(deny file-read* ${subpath(`${home}/.claude`)})`
      : `(deny file-read* ${subpath(`${home}/.claude/projects`)} (literal ${quote(`${home}/.claude/CLAUDE.md`)}))`
  ];
  return `${lines.join('\n')}\n`;
}
