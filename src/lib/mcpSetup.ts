import type {
  McpConnectErrorKind,
  McpSetup,
  McpSetupCandidate
} from './types';

export type McpSetupView = McpSetup['step'];
export type McpConnectView = 'contacting' | 'testing' | 'waiting' | 'form' | 'result';
export type McpCredentialNeed = 'sign_in' | 'key';
export type McpSignInMethod = 'browser' | 'key';

export interface McpKeyField {
  name: string;
  label: string;
  secret: boolean;
  required: boolean;
  description: string;
}

export interface McpAccessSelection {
  allRepos: boolean;
  repos: string[];
  agents: string[];
}

/** What the person has entered on the card so far. */
export interface McpSetupForm {
  /** Set while the address or command input is showing. */
  customText?: string | null;
  method?: McpSignInMethod;
  values?: Record<string, string>;
  access?: McpAccessSelection;
  agentIds?: string[];
  /** Chosen after a failed test; moves on to Access without one. */
  addAnyway?: boolean;
}

export interface McpPrimaryAction {
  id: 'custom' | 'allow' | 'sign_in' | 'values' | 'test' | 'finish' | 'done';
  label: string;
  disabled: boolean;
}

export function selectedCandidate(setup: McpSetup): McpSetupCandidate | null {
  return setup.candidates.find((c) => c.id === setup.selected) ?? null;
}

export function setupName(setup: McpSetup): string {
  return (
    setup.server?.name || setup.query.trim() || selectedCandidate(setup)?.name || 'MCP server'
  );
}

export function setupView(setup: McpSetup, addAnyway = false): McpSetupView {
  if (addAnyway && setup.step === 'connect' && setup.test?.state === 'failed') return 'access';
  if (setup.sign_in_expired && setup.step === 'manage') return 'connect';
  return setup.step;
}

export function credentialNeed(setup: McpSetup): McpCredentialNeed | null {
  const candidate = selectedCandidate(setup);
  if (setup.auth === 'key') return 'key';
  // Going back to Connect on a saved server contacts nothing, so there is no answer to wait for.
  const savedWithoutCredentials =
    setup.mode === 'edit' && setup.step === 'connect' && setup.auth === null && !setup.test;
  const wantsSignIn =
    savedWithoutCredentials ||
    setup.sign_in_expired ||
    setup.auth === 'sign_in' ||
    (setup.test?.state === 'failed' && setup.test.error.kind === 'sign_in_required');
  if (wantsSignIn && candidate?.transport !== 'stdio') return 'sign_in';
  return candidate?.inputs.length ? 'key' : null;
}

export function connectView(setup: McpSetup): McpConnectView {
  const unanswered = setup.auth === null && selectedCandidate(setup)?.transport !== 'stdio';
  if (setup.test?.state === 'running') return unanswered ? 'contacting' : 'testing';
  if (setup.grant.state === 'waiting') return 'waiting';
  if (setup.grant.state === 'signed_in' && !setup.test && !setup.sign_in_expired) return 'testing';
  if (unanswered && !setup.test && !setup.sign_in_expired && setup.mode === 'add') {
    return 'contacting';
  }
  if (credentialNeed(setup)) return 'form';
  return setup.test ? 'result' : 'testing';
}

export function keyFields(setup: McpSetup): McpKeyField[] {
  const inputs = selectedCandidate(setup)?.inputs ?? [];
  if (inputs.length === 0) {
    return [
      { name: 'Authorization', label: 'API key', secret: true, required: true, description: '' }
    ];
  }
  return inputs.map((input) => ({
    name: input.name,
    label: input.name === 'Authorization' ? 'API key' : input.name,
    secret: input.secret,
    required: input.required,
    description: input.description
  }));
}

export function filledValues(
  fields: McpKeyField[],
  values: Record<string, string>
): Record<string, string> {
  const filled: Record<string, string> = {};
  for (const field of fields) {
    const value = values[field.name]?.trim();
    if (value) filled[field.name] = value;
  }
  return filled;
}

function valuesReady(fields: McpKeyField[], values: Record<string, string>): boolean {
  const filled = filledValues(fields, values);
  return (
    Object.keys(filled).length > 0 && fields.every((f) => !f.required || f.name in filled)
  );
}

const trimSlash = (path: string) => path.replace(/(.)\/+$/, '$1');

export function initialAccess(
  setup: McpSetup,
  projectPaths: string[],
  agentIds: string[]
): McpAccessSelection {
  const server = setup.server;
  if (server) {
    return {
      allRepos: server.repos.length === 0,
      repos: [...server.repos],
      agents: server.agents.length ? [...server.agents] : [...agentIds]
    };
  }
  const suggested = setup.suggested_repo
    ? projectPaths.find((p) => trimSlash(p) === trimSlash(setup.suggested_repo!))
    : undefined;
  return {
    allRepos: projectPaths.length === 0,
    repos: suggested ? [suggested] : [],
    agents: [...agentIds]
  };
}

