import { closeOpenFence } from './markdown';
import type { AttachedContextItem, LinearIssue, SkillInfo } from './types';

export interface AtTriggerMatch {
  /** Query text after the leading `@` */
  query: string;
  /** Start index of the `@` character in the draft */
  start: number;
  /** End index (cursor position) of the active `@` token */
  end: number;
}

export interface LinearIssuePreviewData {
  code: string;
  title: string;
  description: string;
  status: string;
  priority: string;
  assignee: string;
  labels: string[];
  url: string | null;
}

export interface TruncatedText {
  text: string;
  truncated: boolean;
}

export function issueCode(issue: LinearIssue): string {
  return issue.identifier || issue.id;
}

export function issueStateText(issue: LinearIssue): string {
  if (typeof issue.status === 'string' && issue.status) return issue.status;
  if (typeof issue.state === 'string' && issue.state) return issue.state;
  if (issue.state && typeof issue.state === 'object' && issue.state.name) return issue.state.name;
  return '';
}

export function issueAssigneeText(issue: LinearIssue): string {
  if (!issue.assignee) return '';
  if (typeof issue.assignee === 'string') return issue.assignee;
  return issue.assignee.name || '';
}

export function issuePriorityText(issue: LinearIssue): string {
  if (typeof issue.priority_label === 'string' && issue.priority_label.trim()) {
    return issue.priority_label.trim();
  }
  if (typeof issue.priority === 'string' && issue.priority.trim()) {
    return issue.priority.trim();
  }
  if (typeof issue.priority === 'number' && issue.priority > 0) {
    const map: Record<number, string> = { 1: 'Urgent', 2: 'High', 3: 'Medium', 4: 'Low' };
    return map[issue.priority] ?? String(issue.priority);
  }
  return '';
}

export function issueToPreviewData(issue: LinearIssue): LinearIssuePreviewData {
  const priority = issuePriorityText(issue);
  return {
    code: issueCode(issue),
    title: issue.title || issueCode(issue),
    description: (issue.description ?? '').trim(),
    status: issueStateText(issue),
    priority: /^(none|no priority)$/i.test(priority) ? '' : priority,
    assignee: issueAssigneeText(issue),
    labels: Array.isArray(issue.labels) ? issue.labels.filter((l): l is string => typeof l === 'string' && l.trim().length > 0) : [],
    url: issue.url ?? null
  };
}

/**
 * Build the AttachedContextItem payload for a Linear issue so backend
 * context injection (`fetch_context_prompt_block`) and UI preview popups both
 * have complete metadata.
 */
export function buildLinearContextItem(issue: LinearIssue): AttachedContextItem {
  const preview = issueToPreviewData(issue);
  const commentsSnippet = (issue.comments ?? [])
    .slice(-3)
    .map((c) => `${c.author || c.user || 'User'}: ${c.body}`)
    .join('\n');
  const snippetParts = [
    `${preview.code}: ${preview.title}`,
    preview.status ? `Status: ${preview.status}` : '',
    preview.description ? preview.description : '',
    commentsSnippet ? `Recent comments:\n${commentsSnippet}` : ''
  ].filter(Boolean);

  return {
    id: `linear:${preview.code}`,
    kind: 'linear',
    ref_id: preview.code,
    title: `${preview.code} ${preview.title}`,
    subtitle: preview.status || 'Linear issue',
    url: preview.url,
    snippet: snippetParts.join('\n\n'),
    metadata: {
      status: preview.status,
      priority: preview.priority,
      assignee: preview.assignee,
      labels: preview.labels,
      title: preview.title,
      description: preview.description
    }
  };
}

/**
 * Extract structured preview data from a Linear AttachedContextItem (works for
 * both freshly attached items with rich metadata and older persisted items).
 */
