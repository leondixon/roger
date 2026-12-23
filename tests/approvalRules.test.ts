import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import {
  buildApprovalToolKey,
  classifyPermissionOption,
  classifyPermissionOptions,
  createApprovalRule,
  findMatchingApprovalRule,
  loadSavedApprovals,
  pickRuleApprovalOption,
  SAVED_APPROVALS_STORAGE_KEY,
  saveSavedApprovals,
  upsertApprovalRule
} from '../src/lib/permissions';
import type { PermissionOption } from '../src/lib/types';

class MemoryStorage {
  private map = new Map<string, string>();
  getItem(key: string): string | null {
    return this.map.has(key) ? this.map.get(key)! : null;
  }
  setItem(key: string, value: string): void {
    this.map.set(key, String(value));
  }
  removeItem(key: string): void {
    this.map.delete(key);
  }
}

const originalLocalStorage = globalThis.localStorage;

beforeEach(() => {
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: new MemoryStorage()
  });
});

afterEach(() => {
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: originalLocalStorage
  });
});

const acpOptions: PermissionOption[] = [
  { option_id: 'allow_always', name: 'Always Allow', kind: 'allow_always' },
  { option_id: 'allow', name: 'Allow', kind: 'allow_once' },
  { option_id: 'reject', name: 'Reject', kind: 'reject_once' }
];

describe('classifyPermissionOption', () => {
  test('maps ACP option kinds to tiers', () => {
    expect(classifyPermissionOptions(acpOptions).map((c) => c.tier)).toEqual([
      'always',
      'once',
      'deny'
    ]);
    expect(classifyPermissionOption({ option_id: 'r', name: 'No', kind: 'reject_always' })).toBe(
      'deny'
    );
  });

  test('treats session-named allow options as the session tier', () => {
    expect(
      classifyPermissionOption({
        option_id: 'allow_session',
        name: 'Allow for this session',
        kind: 'allow_always'
      })
    ).toBe('session');
  });

  test('falls back to option text when kind is unknown', () => {
    expect(classifyPermissionOption({ option_id: 'x', name: 'Deny', kind: '' })).toBe('deny');
    expect(classifyPermissionOption({ option_id: 'x', name: 'Always', kind: '' })).toBe('always');
    expect(classifyPermissionOption({ option_id: 'x', name: 'OK', kind: '' })).toBe('once');
  });
});

describe('pickRuleApprovalOption', () => {
  test('prefers allow-once so the backend does not blanket-allow the session', () => {
    expect(pickRuleApprovalOption(acpOptions)?.option_id).toBe('allow');
  });

  test('falls back to an always option, and returns null with no allow option', () => {
    expect(pickRuleApprovalOption([acpOptions[0], acpOptions[2]])?.option_id).toBe('allow_always');
    expect(pickRuleApprovalOption([acpOptions[2]])).toBeNull();
  });
});

describe('approval rule matching', () => {
  const request = { kind: 'execute', title: 'Run  npm test' };

  test('tool keys normalize kind, case and whitespace', () => {
    expect(buildApprovalToolKey(request)).toBe('execute:run npm test');
    expect(buildApprovalToolKey({ kind: '', title: 'X' })).toBe('tool:x');
  });

  test('matches only within the same project and tool key', () => {
    const rule = createApprovalRule({
      projectId: 'p1',
      projectName: 'Repo',
      toolKey: buildApprovalToolKey(request),
      label: 'Run npm test',
      scope: 'always'
    });
    expect(findMatchingApprovalRule(request, 'p1', [rule])?.id).toBe(rule.id);
    expect(findMatchingApprovalRule(request, 'p2', [rule])).toBeNull();
    expect(findMatchingApprovalRule({ kind: 'execute', title: 'rm -rf /' }, 'p1', [rule])).toBeNull();
  });

  test('upsert replaces an existing rule for the same project + tool', () => {
    const a = createApprovalRule({
      projectId: 'p1',
      projectName: 'Repo',
      toolKey: 'k',
      label: 'a',
      scope: 'always'
    });
    const b = createApprovalRule({
      projectId: 'p1',
      projectName: 'Repo',
      toolKey: 'k',
      label: 'b',
      scope: 'always'
    });
    expect(a.id).not.toBe(b.id);
    expect(upsertApprovalRule([a], b)).toEqual([b]);
  });
});

describe('saved approvals persistence', () => {
  test('round-trips always rules keyed by project and drops session rules', () => {
    const always = createApprovalRule({
      projectId: 'p1',
      projectName: 'Repo',
      toolKey: 'edit:foo.ts',
      label: 'Edit foo.ts',
      scope: 'always'
    });
    const session = createApprovalRule({
      projectId: 'p1',
      projectName: 'Repo',
      toolKey: 'read:bar',
      label: 'Read bar',
      scope: 'session'
    });
    saveSavedApprovals([always, session]);
    const raw = JSON.parse(localStorage.getItem(SAVED_APPROVALS_STORAGE_KEY)!);
    expect(Object.keys(raw)).toEqual(['p1']);
    expect(loadSavedApprovals()).toEqual([always]);
  });

  test('removes the key when no always rules remain and ignores malformed data', () => {
    saveSavedApprovals([]);
    expect(localStorage.getItem(SAVED_APPROVALS_STORAGE_KEY)).toBeNull();
    localStorage.setItem(SAVED_APPROVALS_STORAGE_KEY, '{"p1":[{"id":1}],"p2":"nope"}');
    expect(loadSavedApprovals()).toEqual([]);
    localStorage.setItem(SAVED_APPROVALS_STORAGE_KEY, 'not json');
    expect(loadSavedApprovals()).toEqual([]);
  });
});