export function accessReady(access: McpAccessSelection, agentIds: string[]): boolean {
  return (
    (access.allRepos || access.repos.length > 0) &&
    (agentIds.length === 0 || access.agents.length > 0)
  );
}

/** An empty list means every repo or agent, including ones added later. */
export function accessPayload(
  access: McpAccessSelection,
  agentIds: string[]
): { agents: string[]; repos: string[] } {
  return {
    agents: agentIds.every((id) => access.agents.includes(id)) ? [] : [...access.agents],
    repos: access.allRepos ? [] : [...access.repos]
  };
}

export function primaryAction(setup: McpSetup, form: McpSetupForm = {}): McpPrimaryAction | null {
  const name = setupName(setup);
  const action = (id: McpPrimaryAction['id'], label: string, disabled = false) => ({
    id,
    label,
    disabled
  });

  switch (setupView(setup, form.addAnyway)) {
    case 'lookup':
      return null;
    case 'address': {
      if (form.customText != null) return action('custom', 'Use this', !form.customText.trim());
      const candidate = selectedCandidate(setup);
      if (!candidate) return null;
      return action(
        'allow',
        candidate.transport === 'stdio' ? 'Allow this command' : 'Allow this address'
      );
    }
    case 'connect': {
      const view = connectView(setup);
      if (view !== 'form' && view !== 'result') return null;
      const need = view === 'form' ? credentialNeed(setup) : null;
      if (need === 'sign_in' && form.method !== 'key') {
        return action('sign_in', `Sign in to ${name}`);
      }
      if (need) return action('values', 'Connect', !valuesReady(keyFields(setup), form.values ?? {}));
      return action('test', setup.test?.state === 'passed' ? 'Continue' : 'Try again');
    }
    case 'access':
      return action(
        'finish',
        `Add ${name}`,
        !form.access || !accessReady(form.access, form.agentIds ?? [])
      );
    case 'manage':
      return action('done', 'Done');
  }
}

export interface McpTrailStep {
  label: string;
  state: 'done' | 'current' | 'todo';
}

export function stepTrail(setup: McpSetup, view: McpSetupView): McpTrailStep[] {
  if (view === 'manage') return [{ label: 'Connected', state: 'done' }];
  const first = selectedCandidate(setup)?.transport === 'stdio' ? 'Command' : 'Address';
  const labels = setup.mode === 'edit' ? [first, 'Connect'] : [first, 'Connect', 'Access'];
  const current = view === 'connect' ? 1 : view === 'access' ? 2 : 0;
  return labels.map((label, index) => ({
    label,
    state: index < current ? 'done' : index === current ? 'current' : 'todo'
  }));
}

export interface TargetParts {
  before: string;
  host: string;
  after: string;
}

