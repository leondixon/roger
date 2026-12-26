import { describe, expect, test } from 'bun:test';
import {
  deckCardPopup,
  deckCardTabText,
  deckCardTaskIds,
  deckCardThread,
  deckCardTone,
  deckCardTooltip
} from '../src/lib/orchestratorDeckCards';
import type { OrchDeckCard } from '../src/lib/stores/orchestrator.svelte';
import type { OrchTask } from '../src/lib/types';

const task = (id: string, over: Partial<OrchTask> = {}) =>
  ({ id, title: 'Plan CA-964: Tighten TLS', work_key: 'CA-964', ticket_number: 158, ...over }) as OrchTask;

const card = (over: Record<string, unknown>) =>
  ({ key: 'k', task: task('t1'), ...over }) as unknown as OrchDeckCard;

describe('deck cards', () => {
  test('a tab shows the ticket ID, with the step and title in its tooltip', () => {
    const kinds: [Record<string, unknown>, string, string][] = [
      [{ kind: 'decision', decision: { kind: 'plan' } }, 'Plan', 'plan'],
      [{ kind: 'decision', decision: { kind: 'decision' } }, 'Decision', 'warn'],
      [{ kind: 'approval' }, 'Approval', 'danger'],
      [{ kind: 'permission' }, 'Permission', 'danger'],
      [{ kind: 'review' }, 'Review', 'accent'],
      [{ kind: 'results' }, 'Results', 'accent'],
      [{ kind: 'blocked' }, 'Blocked', 'muted']
    ];
    for (const [over, step, tone] of kinds) {
      expect(deckCardTabText(card(over))).toBe('CA-964');
      expect(deckCardTooltip(card(over))).toBe(`CA-964: Tighten TLS — ${step} · R-158`);
      expect(deckCardTone(card(over))).toBe(tone as ReturnType<typeof deckCardTone>);
    }
  });

  test('an internal ID is not repeated in the tooltip', () => {
    const review = card({ kind: 'review', task: task('t1', { title: 'Tidy', work_key: null }) });
    expect(deckCardTabText(review)).toBe('R-158');
    expect(deckCardTooltip(review)).toBe('R-158: Tidy — Review');
  });

  test('cards without a thread or an ID keep their step word', () => {
    const reply = card({ kind: 'reply', task: null, reply: { turns: [{ promptText: 'Why?' }] } });
    expect(deckCardTabText(reply)).toBe('Reply');
    expect(deckCardTooltip(reply)).toBe('Why?');
    expect(deckCardTone(reply)).toBe('reply');

    const setup = card({ kind: 'mcp_setup', task: null, setup: { query: 'linear' } });
    expect(deckCardTabText(setup)).toBe('MCP setup');
    expect(deckCardTooltip(setup)).toBe('MCP setup: linear');
    expect(deckCardTone(setup)).toBe('accent');

    const chatSingle = card({
      kind: 'chat',
      task: null,
      chats: [{ id: 'c1', title: 'Quick question' }],
      activeChat: { id: 'c1', title: 'Quick question' }
    });
    expect(deckCardTabText(chatSingle)).toBe('Chat');
    expect(deckCardTooltip(chatSingle)).toBe('Quick question');
    expect(deckCardTone(chatSingle)).toBe('accent');

    const chatEmpty = card({
      kind: 'chat',
      task: null,
      chats: [],
      activeChat: null
    });
    expect(deckCardTabText(chatEmpty)).toBe('Chat');
    expect(deckCardTooltip(chatEmpty)).toBe('Chat');
    expect(deckCardTone(chatEmpty)).toBe('accent');

    const old = card({
      kind: 'review',
      task: task('t1', { title: 'Tidy', work_key: null, ticket_number: undefined })
    });
    expect(deckCardTabText(old)).toBe('Review');
    expect(deckCardTooltip(old)).toBe('Tidy — Review');

    const orphan = card({ kind: 'decision', task: null, decision: { kind: 'decision' } });
    expect(deckCardTabText(orphan)).toBe('Decision');
    expect(deckCardTooltip(orphan)).toBe('Decision');
  });

  test("a sub-thread's question shows its parent and names the sub-thread", () => {
    const parent = task('p', { title: 'Compare logins', work_key: null, ticket_number: 7 });
    const ask = card({
      kind: 'decision',
      decision: { kind: 'decision' },
      task: task('s1', { title: 'B: OAuth', work_key: null, ticket_number: 9 }),
      ask: { parent, taskIds: ['s1', 's2'] }
    });
    expect(deckCardThread(ask)).toBe(parent);
    expect(deckCardTabText(ask)).toBe('R-7');
    expect(deckCardTooltip(ask)).toBe('R-7: Compare logins — Decision · from B: OAuth');
    expect(deckCardTaskIds(ask)).toEqual(['s1', 's2']);
  });

  test('builds popup title and step metadata without repeating internal IDs', () => {
    expect(deckCardPopup(card({ kind: 'decision', decision: { kind: 'plan' } }))).toEqual({
      title: 'Tighten TLS',
      meta: 'Plan · R-158'
    });

    const internal = card({
      kind: 'decision',
      decision: { kind: 'plan' },
      task: task('t2', { title: 'Plan: Detached sandbox', work_key: null, ticket_number: 166 })
    });
    expect(deckCardPopup(internal)).toEqual({
      title: 'Plan: Detached sandbox',
      meta: 'Plan'
    });

    const parent = task('p', { title: 'Compare logins', work_key: null, ticket_number: 7 });
    const ask = card({
      kind: 'decision',
      decision: { kind: 'decision' },
      task: task('s1', { title: 'B: OAuth', work_key: null, ticket_number: 9 }),
      ask: { parent, taskIds: ['s1', 's2'] }
    });
    expect(deckCardPopup(ask)).toEqual({
      title: 'Compare logins',
      meta: 'Decision · from B: OAuth'
    });

    const reply = card({ kind: 'reply', task: null, reply: { turns: [{ promptText: 'Why?' }] } });
    expect(deckCardPopup(reply)).toEqual({
      title: 'Why?',
      meta: 'Reply'
    });

    const setup = card({ kind: 'mcp_setup', task: null, setup: { query: 'linear' } });
    expect(deckCardPopup(setup)).toEqual({
      title: 'linear',
      meta: 'MCP setup'
    });

    const chatSingle = card({
      kind: 'chat',
      task: null,
      chats: [{ id: 'c1', title: 'Quick question' }],
      activeChat: { id: 'c1', title: 'Quick question' }
    });
    expect(deckCardPopup(chatSingle)).toEqual({
      title: 'Quick question',
      meta: 'Chat'
    });

    const chatMulti = card({
      kind: 'chat',
      task: null,
      chats: [
        { id: 'c1', title: 'Quick question' },
        { id: 'c2', title: 'Follow-up' }
      ],
      activeChat: { id: 'c2', title: 'Follow-up' }
    });
    expect(deckCardPopup(chatMulti)).toEqual({
      title: 'Follow-up',
      meta: 'Chat · 2 tabs'
    });

    const chatEmpty = card({
      kind: 'chat',
      task: null,
      chats: [],
      activeChat: null
    });
    expect(deckCardPopup(chatEmpty)).toEqual({
      title: 'Standalone chat',
      meta: 'Chat'
    });
  });

  test('threads project prefixes through tab text, tooltip, and popup', () => {
    const prefixes = new Map([['p-aoe', 'AOES']]);
    const internal = card({
      kind: 'review',
      task: task('t3', {
        title: 'AOES-12: Update charts',
        work_key: null,
        ticket_number: 12,
        project_id: 'p-aoe'
      })
    });
    expect(deckCardTabText(internal, prefixes)).toBe('AOES-12');
    expect(deckCardTooltip(internal, prefixes)).toBe('AOES-12: Update charts — Review');
    expect(deckCardPopup(internal, prefixes)).toEqual({
      title: 'Update charts',
      meta: 'Review'
    });

    const linear = card({
      kind: 'decision',
      decision: { kind: 'plan' },
      task: task('t4', {
        title: 'Plan CA-964: Tighten TLS',
        work_key: 'CA-964',
        ticket_number: 158,
        project_id: 'p-aoe'
      })
    });
    expect(deckCardTabText(linear, prefixes)).toBe('CA-964');
    expect(deckCardTooltip(linear, prefixes)).toBe('CA-964: Tighten TLS — Plan · AOES-158');
    expect(deckCardPopup(linear, prefixes)).toEqual({
      title: 'Tighten TLS',
      meta: 'Plan · AOES-158'
    });
  });
});
