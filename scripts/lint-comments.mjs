#!/usr/bin/env node
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parse } from 'svelte/compiler';
import ts from 'typescript';

const BASE_REFS = ['main', 'origin/main'];
const SOURCE_FILE = /\.(?:[cm]?[jt]s|[jt]sx|svelte|rs)$/;

const MARKER = /^(?:[Ww][Hh][Yy]:|SAFETY:|# Safety\b)/;
const DIRECTIVE =
  /^(?:svelte-ignore\b|@ts-(?:expect-error|ignore|nocheck|check)\b|eslint-(?:disable|enable|env)\b|(?:prettier|biome|deno-lint)-ignore\b|stylelint-(?:disable|enable)\b|(?:c8|v8|istanbul) ignore\b|@vite-ignore\b|@vitest-environment\b|[@#]__PURE__|# source(?:Mapping)?URL=|<reference\s)/;
const LICENSE = /SPDX-License-Identifier|Copyright|Licensed under/;

const RUST_TOKEN =
  /\/\/[^\n]*|\/\*|(?<![\p{L}\p{N}_])[bc]?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.[^'\n]*|[^\\'\n])'|[\p{L}_][\p{L}\p{N}_]*/gu;

function rustComments(source) {
  const token = new RegExp(RUST_TOKEN);
  const ranges = [];
  let match;
  while ((match = token.exec(source)) !== null) {
    if (match[0] === '/*') {
      const delimiter = /\/\*|\*\//g;
      delimiter.lastIndex = token.lastIndex;
      let depth = 1;
      let found;
      while (depth > 0 && (found = delimiter.exec(source)) !== null) {
        depth += found[0] === '/*' ? 1 : -1;
      }
      token.lastIndex = depth === 0 ? delimiter.lastIndex : source.length;
      ranges.push({ start: match.index, end: token.lastIndex });
    } else if (match[0].startsWith('//')) {
      ranges.push({ start: match.index, end: token.lastIndex });
    }
  }
  return ranges;
}

function scriptComments(source, filePath) {
  const file = ts.createSourceFile(filePath, source, ts.ScriptTarget.Latest, true);
  const ranges = [];
  const jsxText = [];
  const add = (found) => {
    for (const { pos, end } of found ?? []) ranges.push({ start: pos, end });
  };
  const visit = (node) => {
    if (node.kind === ts.SyntaxKind.JSDoc) {
      add([node]);
      return;
    }
    if (node.kind === ts.SyntaxKind.JsxText) {
      jsxText.push(node);
      return;
    }
    add(ts.getLeadingCommentRanges(source, node.pos));
    add(ts.getTrailingCommentRanges(source, node.end));
    node.getChildren(file).forEach(visit);
  };
  visit(file);
  return ranges.filter(({ start }) => !jsxText.some((text) => start >= text.pos && start < text.end));
}

function svelteComments(source, filePath) {
  const ast = parse(source, { modern: true, filename: filePath });
  const ranges = [...ast.comments, ...(ast.css?.comments ?? [])];
  const visit = (node) => {
    if (Array.isArray(node)) {
      node.forEach(visit);
    } else if (node && typeof node === 'object') {
      if (node.type === 'Comment') ranges.push(node);
      Object.values(node).forEach(visit);
    }
  };
  visit(ast.fragment);
  return ranges;
}

function commentRanges(source, filePath) {
  const extract = filePath.endsWith('.rs')
    ? rustComments
    : filePath.endsWith('.svelte')
      ? svelteComments
      : scriptComments;
  const byStart = new Map(extract(source, filePath).map(({ start, end }) => [start, { start, end }]));
  return [...byStart.values()].sort((a, b) => a.start - b.start);
}

function commentBlocks(source, filePath) {
  const blocks = [];
  let line = 1;
  let counted = 0;
  for (const { start, end } of commentRanges(source, filePath)) {
    for (; counted < start; counted++) {
      if (source[counted] === '\n') line++;
    }
    const raw = source.slice(start, end);
    const prefix = raw.match(/^\/\/[/!]?/)?.[0];
    const ownLine = source.slice(source.lastIndexOf('\n', start - 1) + 1, start).trim() === '';
    const lines = raw.split('\n').map((part, index) => ({
      line: line + index,
      text: part
        .trim()
        .replace(index === 0 ? /^(?:\/{2,}!?|\/\*[*!]?|<!--)/ : /^\*(?!\/)/, '')
        .replace(prefix ? /$/ : /(?:\*\/|-->)$/, '')
        .trim()
    }));
    const previous = blocks.at(-1);
    if (prefix && ownLine && previous?.prefix === prefix && previous.lines.at(-1).line === line - 1) {
      previous.lines.push(...lines);
    } else {
      blocks.push({ start, prefix: ownLine ? prefix : undefined, lines });
    }
  }
  return blocks;
}

export function findComments(source, filePath) {
  return commentBlocks(source, filePath).flatMap((block) => {
    const atTopOfFile = source.slice(0, block.start).replace(/^#!.*/, '').trim() === '';
    let allowed = atTopOfFile && block.lines.some(({ text }) => LICENSE.test(text));
    return block.lines
      .filter(({ text }) => text !== '')
      .map(({ line, text }) => {
        allowed ||= MARKER.test(text);
        return { file: filePath, line, text, allowed: allowed || DIRECTIVE.test(text) };
      });
  });
}

const countByText = (comments) => {
  const counts = new Map();
  for (const { text } of comments) counts.set(text, (counts.get(text) ?? 0) + 1);
  return counts;
};

export function findNewComments(files) {
  const disallowed = (source, filePath) =>
    findComments(source, filePath).filter((comment) => !comment.allowed);
  const net = new Map();
  const candidates = [];

  for (const { path: filePath, before, after } of files) {
    const old = countByText(disallowed(before, filePath));
    const current = disallowed(after, filePath);
    const added = countByText(current);
    for (const [text, count] of old) {
      net.set(text, (net.get(text) ?? 0) - count);
      added.set(text, (added.get(text) ?? 0) - count);
    }
    for (const [text, count] of countByText(current)) net.set(text, (net.get(text) ?? 0) + count);
    for (const comment of current.toReversed()) {
      if (added.get(comment.text) > 0) {
        added.set(comment.text, added.get(comment.text) - 1);
        candidates.push(comment);
      }
    }
  }

  return candidates
    .filter(({ text }) => {
      const remaining = net.get(text);
      net.set(text, remaining - 1);
      return remaining > 0;
    })
    .sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line);
}

function git(root, ...args) {
  return execFileSync('git', args, { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
}

function mergeBase(root) {
  const ref = BASE_REFS.find(
    (name) => spawnSync('git', ['rev-parse', '--verify', '--quiet', name], { cwd: root }).status === 0
  );
  if (!ref) {
    throw new Error(`Comment lint needs one of ${BASE_REFS.join(', ')} to compare against in ${root}.`);
  }
  return git(root, 'merge-base', 'HEAD', ref).trim();
}

export function changedFiles(root) {
  const base = mergeBase(root);
  const list = (...args) => git(root, ...args).split('\0').filter(Boolean);
  const inBase = new Set(list('ls-tree', '-r', '-z', '--name-only', base));
  const changed = new Set([
    ...list('diff', '--name-only', '--no-renames', '-z', base),
    ...list('ls-files', '--others', '--exclude-standard', '-z')
  ]);
  return [...changed]
    .filter((filePath) => SOURCE_FILE.test(filePath))
    .map((filePath) => {
      const full = path.join(root, filePath);
      return {
        path: filePath,
        before: inBase.has(filePath) ? git(root, 'show', `${base}:${filePath}`) : '',
        after: fs.existsSync(full) ? fs.readFileSync(full, 'utf8') : ''
      };
    });
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const files = changedFiles(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'));
  const violations = findNewComments(files);

  if (violations.length > 0) {
    console.error(`Comment lint failed with ${violations.length} new comment line(s):\n`);
    for (const v of violations) {
      console.error(`  ${v.file}:${v.line}  [no-new-comments]  ${v.text}`);
    }
    console.error('\nDelete the comment. If it explains a non-obvious reason, start it with "why:".');
    process.exit(1);
  } else {
    console.log(`Comment lint passed (${files.length} changed files checked, 0 new comments).`);
  }
}
