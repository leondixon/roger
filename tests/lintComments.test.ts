import { describe, expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { changedFiles, findComments, findNewComments } from '../scripts/lint-comments.mjs';

const texts = (source: string, path: string) => findComments(source, path).map((c) => c.text);
const flagged = (source: string, path: string) =>
  findComments(source, path)
    .filter((c) => !c.allowed)
    .map((c) => c.text);

describe('lint-comments detection', () => {
  test('ignores comment markers in TS strings, URLs, templates and regexes', () => {
    const source = [
      'const url = "https://example.com/*not*/";',
      "const single = '// not';",
      'const template = `// not ${url /* real */} /* not */`;',
      'const regex = /\\/\\*not\\*\\//; // trailing',
      'const half = 4 / 2 / 1;'
    ].join('\n');
    expect(texts(source, 'a.ts')).toEqual(['real', 'trailing']);
  });

  test('finds comments in empty blocks, doc comments and the end of a file', () => {
    const source = [
      '#!/usr/bin/env node',
      '/**',
      ' * Doc line.',
      ' */',
      'export function a() {',
      '  /* empty */',
      '}',
      '// last'
    ].join('\n');
    expect(findComments(source, 'a.mjs').map((c) => [c.line, c.text])).toEqual([
      [3, 'Doc line.'],
      [6, 'empty'],
      [8, 'last']
    ]);
  });

  test('ignores slashes in JSX text', () => {
    expect(texts('const a = <p>// shown {/* real */}</p>;', 'a.tsx')).toEqual(['real']);
  });

  test('finds script, markup and style comments in Svelte', () => {
    const source = [
      '<script lang="ts">',
      '  const u = "http://x"; // script',
      '</script>',
      '<!-- markup -->',
      '<a href="http://x" title="/* not */">http://shown {/* expression */ u}</a>',
      '<style>',
      '  /* style */',
      '  a::after { content: "/* not */"; }',
      '</style>'
    ].join('\n');
    expect(texts(source, 'A.svelte')).toEqual(['script', 'markup', 'expression', 'style']);
  });

  test('handles Rust strings, raw strings, chars, lifetimes and nested blocks', () => {
    const source = [
      'fn f<\'a>(x: &\'a str) -> char { let u = "http://x /* not */"; \'"\' }',
      'let r = r#"quote " // not"#; let b = br"// not"; // real',
      "let q = '\\''; let s = '/'; /* outer /* inner */ still */",
      '/// doc',
      '//! module'
    ].join('\n');
    expect(texts(source, 'a.rs')).toEqual(['real', 'outer /* inner */ still', 'doc', 'module']);
  });
});

describe('lint-comments allowances', () => {
  test('allows tool directives', () => {
    const source = [
      '// @ts-expect-error untyped',
      'a();',
      '// eslint-disable-next-line no-console',
      'b();',
      '/// <reference types="vite/client" />',
      'import(/* @vite-ignore */ c);'
    ].join('\n');
    expect(flagged(source, 'a.ts')).toEqual([]);
    expect(flagged('<!-- svelte-ignore a11y_autofocus -->\n<input autofocus />', 'A.svelte')).toEqual([]);
  });

  test('a directive does not cover the comment lines after it', () => {
    expect(flagged('// prettier-ignore\n// chatter\nconst a = 1;', 'a.ts')).toEqual(['chatter']);
  });

  test('why and safety markers cover the rest of their block only', () => {
    const source = [
      '// chatter',
      '// why: the API returns seconds',
      '// not milliseconds',
      'a();',
      '// next',
      '/** Why: upstream bug */',
      '// SAFETY: the pointer outlives the call'
    ].join('\n');
    expect(flagged(source, 'a.ts')).toEqual(['chatter', 'next']);
  });

  test('allows license headers at the top of a file only', () => {
    expect(flagged('// Copyright 2026 Someone\n// SPDX-License-Identifier: MIT\n', 'a.rs')).toEqual([]);
    expect(flagged('fn a() {}\n// Copyright notice\n', 'a.rs')).toEqual(['Copyright notice']);
  });
});

describe('lint-comments baseline', () => {
  test('reports only comments that are new, allowing moves and reindents', () => {
    const violations = findNewComments([
      { path: 'old.ts', before: '// moved\nconst a = 1;\n', after: 'const a = 1;\n' },
      {
        path: 'new.ts',
        before: 'function f() {\n// kept\n}\n',
        after: 'function f() {\n    // kept\n  // moved\n  // added\n}\n'
      }
    ]);
    expect(violations.map((v) => [v.file, v.line, v.text])).toEqual([['new.ts', 4, 'added']]);
  });

  test('reports a second copy of an existing comment', () => {
    const violations = findNewComments([{ path: 'a.ts', before: '// x\na();\n', after: '// x\na();\n// x\nb();\n' }]);
    expect(violations).toHaveLength(1);
  });

  test('compares committed, uncommitted and untracked work with main', () => {
    const root = mkdtempSync(join(tmpdir(), 'lint-comments-'));
    const git = (...args: string[]) =>
      execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args], { cwd: root });
    try {
      git('init', '-q', '-b', 'main');
      writeFileSync(join(root, 'a.ts'), '// existing\n');
      git('add', '.');
      git('commit', '-qm', 'base');
      git('checkout', '-qb', 'feature');
      writeFileSync(join(root, 'a.ts'), '// existing\n// committed\n');
      git('commit', '-qam', 'change');
      writeFileSync(join(root, 'a.ts'), '// existing\n// committed\n// unstaged\n');
      writeFileSync(join(root, 'b.rs'), '// untracked\n');

      expect(findNewComments(changedFiles(root)).map((v) => v.text)).toEqual(['committed', 'unstaged', 'untracked']);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
