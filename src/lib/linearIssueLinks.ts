import { createSubscriber } from 'svelte/reactivity';
import { isArtifactTarget, isStatusRef, STATUS_TOKEN_RE, stripStatusRefs, unescapeLinkName } from './markdownInline';
import type { LinearWorkspace } from './types';

let workspace: LinearWorkspace | undefined;
let signature = '';
let notify: (() => void) | undefined;

// Lets `$derived` renders pick up links once the workspace arrives after they first ran.
const subscribe = createSubscriber((update) => {
  notify = update;
  return () => {
    notify = undefined;
  };
});

function signatureOf(next: LinearWorkspace | undefined): string {
  return next ? `${next.url_key}:${next.team_keys.join(',')}` : '';
}

export function setLinearWorkspace(next: LinearWorkspace | undefined): void {
  const nextSignature = signatureOf(next);
  if (nextSignature === signature) return;
  workspace = next;
  signature = nextSignature;
  notify?.();
}

export function linearWorkspaceSignature(): string {
  subscribe();
  return signature;
}

export function linearWorkspaceTeamKeys(): readonly string[] {
  subscribe();
  return workspace?.team_keys ?? [];
}

// Rejects keys that are part of a path, branch name, file name, anchor or query string.
const ISSUE_KEY_RE =
  /(?<![\p{L}\p{N}_#\\.=-]|(?<!\d)\/)([A-Z][A-Z0-9]{1,9})-\d+(?![\p{L}\p{N}_=]|-[\p{L}\p{N}]|\.[\p{L}\p{N}]|\/\p{Ll})/gu;

/**
 * Only keys of a known team link, so `UTF-8` or `SHA-256` stay text; without a workspace
 * nothing does.
 */
function issueUrlFor(team: string, key: string): string | undefined {
  subscribe();
  if (!workspace?.team_keys.includes(team)) return undefined;
  return `https://linear.app/${encodeURIComponent(workspace.url_key)}/issue/${key}`;
}

/** `text` must already have code, links and URLs taken out, as Markdown rendering does. */
export function replaceIssueKeys(
  text: string,
  toLink: (key: string, href: string) => string
): string {
  return text.replace(ISSUE_KEY_RE, (key: string, team: string) => {
    const href = issueUrlFor(team, key);
    return href ? toLink(key, href) : key;
  });
}

export type TextSegment = { text: string; href: string | undefined };

export function issueUrl(key: string): string | undefined {
  return issueUrlFor(key.slice(0, key.lastIndexOf('-')), key);
}

function splitKeys(text: string): TextSegment[] {
  const segments: TextSegment[] = [];
  let cursor = 0;
  for (const match of text.matchAll(ISSUE_KEY_RE)) {
    const href = issueUrlFor(match[1], match[0]);
    if (!href) continue;
    if (match.index > cursor) segments.push({ text: text.slice(cursor, match.index), href: undefined });
    segments.push({ text: match[0], href });
    cursor = match.index + match[0].length;
  }
  if (cursor < text.length) segments.push({ text: text.slice(cursor), href: undefined });
  return segments;
}

/** For plain-text titles, which are not Markdown and so must not be injected as HTML. */
export function splitIssueKeys(text: string): TextSegment[] {
  return splitKeys(stripStatusRefs(text));
}

export interface StatusSegment {
  text: string;
  ref: string | undefined;
  artifact?: string;
}

/** Like `splitIssueKeys`, for text that shows a live status beside what it names. */
export function splitStatusRefs(text: string): StatusSegment[] {
  const segments: StatusSegment[] = [];
  const pushPlain = (plain: string) => {
    for (const part of splitKeys(plain)) {
      segments.push({ text: part.text, ref: part.href ? part.text : undefined });
    }
  };
  let cursor = 0;
  for (const match of text.matchAll(STATUS_TOKEN_RE)) {
    const { name, scheme, target } = match.groups ?? {};
    const ref = target?.trim() ?? match[0];
    const words = name === undefined ? match[0] : unescapeLinkName(name);
    pushPlain(text.slice(cursor, match.index));
    segments.push(
      scheme === 'artifact'
        ? { text: words, ref: undefined, artifact: isArtifactTarget(ref) ? ref : undefined }
        : { text: words, ref: isStatusRef(ref) ? ref : undefined }
    );
    cursor = match.index + match[0].length;
  }
  pushPlain(text.slice(cursor));
  return segments;
}
