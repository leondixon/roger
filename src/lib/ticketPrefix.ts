import type { Project } from './types';

export const TICKET_PREFIX_RE = /^[A-Z][A-Z0-9]{1,5}$/;

export function normalizeTicketPrefix(raw: string): string {
  return raw.trim().toUpperCase();
}

export function validateTicketPrefix(
  raw: string,
  projects: readonly Pick<Project, 'id' | 'name' | 'ticket_prefix'>[],
  excludeProjectId?: string | null
): string | null {
  const norm = normalizeTicketPrefix(raw);
  if (!norm || !TICKET_PREFIX_RE.test(norm)) {
    return 'Use 2–6 uppercase letters or digits, starting with a letter.';
  }
  const other = projects.find(
    (p) => p.id !== excludeProjectId && (p.ticket_prefix ?? '').toUpperCase() === norm
  );
  if (other) {
    return `Already used by ${other.name}.`;
  }
  return null;
}

function tokenizeName(name: string): string[] {
  const splitCamel = name
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .replace(/([A-Z]+)([A-Z][a-z])/g, '$1 $2');
  return splitCamel
    .split(/[^A-Za-z0-9]+/)
    .map((w) => w.toUpperCase().replace(/[^A-Z0-9]/g, ''))
    .filter(Boolean);
}

function pushCandidate(candidates: string[], seen: Set<string>, raw: string) {
  if (!TICKET_PREFIX_RE.test(raw) || seen.has(raw)) return;
  seen.add(raw);
  candidates.push(raw);
}

function consonantSkeleton(word: string): string {
  if (word.length === 0) return '';
  return word[0] + word.slice(1).replace(/[^BCDFGHJKLMNPQRSTVWXYZ]/g, '');
}

export function suggestTicketPrefix(
  name: string,
  usedPrefixes: ReadonlySet<string>,
  avoidLinearKeys?: ReadonlySet<string>
): string {
  const used = new Set(Array.from(usedPrefixes, (s) => s.toUpperCase()));
  const avoid = new Set(Array.from(avoidLinearKeys ?? [], (s) => s.toUpperCase()));
  const words = tokenizeName(name);
  const candidates: string[] = [];
  const seen = new Set<string>();

  if (words.length === 1) {
    const w = words[0];
    if (w.length >= 2 && w.length <= 5) {
      pushCandidate(candidates, seen, w);
    }
    if (avoid.has(w) || avoid.has(w.slice(0, 5))) {
      pushCandidate(candidates, seen, `R${w.slice(0, 5)}`);
    }
    for (const len of [5, 4, 3, 2]) {
      pushCandidate(candidates, seen, w.slice(0, len));
    }
    const skeleton = consonantSkeleton(w);
    pushCandidate(candidates, seen, skeleton.slice(0, 4));
    pushCandidate(candidates, seen, skeleton.slice(0, 3));
    pushCandidate(candidates, seen, `R${w.slice(0, 5)}`);
    pushCandidate(candidates, seen, `R${w.slice(0, 3)}`);
  } else if (words.length >= 2) {
    const [w0, w1] = words;
    if (w0.length <= 3) {
      pushCandidate(candidates, seen, `${w0}${w1[0]}`);
    }
    const initials = words.map((w) => w[0]).join('').slice(0, 6);
    if (words.length >= 3) {
      pushCandidate(candidates, seen, initials);
    }
    pushCandidate(candidates, seen, `${w0.slice(0, 3)}${w1[0]}`);
    pushCandidate(candidates, seen, `${w0.slice(0, 2)}${w1[0]}`);
    pushCandidate(candidates, seen, w1.slice(0, 5));
    pushCandidate(candidates, seen, w0.slice(0, 5));
    pushCandidate(candidates, seen, initials);
    if (candidates.length > 0) {
      pushCandidate(candidates, seen, `R${candidates[0].slice(0, 5)}`);
    }
  }

  const base = candidates[0] ?? 'PRJ';
  const ordered = candidates.length > 0 ? candidates : [base];
  for (const candidate of ordered) {
    if (!used.has(candidate) && !avoid.has(candidate)) {
      return candidate;
    }
  }

  const stem = base.slice(0, 5);
  for (let n = 2; n < 1000; n++) {
    const suffix = String(n);
    const candidate = `${stem.slice(0, 6 - suffix.length)}${suffix}`;
    if (TICKET_PREFIX_RE.test(candidate) && !used.has(candidate) && !avoid.has(candidate)) {
      return candidate;
    }
  }
  for (let n = 2; n < 10000; n++) {
    const suffix = String(n);
    const candidate = `${stem.slice(0, 6 - suffix.length)}${suffix}`;
    if (TICKET_PREFIX_RE.test(candidate) && !used.has(candidate)) {
      return candidate;
    }
  }
  return 'PRJ';
}

export function matchingLinearTeamKey(
  prefix: string,
  projects: readonly Pick<Project, 'linear_team_keys'>[],
  currentLinearKeys: readonly string[],
  workspaceTeamKeys?: readonly string[]
): string | null {
  const norm = normalizeTicketPrefix(prefix);
  if (!norm) return null;
  const matches = (keys?: readonly string[]) =>
    Boolean(keys?.some((k) => k.trim().toUpperCase() === norm));
  if (matches(currentLinearKeys)) return norm;
  if (matches(workspaceTeamKeys)) return norm;
  for (const project of projects) {
    if (matches(project.linear_team_keys)) return norm;
  }
  return null;
}