/** Splits a URL around its host, so the card can show who it really goes to. */
export function splitTarget(url: string): TargetParts {
  // Backslashes end the authority for browsers, so they can't be part of the userinfo or host.
  const match = /^([a-z][a-z0-9+.-]*:\/\/(?:[^/?#\\]*@)?)(\[[^\]]*\]|[^/?#\\:@]+)([\s\S]*)$/i.exec(
    url
  );
  if (!match) return { before: url, host: '', after: '' };
  return { before: match[1], host: match[2], after: match[3] };
}

export function hostOf(url: string): string {
  return splitTarget(url).host || url;
}

/** The command line in pieces that join back to it, marking the program and the package. */
export function splitCommand(target: string): { text: string; strong: boolean }[] {
  let words = 0;
  let packageMarked = false;
  return target
    .split(/(\s+)/)
    .filter((text) => text !== '')
    .map((text) => {
      if (/^\s+$/.test(text)) return { text, strong: false };
      words += 1;
      if (words === 1) return { text, strong: true };
      if (packageMarked || text.startsWith('-')) return { text, strong: false };
      packageMarked = true;
      return { text, strong: true };
    });
}

export function pinnedVersion(args: string[]): string | null {
  for (const arg of args) {
    if (arg.startsWith('-')) continue;
    const match = /^@?[^@\s=]+(?:@|==)v?(\d+\.\d+(?:\.\d+)?(?:-[\w.]+)?)$/.exec(arg);
    if (match) return match[1];
  }
  return null;
}

export interface PublisherLine {
  lead: string;
  name: string | null;
}

export function publisherLine(candidate: McpSetupCandidate): PublisherLine {
  const what = candidate.transport === 'stdio' ? 'command' : 'address';
  switch (candidate.source) {
    case 'local':
      return { lead: `Found in your ${candidate.source_label || 'local'} settings.`, name: null };
    case 'typed':
      return { lead: `You entered this ${what}.`, name: null };
    case 'saved':
      return { lead: `The ${what} saved now.`, name: null };
    case 'registry': {
      const publisher = candidate.publisher;
      if (!publisher) return { lead: 'Listed in the public MCP registry.', name: null };
      const by = publisher.kind === 'domain' ? 'the owner of' : 'the GitHub account';
      return { lead: `Listed in the public MCP registry by ${by}`, name: publisher.name };
    }
  }
}

export function builtinNote(builtin: string | null, name: string): string | null {
  if (builtin === 'linear') {
    return `Roger can already list, read, comment on and update Linear issues without this. Add it if you also want projects, documents and cycles.`;
  }
  if (builtin === 'slack') {
    return `Roger can already list channels, read history and post to Slack without this. Add it if you need more from ${name}.`;
  }
  return null;
}

export function connectErrorText(kind: McpConnectErrorKind): { title: string; fix: string } {
  switch (kind) {
    case 'unreachable':
      return {
        title: "Roger couldn't reach the server.",
        fix: 'Check the address and your internet connection.'
      };
    case 'sign_in_required':
      return { title: 'The server needs you to sign in.', fix: 'Sign in below.' };
    case 'refused':
      return {
        title: 'The server refused the connection.',
        fix: 'Check the API key, or sign in again.'
      };
    case 'command_not_found':
      return {
        title: "The command wasn't found on this Mac.",
        fix: 'Install the program it starts with, or change the command.'
      };
    case 'timed_out':
      return { title: 'The server took too long to answer.', fix: 'Try again in a moment.' };
    case 'not_mcp':
      return {
        title: 'It answered, but not as an MCP server.',
        fix: 'Check that the address or command is the right one.'
      };
    case 'failed':
      return { title: 'The connection test failed.', fix: 'Try again.' };
  }
}

/** Sign-in pages must be https; plain http is only for a server on this Mac. */
export function isSafeAuthUrl(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  if (parsed.protocol === 'https:') return true;
  return parsed.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(parsed.hostname);
}

const PREFIXED_SECRETS = [
  /\b(?:lin_api_|sk-|ghp_|gho_|github_pat_|xox[bp]-|xapp-|ntn_|glpat-)(?=[A-Za-z0-9_-]*[0-9A-Z])[A-Za-z0-9_-]{10,}/,
  /\bsecret_(?=[A-Za-z0-9]*[0-9])[A-Za-z0-9]{16,}/,
  /\bAKIA[0-9A-Z]{16}\b/,
  /\bAIza[0-9A-Za-z_-]{30,}/,
  /\bBearer\s+[A-Za-z0-9._~+/=-]{16,}/i,
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}/
];

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;
const GIT_SHA = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i;

function looksRandom(token: string): boolean {
  if (!/^[A-Za-z0-9_+-]{32,}$/.test(token)) return false;
  if (UUID.test(token) || GIT_SHA.test(token)) return false;
  // Slugs and branch names mix letters and digits too, but only across short words.
  return token
    .split(/[_+-]/)
    .some((run) => run.length >= 12 && /[A-Za-z]/.test(run) && /\d/.test(run));
}

export function looksLikeSecret(text: string): boolean {
  if (PREFIXED_SECRETS.some((pattern) => pattern.test(text))) return true;
  return text
    .replace(/\b[a-z][a-z0-9+.-]*:\/\/\S+/gi, ' ')
    .split(/[\s"'`()<>[\]{},;=:|]+/)
    .some((token) => looksRandom(token.replace(/^\.+|[.!?]+$/g, '')));
}

export function isMcpSecretMessage(text: string): boolean {
  return /mcp|integration|api[\s_-]?key/i.test(text) && looksLikeSecret(text);
}

export function repoChoices(
  setup: McpSetup,
  projects: { name: string; path: string }[]
): { path: string; label: string; suggested: boolean }[] {
  const suggested = setup.suggested_repo ? trimSlash(setup.suggested_repo) : null;
  const known = new Set(projects.map((p) => trimSlash(p.path)));
  const choices = [
    ...projects.map((p) => ({
      path: p.path,
      label: p.name,
      suggested: trimSlash(p.path) === suggested
    })),
    // A saved repo that is no longer a project still has to be visible to be kept or removed.
    ...(setup.server?.repos ?? [])
      .filter((path) => !known.has(trimSlash(path)))
      .map((path) => ({ path, label: path, suggested: false }))
  ];
  return choices.sort((a, b) => Number(b.suggested) - Number(a.suggested));
}

export function agentChoices(
  setup: McpSetup,
  agents: { id: string; name: string; enabled: boolean }[]
): { id: string; label: string }[] {
  const enabled = agents.filter((a) => a.enabled).map((a) => ({ id: a.id, label: a.name }));
  const saved = (setup.server?.agents ?? [])
    .filter((id) => !enabled.some((a) => a.id === id))
    .map((id) => ({ id, label: agents.find((a) => a.id === id)?.name ?? id }));
  return [...enabled, ...saved];
}

export function joinNames(names: string[]): string {
  if (names.length < 2) return names[0] ?? '';
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`;
}
