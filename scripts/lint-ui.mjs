#!/usr/bin/env node
/**
 * Enforces banned UI patterns that don't need prose in AGENTS.md:
 * - `no-inset-left-stripe`: bans `box-shadow: inset >=2px 0 ...` left-edge stripes on cards/rows.
 * - `no-rounded-left-accent-border`: bans `border-left` / `border-left-width` >= 2px on rounded
 *   elements (anything with a non-zero top-left or bottom-left `border-radius`).
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * Replace CSS comments with spaces/newlines so line numbers stay exact.
 * @param {string} css
 */
function stripCssComments(css) {
  return css.replace(/\/\*[\s\S]*?\*\//g, (match) => match.replace(/[^\n]/g, ' '));
}

/**
 * Returns true if a `border-radius` value rounds the top-left or bottom-left corner.
 * Square-left shapes like `0 6px 6px 0` or `0` return false.
 * @param {string} rawValue
 */
export function hasRoundedLeftCorners(rawValue) {
  const value = rawValue.split('/')[0].trim().replace(/\s*!important\s*$/i, '');
  if (!value || value === 'none' || value === 'inherit' || value === 'initial') return false;
  const parts = value.split(/\s+/);
  const isZero = (token) => /^0(?:[a-z%]+)?$/i.test(token);
  if (parts.length === 1) return !isZero(parts[0]);
  if (parts.length === 2) return !isZero(parts[0]) || !isZero(parts[1]);
  if (parts.length === 3) return !isZero(parts[0]) || !isZero(parts[1]);
  // 4-value syntax: top-left, top-right, bottom-right, bottom-left
  return !isZero(parts[0]) || !isZero(parts[3]);
}

/**
 * Extract top-level / nested leaf CSS declaration blocks with selector, body, and line number.
 * @param {string} css
 */
function parseCssBlocks(css) {
  const clean = stripCssComments(css);
  const blocks = [];
  let i = 0;
  let line = 1;

  function advanceTo(idx) {
    while (i < idx) {
      if (clean[i] === '\n') line++;
      i++;
    }
  }

  /** @param {number} end */
  function scan(end) {
    let selStart = i;
    while (i < end) {
      const ch = clean[i];
      if (ch === '{') {
        const selector = clean.slice(selStart, i).trim();
        const openIdx = i;
        const startLine = line;
        // Find matching closing brace
        let depth = 1;
        let j = i + 1;
        while (j < end && depth > 0) {
          if (clean[j] === '{') depth++;
          else if (clean[j] === '}') depth--;
          j++;
        }
        const closeIdx = j - 1;
        const inner = clean.slice(openIdx + 1, closeIdx);
        if (selector.startsWith('@media') || selector.startsWith('@supports') || selector.startsWith('@layer') || selector.startsWith('@container')) {
          advanceTo(openIdx + 1);
          scan(closeIdx);
          advanceTo(j);
        } else if (!selector.startsWith('@keyframes') && !selector.startsWith('@-webkit-keyframes')) {
          blocks.push({ selector, body: inner, startLine });
          advanceTo(j);
        } else {
          advanceTo(j);
        }
        selStart = i;
      } else if (ch === ';') {
        advanceTo(i + 1);
        selStart = i;
      } else {
        advanceTo(i + 1);
      }
    }
  }

  scan(clean.length);
  return blocks;
}

/**
 * Extract leading class/id/tag selector roots (e.g. `.appr-card.pending:not(.compact)` -> `.appr-card`).
 * @param {string} selectorGroup
 */
function extractSelectorRoots(selectorGroup) {
  const roots = new Set();
  for (const part of selectorGroup.split(',')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    // Take the last compound selector in a combinator chain, then its first simple class/id token
    const segments = trimmed.split(/[\s>+~]+/).filter(Boolean);
    const last = segments[segments.length - 1];
    const match = last?.match(/^[.#][a-zA-Z0-9_-]+/);
    if (match) roots.add(match[0]);
  }
  return roots;
}

/**
 * Find line number of a regex match offset within a block body.
 * @param {string} body
 * @param {number} offset
 * @param {number} blockStartLine
 */
function lineAtOffset(body, offset, blockStartLine) {
  let extra = 0;
  for (let i = 0; i < offset; i++) {
    if (body[i] === '\n') extra++;
  }
  return blockStartLine + extra;
}

/**
 * Lint a CSS string and return violation objects.
 * @param {string} css
 * @param {string} filePath
 * @param {number} [lineOffset=0]
 * @returns {Array<{ file: string, line: number, rule: string, message: string }>}
 */
export function lintCssSource(css, filePath, lineOffset = 0) {
  const violations = [];
  const blocks = parseCssBlocks(css);

  // First pass: record which selector roots have rounded left corners in this stylesheet
  const roundedRoots = new Set();
  for (const block of blocks) {
    const radiusMatch = block.body.match(/\bborder-radius\s*:\s*([^;]+)/i);
    if (radiusMatch && hasRoundedLeftCorners(radiusMatch[1])) {
      for (const root of extractSelectorRoots(block.selector)) {
        roundedRoots.add(root);
      }
    }
  }

  // Second pass: check every block for banned left-accent patterns
  for (const block of blocks) {
    // Rule 1: `box-shadow: ... inset >=2px 0 ...`
    const insetRe = /\bbox-shadow\s*:[^;]*\binset\s+([0-9.]+)px\s+0(?:\s|px)/gi;
    let m;
    while ((m = insetRe.exec(block.body)) !== null) {
      const width = Number.parseFloat(m[1]);
      if (width >= 2) {
        violations.push({
          file: filePath,
          line: lineOffset + lineAtOffset(block.body, m.index, block.startLine),
          rule: 'no-inset-left-stripe',
          message: `Banned inset left stripe (${m[0].trim()}) in "${block.selector}". Use uniform 1px borders, background tint, pills, or icons instead.`
        });
      }
    }

    // Rule 2: `border-left: >=2px ...` or `border-left-width: >=2px` on a rounded element
    const radiusMatch = block.body.match(/\bborder-radius\s*:\s*([^;]+)/i);
    const hasOwnRoundedLeft = radiusMatch ? hasRoundedLeftCorners(radiusMatch[1]) : false;
    const hasExplicitSquareLeft = radiusMatch ? !hasRoundedLeftCorners(radiusMatch[1]) : false;
    const inheritsRoundedLeft =
      !hasExplicitSquareLeft &&
      [...extractSelectorRoots(block.selector)].some((root) => roundedRoots.has(root));

    if (hasOwnRoundedLeft || inheritsRoundedLeft) {
      const borderLeftRe = /\bborder-left(?:-width)?\s*:\s*([0-9.]+)px\b[^;]*/gi;
      while ((m = borderLeftRe.exec(block.body)) !== null) {
        const width = Number.parseFloat(m[1]);
        if (width >= 2) {
          violations.push({
            file: filePath,
            line: lineOffset + lineAtOffset(block.body, m.index, block.startLine),
            rule: 'no-rounded-left-accent-border',
            message: `Banned thick left-accent border (${m[0].trim()}) on rounded element "${block.selector}". Use uniform 1px borders, background tint, pills, or icons instead.`
          });
        }
      }
    }
  }

  return violations;
}

/**
 * Lint a `.svelte` or `.css` file's source text.
 * @param {string} source
 * @param {string} filePath
 */
export function lintFileSource(source, filePath) {
  if (filePath.endsWith('.css')) {
    return lintCssSource(source, filePath, 0);
  }
  if (!filePath.endsWith('.svelte')) return [];

  const violations = [];
  const styleRe = /<style\b[^>]*>([\s\S]*?)<\/style>/gi;
  let match;
  while ((match = styleRe.exec(source)) !== null) {
    const styleTagEnd = match.index + match[0].indexOf('>') + 1;
    let lineOffset = 0;
    for (let i = 0; i < styleTagEnd; i++) {
      if (source[i] === '\n') lineOffset++;
    }
    violations.push(...lintCssSource(match[1], filePath, lineOffset));
  }
  return violations;
}

/**
 * Recursively collect `.svelte` and `.css` files under `dir`.
 * @param {string} dir
 * @returns {string[]}
 */
function walkUiFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkUiFiles(full));
    } else if (entry.name.endsWith('.svelte') || entry.name.endsWith('.css')) {
      results.push(full);
    }
  }
  return results;
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const srcDir = path.join(repoRoot, 'src');
  const files = walkUiFiles(srcDir);
  const allViolations = [];

  for (const file of files) {
    const rel = path.relative(repoRoot, file);
    const source = fs.readFileSync(file, 'utf8');
    allViolations.push(...lintFileSource(source, rel));
  }

  if (allViolations.length > 0) {
    console.error(`UI lint failed with ${allViolations.length} violation(s):\n`);
    for (const v of allViolations) {
      console.error(`  ${v.file}:${v.line}  [${v.rule}]  ${v.message}`);
    }
    process.exit(1);
  } else {
    console.log(`UI lint passed (${files.length} files checked, 0 violations).`);
  }
}
