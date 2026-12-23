import { expect, test } from 'bun:test';
import { formatCompactTaskModelLabel, formatTaskModelLabel } from '../src/lib/models';
import type { IntegrationsModelsResponse } from '../src/lib/types';

const listed: IntegrationsModelsResponse = {
  antigravity: {
    available: true,
    source: 'acp',
    models: [
      { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)', provider: 'antigravity' },
      { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)', provider: 'antigravity' },
      { id: 'gemini-4-helium-xhigh', name: 'Gemini 4 Helium (XHigh)', provider: 'antigravity' },
      { id: 'gemini-4-helium-medium', name: 'Gemini 4 Helium (Medium)', provider: 'antigravity' }
    ]
  },
  claude_code: {
    available: true,
    source: 'cli',
    models: [
      { id: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 (High)', provider: 'claude' },
      { id: 'claude-opus-5-5-max', name: 'Claude Opus 5.5 (Max)', provider: 'claude' }
    ]
  }
};

function expectBadge(id: string, name: string, models: IntegrationsModelsResponse | null = listed) {
  const badge = formatCompactTaskModelLabel(id, models);
  expect(badge?.label).toBe(name);
  expect(badge?.fullLabel).toBe(name);
}

test('Card headers spell out Extra High', () => {
  expect(formatTaskModelLabel('gemini-4-helium-xhigh', null)).toBe('Gemini 4 Helium (Extra High)');
});

test('Card headers spell out Extra High when the model list uses the short form', () => {
  expect(formatTaskModelLabel('gemini-4-helium-xhigh', listed)).toBe('Gemini 4 Helium (Extra High)');
});

test('Card headers spell out Maximum', () => {
  expect(formatTaskModelLabel('claude-opus-5-5-max', listed)).toBe('Claude Opus 5.5 (Maximum)');
});

test('Card headers keep High, Medium, Minimal and Orchestrator names', () => {
  expect(formatTaskModelLabel('gemini-4-neon-high', null)).toBe('Gemini 4 Neon (High)');
  expect(formatTaskModelLabel('gemini-4-helium-medium', null)).toBe('Gemini 4 Helium (Medium)');
  expect(formatTaskModelLabel('gemini-4-helium-minimal', null)).toBe('Gemini 4 Helium (Minimal)');
  expect(formatTaskModelLabel('gemini-pro-orchestrator-neon', null)).toBe('Orchestrator (Neon)');
});

test('Thread badges show the full Gemini name and effort', () => {
  expectBadge('gemini-4-neon-high', 'Gemini 4 Neon (High)');
  expectBadge('gemini-4-helium-medium', 'Gemini 4 Helium (Medium)');
  expectBadge('gemini-4-helium-minimal', 'Gemini 4 Helium (Minimal)', null);
});

test('Thread badges spell out Extra High', () => {
  expectBadge('gemini-4-helium-xhigh', 'Gemini 4 Helium (Extra High)');
  expectBadge('gemini-4-helium-xhigh', 'Gemini 4 Helium (Extra High)', null);
});

test('Thread badges show the full Claude name and effort', () => {
  expectBadge('claude-opus-5-5-high', 'Claude Opus 5.5 (High)');
  expectBadge('claude-opus-5-5-max', 'Claude Opus 5.5 (Maximum)');
});

test('Thread badges show Orchestrator in full', () => {
  expectBadge('gemini-pro-orchestrator-neon', 'Orchestrator (Neon)');
  expectBadge('gemini-pro-orchestrator-neon', 'Orchestrator (Neon)', null);
});

test('Thread badges keep the right brand, and no model still gives no badge', () => {
  expect(formatCompactTaskModelLabel('gemini-4-neon-high', listed)?.brand).toBe('gemini');
  expect(formatCompactTaskModelLabel('claude-opus-5-5-high', listed)?.brand).toBe('claude');
  expect(formatCompactTaskModelLabel('', listed)).toBeNull();
  expect(formatTaskModelLabel('', null)).toBe('');
});
