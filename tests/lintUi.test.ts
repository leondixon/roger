import { describe, expect, test } from 'bun:test';
import { hasRoundedLeftCorners, lintCssSource, lintFileSource } from '../scripts/lint-ui.mjs';

describe('lint-ui', () => {
  test('detects rounded vs square left corners in border-radius', () => {
    expect(hasRoundedLeftCorners('12px')).toBe(true);
    expect(hasRoundedLeftCorners('var(--radius-md)')).toBe(true);
    expect(hasRoundedLeftCorners('8px 8px 0 0')).toBe(true);
    expect(hasRoundedLeftCorners('0 6px 6px 0')).toBe(false);
    expect(hasRoundedLeftCorners('0')).toBe(false);
  });

  test('flags inset left stripes on cards and rows', () => {
    const css = `
      .msg { border-radius: 10px; }
      .msg.is-done { box-shadow: inset 2px 0 0 var(--success); }
    `;
    const violations = lintCssSource(css, 'Test.svelte');
    expect(violations).toHaveLength(1);
    expect(violations[0].rule).toBe('no-inset-left-stripe');
  });

  test('allows uniform inset rings like focus rings', () => {
    const css = `
      .row:focus-visible { box-shadow: inset 0 0 0 2px var(--focus-ring); }
    `;
    expect(lintCssSource(css, 'Test.svelte')).toHaveLength(0);
  });

  test('flags thick border-left on rounded cards and modifier selectors', () => {
    const css = `
      .card {
        border-radius: 12px;
        border: 1px solid var(--border-subtle);
      }
      .card.pending {
        border-left: 3px solid var(--warning);
      }
      .toast {
        border-radius: var(--radius-md);
        border: 1px solid var(--border-medium);
        border-left-width: 3px;
      }
    `;
    const violations = lintCssSource(css, 'Test.svelte');
    expect(violations).toHaveLength(2);
    expect(violations.every((v) => v.rule === 'no-rounded-left-accent-border')).toBe(true);
  });

  test('allows plain blockquotes, 1px layout dividers, and square-left callouts', () => {
    const css = `
      blockquote { border-left: 3px solid rgba(255, 255, 255, 0.22); }
      .pane { border-left: 1px solid var(--border-subtle); border-radius: 8px; }
      .quote { border-left: 2px solid var(--border-medium); border-radius: 0 6px 6px 0; }
    `;
    expect(lintCssSource(css, 'Test.svelte')).toHaveLength(0);
  });

  test('extracts style blocks from Svelte files with accurate line numbers', () => {
    const svelte = `<div class="card">hi</div>\n<style>\n  .card {\n    border-radius: 10px;\n    border-left: 3px solid red;\n  }\n</style>`;
    const violations = lintFileSource(svelte, 'Card.svelte');
    expect(violations).toHaveLength(1);
    expect(violations[0].line).toBe(5);
  });
});