export function extractLinearPreviewFromContextItem(
  item: AttachedContextItem
): LinearIssuePreviewData {
  const meta =
    item.metadata && typeof item.metadata === 'object'
      ? (item.metadata as Record<string, unknown>)
      : {};
  const code = item.ref_id || item.id.replace(/^linear:/, '');

  let title = typeof meta.title === 'string' && meta.title.trim() ? meta.title.trim() : '';
  if (!title) {
    const rawTitle = (item.title || '').trim();
    if (code && rawTitle.toLowerCase().startsWith(code.toLowerCase())) {
      title = rawTitle.slice(code.length).replace(/^[\s:—–-]+/, '').trim();
    }
    if (!title) title = rawTitle || code;
  }

  let status = typeof meta.status === 'string' ? meta.status.trim() : '';
  if (!status && item.subtitle && item.subtitle !== 'Linear issue') {
    status = item.subtitle.trim();
  }

  const rawPriority =
    typeof meta.priority === 'string'
      ? meta.priority.trim()
      : typeof meta.priority === 'number' && meta.priority > 0
        ? String(meta.priority)
        : '';
  const priority = /^(none|no priority)$/i.test(rawPriority) ? '' : rawPriority;
  const assignee = typeof meta.assignee === 'string' ? meta.assignee.trim() : '';
  const labels = Array.isArray(meta.labels)
    ? meta.labels.filter((l): l is string => typeof l === 'string' && l.trim().length > 0)
    : [];

  let description =
    typeof meta.description === 'string' ? meta.description.trim() : '';

  // Fallback for older persisted Linear context items whose description lives in `snippet`.
  if (!description && typeof meta.description !== 'string' && item.snippet) {
    const paragraphs = item.snippet
      .split(/\n{2,}/)
      .map((p) => p.trim())
      .filter(Boolean);
    const bodyParts = paragraphs.filter((p, idx) => {
      if (idx === 0 && code && p.toLowerCase().startsWith(`${code.toLowerCase()}:`)) return false;
      if (/^Status:\s*/i.test(p)) return false;
      if (/^Recent comments:/i.test(p)) return false;
      return true;
    });
    description = bodyParts.join('\n\n').trim();
  }

  return {
    code,
    title,
    description,
    status,
    priority,
    assignee,
    labels,
    url: item.url ?? null
  };
}

/**
 * Cleanly truncate long issue titles or descriptions for compact preview popups.
 */
