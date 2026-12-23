import { describe, expect, test } from 'bun:test';
import { applySlashSkillSelection, filterSlashSkills, matchSlashTrigger } from '../src/lib/slashSkills';
import type { SkillInfo } from '../src/lib/types';

const SAMPLE_SKILLS: SkillInfo[] = [
  {
    name: 'browser',
    description: 'Capture browser page screenshots',
    source: 'project',
    path: '/repo/.agents/skills/browser/SKILL.md'
  },
  {
    name: 'code-review',
    description: 'Review changes along Standards and Spec axes',
    source: 'user',
    path: '/home/.agents/skills/code-review/SKILL.md'
  },
  {
    name: 'spec',
    description: 'Define how a change should be built before writing code',
    argument_hint: '<issue>',
    source: 'user',
    path: '/home/.agents/skills/spec/SKILL.md'
  },
  {
    name: 'tdd',
    description: 'Test-driven development workflow',
    source: 'user',
    path: '/home/.agents/skills/tdd/SKILL.md'
  }
];

describe('matchSlashTrigger', () => {
  test('matches bare slash at start of draft', () => {
    expect(matchSlashTrigger('/', 1)).toEqual({ query: '', start: 0, end: 1 });
  });

  test('matches partial skill query at start or after whitespace', () => {
    expect(matchSlashTrigger('/sp', 3)).toEqual({ query: 'sp', start: 0, end: 3 });
    expect(matchSlashTrigger('please run /cod', 15)).toEqual({
      query: 'cod',
      start: 11,
      end: 15
    });
    expect(matchSlashTrigger('line 1\n/td', 10)).toEqual({
      query: 'td',
      start: 7,
      end: 10
    });
  });

  test('does not match after space, in URLs, or in file paths', () => {
    expect(matchSlashTrigger('/spec ', 6)).toBeNull();
    expect(matchSlashTrigger('https://example.com', 19)).toBeNull();
    expect(matchSlashTrigger('/Users/dev', 10)).toBeNull();
    expect(matchSlashTrigger('foo/bar', 7)).toBeNull();
  });
});

describe('filterSlashSkills', () => {
  test('returns all skills when query is empty', () => {
    expect(filterSlashSkills(SAMPLE_SKILLS, '').map((s) => s.name)).toEqual([
      'browser',
      'code-review',
      'spec',
      'tdd'
    ]);
  });

  test('ranks exact and prefix name matches before substring and description matches', () => {
    expect(filterSlashSkills(SAMPLE_SKILLS, 'spec').map((s) => s.name)).toEqual([
      'spec',
      'code-review'
    ]);
    expect(filterSlashSkills(SAMPLE_SKILLS, 'review').map((s) => s.name)).toEqual(['code-review']);
    expect(filterSlashSkills(SAMPLE_SKILLS, 'screenshot').map((s) => s.name)).toEqual(['browser']);
  });
});

describe('applySlashSkillSelection', () => {
  test('inserts selected skill with trailing space and updates cursor', () => {
    const match = matchSlashTrigger('/sp', 3)!;
    expect(applySlashSkillSelection('/sp', match, 'spec')).toEqual({
      text: '/spec ',
      cursorPos: 6
    });
  });

  test('preserves surrounding text and avoids double space', () => {
    const draft = 'run /sp now';
    const match = matchSlashTrigger(draft, 7)!;
    expect(applySlashSkillSelection(draft, match, 'spec')).toEqual({
      text: 'run /spec now',
      cursorPos: 9
    });
  });
});