export function truncatePreviewText(
  raw: string | null | undefined,
  maxChars = 260
): TruncatedText {
  const normalized = (raw ?? '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();

  if (!normalized) return { text: '', truncated: false };
  if (normalized.length <= maxChars) return { text: normalized, truncated: false };

  const slice = normalized.slice(0, maxChars);
  // Prefer breaking on whitespace when a word boundary exists in the last 30% of the budget.
  const minBreak = Math.floor(maxChars * 0.7);
  const lastSpace = Math.max(slice.lastIndexOf(' '), slice.lastIndexOf('\n'));
  const cut = lastSpace >= minBreak ? slice.slice(0, lastSpace) : slice;
  return {
    text: `${cut.replace(/[\s,.;:!?-]+$/, '')}…`,
    truncated: true
  };
}

/**
 * Safely cap long Markdown descriptions for compact preview cards without
 * leaving unclosed fenced code blocks or slicing mid-line when a newline is nearby.
 */
export function truncateMarkdownPreview(
  raw: string | null | undefined,
  maxChars = 2400
): TruncatedText {
  const normalized = (raw ?? '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();

  if (!normalized) return { text: '', truncated: false };
  if (normalized.length <= maxChars) return { text: normalized, truncated: false };

  const slice = normalized.slice(0, maxChars);
  const minLineBreak = Math.floor(maxChars * 0.6);
  const lastNewline = slice.lastIndexOf('\n');
  let cut: string;
  if (lastNewline >= minLineBreak) {
    cut = slice.slice(0, lastNewline);
  } else {
    const minWordBreak = Math.floor(maxChars * 0.7);
    const lastSpace = Math.max(slice.lastIndexOf(' '), lastNewline);
    cut = lastSpace >= minWordBreak ? slice.slice(0, lastSpace) : slice;
  }

  cut = cut.replace(/[ \t]+$/, '').replace(/\n+$/, '');
  const fenced = closeOpenFence(cut);
  if (fenced !== cut) {
    return { text: `${fenced}\n\n…`, truncated: true };
  }

  return {
    text: `${cut.replace(/[\s,.;:!?-]+$/, '')}…`,
    truncated: true
  };
}

/**
 * Detect whether the caret is currently inside an `@query` mention token at the
 * start of the input, after whitespace, or immediately after opening delimiter
 * punctuation (`(`, `[`, `{`). Does not trigger inside email addresses
 * (`user@example.com`) or after a trailing space.
 */
export function matchAtTrigger(text: string, cursorPos: number): AtTriggerMatch | null {
  const clamped = Math.max(0, Math.min(cursorPos, text.length));
  const before = text.slice(0, clamped);
  const match = before.match(/(?:^|[\s(\[{])(@[^\s@]*)$/);
  if (!match) return null;
  const token = match[1];
  const start = clamped - token.length;
  return {
    query: token.slice(1),
    start,
    end: clamped
  };
}

function scoreLinearIssue(issue: LinearIssue, q: string): number {
  const code = issueCode(issue).toLowerCase();
  const numSuffix = code.includes('-') ? code.slice(code.lastIndexOf('-') + 1) : '';
  const title = (issue.title || '').toLowerCase();
  const desc = (issue.description || '').toLowerCase();
  const status = issueStateText(issue).toLowerCase();
  const assignee = issueAssigneeText(issue).toLowerCase();
  const labels = (issue.labels ?? []).join(' ').toLowerCase();

  if (code === q || (numSuffix && numSuffix === q)) {
    return 0;
  }
  if (code.startsWith(q) || (numSuffix && numSuffix.startsWith(q))) {
    return 1;
  }
  if (code.includes(q)) {
    return 2;
  }
  if (title.startsWith(q)) {
    return 3;
  }
  if (title.includes(q)) {
    return 4;
  }
  if (status.includes(q) || labels.includes(q) || assignee.includes(q) || desc.includes(q)) {
    return 5;
  }
  return -1;
}

function linearIssueKey(issue: LinearIssue): string {
  const code = issueCode(issue).trim().toLowerCase();
  return code || (issue.id || '').trim().toLowerCase();
}

/**
 * Filter and rank Linear issues for an `@` mention query.
 * Preserves the server's recency order within equal match ranks and deduplicates by issue code/id.
 */
export function filterLinearIssues(issues: LinearIssue[], query: string): LinearIssue[] {
  const q = query.trim().toLowerCase();
  const seen = new Set<string>();
  if (!q) {
    return issues.filter((issue) => {
      const key = linearIssueKey(issue);
      if (!key) return true;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  }

  const scored: { issue: LinearIssue; rank: number; index: number }[] = [];
  for (let index = 0; index < issues.length; index++) {
    const issue = issues[index];
    const key = linearIssueKey(issue);
    if (key && seen.has(key)) continue;
    const rank = scoreLinearIssue(issue, q);
    if (rank >= 0) {
      if (key) seen.add(key);
      scored.push({ issue, rank, index });
    }
  }

  scored.sort((a, b) => (a.rank !== b.rank ? a.rank - b.rank : a.index - b.index));
  return scored.map((entry) => entry.issue);
}

/**
 * Merge locally cached issues with server-filtered issues returned for `query`.
 * Remote hits are kept even when Linear matched them via comments or stemming
 * (ranked after direct code/title/description matches), while local issues are
 * only included when they directly match `query`.
 */
export function mergeAndRankLinearIssues(
  localIssues: LinearIssue[],
  remoteIssues: LinearIssue[],
  query: string
): LinearIssue[] {
  const q = query.trim().toLowerCase();
  if (!q) return filterLinearIssues(localIssues, '');

  const seen = new Set<string>();
  const scored: { issue: LinearIssue; rank: number; index: number }[] = [];
  let order = 0;

  for (const issue of remoteIssues) {
    const key = linearIssueKey(issue);
    if (key && seen.has(key)) continue;
    if (key) seen.add(key);
    const literalRank = scoreLinearIssue(issue, q);
    scored.push({
      issue,
      rank: literalRank >= 0 ? literalRank : 6,
      index: order++
    });
  }

  for (const issue of localIssues) {
    const key = linearIssueKey(issue);
    if (key && seen.has(key)) continue;
    const rank = scoreLinearIssue(issue, q);
    if (rank >= 0) {
      if (key) seen.add(key);
      scored.push({ issue, rank, index: order++ });
    }
  }

  scored.sort((a, b) => (a.rank !== b.rank ? a.rank - b.rank : a.index - b.index));
  return scored.map((entry) => entry.issue);
}

/**
 * Replace the active `@query` token with `@<CODE> ` and return the new draft
 * text and caret position.
 */
export function applyLinearMentionSelection(
  text: string,
  match: AtTriggerMatch,
  code: string
): { text: string; cursorPos: number } {
  const before = text.slice(0, match.start);
  const after = text.slice(match.end);
  const needsSpace = after.length === 0 || !/^[\s)\]}]/.test(after);
  const inserted = `@${code}${needsSpace ? ' ' : ''}`;
  return {
    text: `${before}${inserted}${after}`,
    cursorPos: before.length + inserted.length
  };
}

export interface LinearIssueUrlMatch {
  code: string;
  url: string;
}

const LINEAR_ISSUE_CODE_RE = /^[A-Za-z][A-Za-z0-9]*-\d+$/;
const RAW_URL_RE = /https?:\/\/[^\s<>]+/gi;

/**
 * Strip sentence-ending punctuation from a matched URL while preserving
 * balanced parentheses (e.g. Wikipedia links like `Foo_(bar)`).
 */
export function trimTrailingUrlPunctuation(raw: string): { url: string; trailing: string } {
  let end = raw.length;
  while (end > 0) {
    const ch = raw[end - 1];
    if (/[.,;:!?'"”’>\]]/.test(ch)) {
      end -= 1;
      continue;
    }
    if (ch === ')') {
      const slice = raw.slice(0, end);
      const opens = (slice.match(/\(/g) ?? []).length;
      const closes = (slice.match(/\)/g) ?? []).length;
      if (closes > opens) {
        end -= 1;
        continue;
      }
    }
    break;
  }
  return { url: raw.slice(0, end), trailing: raw.slice(end) };
}

/**
 * Parse a Linear issue URL (`https://linear.app/<workspace>/issue/<CODE>/...`)
 * into its normalized uppercase identifier and canonical URL.
 */
export function parseLinearIssueUrl(raw: string): LinearIssueUrlMatch | null {
  let parsed: URL;
  try {
    parsed = new URL(raw.trim());
  } catch {
    return null;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
  const host = parsed.hostname.toLowerCase();
  if (host !== 'linear.app' && host !== 'www.linear.app') return null;

  const parts = parsed.pathname.split('/').filter(Boolean);
  let code: string | null = null;
  if (parts.length >= 2 && parts[0].toLowerCase() === 'issue' && LINEAR_ISSUE_CODE_RE.test(parts[1])) {
    code = parts[1].toUpperCase();
  } else if (
    parts.length >= 3 &&
    parts[1].toLowerCase() === 'issue' &&
    LINEAR_ISSUE_CODE_RE.test(parts[2])
  ) {
    code = parts[2].toUpperCase();
  }
  if (!code) return null;

  return { code, url: parsed.href };
}

export function replaceLinearIssueUrlsInText(text: string): {
  text: string;
  matches: LinearIssueUrlMatch[];
  isStandaloneUrl: boolean;
} {
  if (!text) return { text, matches: [], isStandaloneUrl: false };

  const matches: LinearIssueUrlMatch[] = [];
  const seenCodes = new Set<string>();
  let out = '';
  let lastIndex = 0;
  let replacedCount = 0;

  RAW_URL_RE.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = RAW_URL_RE.exec(text)) !== null) {
    const { url, trailing } = trimTrailingUrlPunctuation(m[0]);
    const parsed = parseLinearIssueUrl(url);
    if (!parsed) continue;

    out += text.slice(lastIndex, m.index);
    out += `@${parsed.code}${trailing}`;
    lastIndex = m.index + m[0].length;
    replacedCount += 1;

    if (!seenCodes.has(parsed.code)) {
      seenCodes.add(parsed.code);
      matches.push(parsed);
    }
  }

  if (replacedCount === 0) {
    return { text, matches: [], isStandaloneUrl: false };
  }

  out += text.slice(lastIndex);
  const trimmed = text.trim();
  const isStandaloneUrl = replacedCount === 1 && parseLinearIssueUrl(trimmed) !== null;
  return { text: out, matches, isStandaloneUrl };
}

/**
 * Build a lightweight placeholder context item for a pasted Linear issue URL
 * while the full ticket metadata is fetched in the background.
 */
export function buildPendingLinearContextItem(
  code: string,
  url: string,
  loading = true
): AttachedContextItem {
  const normalizedCode = code.toUpperCase();
  return {
    id: `linear:${normalizedCode}`,
    kind: 'linear',
    ref_id: normalizedCode,
    title: normalizedCode,
    subtitle: loading ? 'Loading…' : 'Linear issue',
    url,
    snippet: `${normalizedCode}\n\n${url}`,
    metadata: {
      title: normalizedCode,
      status: ''
    }
  };
}

export interface RichComposerSegment {
  text: string;
  skill?: SkillInfo;
  linear?: LinearIssuePreviewData;
  quote?: string;
  link?: string;
}

/**
 * Find an external URL associated with the rich segment at `offset` (either a
 * plain http(s) link or a Linear mention that carries an issue URL).
 */
export function findRichUrlAtOffset(
  segments: RichComposerSegment[],
  offset: number
): string | null {
  if (offset < 0) return null;
  let cursor = 0;
  for (const seg of segments) {
    const start = cursor;
    const end = cursor + seg.text.length;
    if (offset >= start && offset <= end) {
      if (seg.link) return seg.link;
      if (seg.linear?.url) return seg.linear.url;
    }
    cursor = end;
  }
  return null;
}

/**
 * Tokenize message text into plain text, inline `“...”` quotes, matched
 * `/skill` tokens, and matched `@CODE` Linear issue mentions so both the
 * composer backdrop and sent message bubbles can highlight them together
 * without conflict.
 */
export function tokenizeComposerRichText(
  text: string,
  skills: SkillInfo[],
  linearPreviews: Map<string, LinearIssuePreviewData>
): RichComposerSegment[] {
  if (!text) return [];

  const skillMap = new Map<string, SkillInfo>();
  for (const skill of skills) {
    const key = skill.name.toLowerCase();
    if (!skillMap.has(key)) skillMap.set(key, skill);
  }

  const normalizedLinear = new Map<string, LinearIssuePreviewData>();
  for (const [key, preview] of linearPreviews.entries()) {
    const lower = key.toLowerCase();
    if (!normalizedLinear.has(lower)) normalizedLinear.set(lower, preview);
  }

  const pushSkillsAndMentions = (slice: string, out: RichComposerSegment[]) => {
    if (!slice) return;
    if (skillMap.size === 0 && normalizedLinear.size === 0) {
      out.push({ text: slice });
      return;
    }

    const tokenRe = /(^|\s)(\/[^\s/]+)|(^|[\s(\[{])(@[^\s@]+)/g;
    let lastIndex = 0;
    let m: RegExpExecArray | null;

    while ((m = tokenRe.exec(slice)) !== null) {
      const prefix = m[2] !== undefined ? m[1] : m[3];
      const rawToken = m[2] ?? m[4];
      const tokenStart = m.index + prefix.length;
      const rawEnd = tokenStart + rawToken.length;

      if (rawToken.startsWith('/')) {
        if (slice[rawEnd] === '/' || skillMap.size === 0) continue;
        const rawName = rawToken.slice(1);
        let matchedSkill = skillMap.get(rawName.toLowerCase());
        let matchedToken = rawToken;

        if (!matchedSkill) {
          const trimmedName = rawName.replace(/[.,!?;:)\]}]+$/, '');
          if (trimmedName && trimmedName !== rawName) {
            const candidate = skillMap.get(trimmedName.toLowerCase());
            if (candidate) {
              matchedSkill = candidate;
              matchedToken = `/${trimmedName}`;
            }
          }
        }
        if (!matchedSkill) continue;

        if (tokenStart > lastIndex) {
          out.push({ text: slice.slice(lastIndex, tokenStart) });
        }
        out.push({ text: matchedToken, skill: matchedSkill });
        lastIndex = tokenStart + matchedToken.length;
      } else if (rawToken.startsWith('@')) {
        if (normalizedLinear.size === 0) continue;
        const rawCode = rawToken.slice(1);
        let matchedLinear = normalizedLinear.get(rawCode.toLowerCase());
        let matchedToken = rawToken;

        if (!matchedLinear) {
          const trimmedCode = rawCode.replace(/[.,!?;:)\]}]+$/, '');
          if (trimmedCode && trimmedCode !== rawCode) {
            const candidate = normalizedLinear.get(trimmedCode.toLowerCase());
            if (candidate) {
              matchedLinear = candidate;
              matchedToken = `@${trimmedCode}`;
            }
          }
        }
        if (!matchedLinear) continue;

        if (tokenStart > lastIndex) {
          out.push({ text: slice.slice(lastIndex, tokenStart) });
        }
        out.push({ text: matchedToken, linear: matchedLinear });
        lastIndex = tokenStart + matchedToken.length;
      }
    }

    if (lastIndex < slice.length) {
      out.push({ text: slice.slice(lastIndex) });
    }
  };

  const pushPlainAndTokens = (slice: string, out: RichComposerSegment[]) => {
    if (!slice) return;

    RAW_URL_RE.lastIndex = 0;
    let lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = RAW_URL_RE.exec(slice)) !== null) {
      const { url } = trimTrailingUrlPunctuation(m[0]);
      if (!url) continue;
      let validHref: string | null = null;
      try {
        const parsed = new URL(url);
        if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
          validHref = parsed.href;
        }
      } catch {
        validHref = null;
      }
      if (!validHref) continue;

      if (m.index > lastIndex) {
        pushSkillsAndMentions(slice.slice(lastIndex, m.index), out);
      }
      out.push({ text: url, link: validHref });
      lastIndex = m.index + url.length;
    }

    if (lastIndex < slice.length) {
      pushSkillsAndMentions(slice.slice(lastIndex), out);
    }
  };

  const segments: RichComposerSegment[] = [];
  const quoteRe = /“([^”\n]+)”/g;
  let cursor = 0;
  let qm: RegExpExecArray | null;
  while ((qm = quoteRe.exec(text)) !== null) {
    if (qm.index > cursor) {
      pushPlainAndTokens(text.slice(cursor, qm.index), segments);
    }
    segments.push({ text: qm[0], quote: qm[1] });
    cursor = qm.index + qm[0].length;
  }
  if (cursor < text.length) {
    pushPlainAndTokens(text.slice(cursor), segments);
  }

  return segments.length > 0 ? segments : [{ text }];
}
