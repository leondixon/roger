import { describe, expect, test } from 'bun:test';
import { PLAN_OTHER_OPTION_ID } from '../src/lib/orchestratorPlanCard';
import {
  activePlanQuotes,
  appendQueuedFeedback,
  carryOverPlanDraft,
  createPlanDraft,
  findPreviousPlanReplies,
  formatChangesWaiting,
  formatHeldPlanNote,
  formatReplyStatusLine,
  groupPlanQuotes,
  markDecisionFilesSent,
  markDecisionNotesSent,
  mergePlanReply,
  mergePlanReplySnapshot,
  nextReplyAfter,
  planReplyPosition,
  planFileMoves,
  planReplyState,
  routePlanSend,
  trackPlanQuote,
  unsentDecisionNotes
} from '../src/lib/orchestratorPlanReplies';
import { insertInlineQuote } from '../src/lib/inlineQuote';
import type { Attachment, OrchDecision, OrchDecisionQuestion, OrchPlanReply } from '../src/lib/types';

function reply(id: string, patch: Partial<OrchPlanReply> = {}): OrchPlanReply {
  return {
    id,
    decision_id: 'dec-1',
    task_id: 'task-1',
    kind: 'reply',
    title: id,
    quotes: [],
    status: 'open',
    working: false,
    error: null,
    proposed_change: null,
    position: Number(id.replace(/\D/g, '')) || 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    messages: [],
    ...patch
  };
}

const CHANGE = { summary: 'x', edits: [{ section_heading: null, before: 'a', after: 'b' }] };

function question(id: string, patch: Partial<OrchDecisionQuestion> = {}): OrchDecisionQuestion {
  return {
    id,
    prompt: `Prompt ${id}`,
    options: [
      { id: `${id}-a`, label: 'A', description: null, recommended: true },
      { id: `${id}-b`, label: 'B', description: null, recommended: false }
    ],
    ...patch
  };
}

function plan(id: string, patch: Partial<OrchDecision> = {}): OrchDecision {
  return {
    id,
    task_id: 'task-1',
    kind: 'plan',
    title: id,
    question: '',
    summary: '',
    options: [],
    questions: [],
    status: 'pending',
    answer: null,
    created_at: '2026-01-01T00:00:00Z',
    resolved_at: null,
    ...patch
  };
}

describe('quote tracking', () => {
  test('keeps the full text behind a truncated label and the section heading', () => {
    const long = 'Not certain: it depends on the test server rejecting a second upload for this document';
    const [quote] = trackPlanQuote([], long, 'The staging check');
    const note = insertInlineQuote('', long).text;

    expect(quote.text).toBe(long);
    expect(quote.label).not.toBe(`“${long}”`);
    expect(note).toContain(quote.label);
    expect(quote.section_heading).toBe('The staging check');
  });

  test('a quote counts only while its label is still in the note', () => {
    const quotes = trackPlanQuote(trackPlanQuote([], 'first point'), 'second point');

    expect(activePlanQuotes('“second point” why?', quotes).map((q) => q.text)).toEqual([
      'second point'
    ]);
    expect(activePlanQuotes('no quotes left', quotes)).toEqual([]);
  });

  test('counts one quote per occurrence of a repeated label, newest first', () => {
    const quotes = trackPlanQuote(trackPlanQuote([], 'same', 'One'), 'same', 'Two');

    expect(activePlanQuotes('“same” and “same”', quotes)).toHaveLength(2);
    expect(activePlanQuotes('“same”', quotes).map((q) => q.section_heading)).toEqual(['Two']);
  });

  test('routes a send by quotes, open replies and what was written', () => {
    const base = {
      note: '',
      activeQuoteCount: 0,
      openReplyCount: 0,
      attachmentCount: 0,
      unsentDecisionNoteCount: 0
    };

    expect(routePlanSend({ ...base, note: '“a” why?', activeQuoteCount: 1 })).toBe('replies');
    expect(routePlanSend({ ...base, note: '“a” “b” ', activeQuoteCount: 2 })).toBe('needs-note');
    expect(routePlanSend({ ...base, note: 'also this' })).toBe('default');
    expect(routePlanSend({ ...base, openReplyCount: 1, note: 'also this' })).toBe('held-note');
    expect(routePlanSend({ ...base, openReplyCount: 1, unsentDecisionNoteCount: 1 })).toBe(
      'held-note'
    );
    expect(routePlanSend({ ...base, openReplyCount: 1 })).toBe('nothing');
  });

  test('groups a reply’s quotes by section', () => {
    const quotes = trackPlanQuote(
      trackPlanQuote(trackPlanQuote([], 'a', 'One'), 'b', 'Two'),
      'c',
      'One'
    );

    expect(groupPlanQuotes(quotes).map((g) => [g.heading, g.quotes.length])).toEqual([
      ['One', 2],
      ['Two', 1]
    ]);
  });
});

describe('status and count copy', () => {
  const three = [reply('r1'), reply('r2'), reply('r3')];

  test('all replies still open', () => {
    expect(formatReplyStatusLine(three, three[0])).toBe(
      'The plan updates once all 3 replies are finished.'
    );
  });

  test('one change waiting with two replies left', () => {
    const list = [reply('r1', { status: 'applied' }), three[1], three[2]];

    expect(formatReplyStatusLine(list, list[1])).toBe(
      '1 change waiting. The plan updates once the last 2 replies are finished.'
    );
  });

  test('the last open reply says what finishing does', () => {
    const waiting = [
      reply('r1', { status: 'applied' }),
      reply('r2', { status: 'applied', kind: 'note' }),
      three[2]
    ];
    expect(formatReplyStatusLine(waiting, three[2])).toBe(
      '2 changes waiting. Finishing this updates the plan.'
    );

    const alone = reply('r1');
    expect(formatReplyStatusLine([alone], alone)).toBe(
      'Dismissing this leaves the plan as it is.'
    );
    const changed = reply('r1', { proposed_change: CHANGE });
    expect(formatReplyStatusLine([changed], changed)).toBe('Applying this updates the plan.');
  });

  test('changes waiting counts applied replies and held notes only', () => {
    const held = [reply('r1'), reply('r2', { status: 'dismissed' }), reply('r3', { status: 'applied' })];

    expect(formatChangesWaiting(held.slice(0, 2), 'dec-1')).toBe('');
    expect(formatChangesWaiting(held, 'dec-1')).toBe('1 change waiting');
    expect(
      formatChangesWaiting([...held, reply('r4', { kind: 'note', status: 'applied' })], 'dec-1')
    ).toBe('2 changes waiting');
  });

  test('numbers replies without counting held notes', () => {
    const list = [reply('r1'), reply('r2', { kind: 'note', status: 'applied' }), reply('r3')];

    expect(planReplyPosition(list, list[2])).toEqual({ index: 2, total: 2 });
  });
});

describe('reply state and next reply', () => {
  const answered: OrchPlanReply['messages'] = [
    {
      id: 'm',
      decision_id: 'dec-1',
      question_id: '',
      role: 'assistant',
      content: 'No.',
      thoughts: [],
      tool_calls: [],
      created_at: ''
    }
  ];

  test('working wins over failed, then change ready, then answered, else waiting', () => {
    const all = { working: true, error: 'x', proposed_change: CHANGE, messages: answered };

    expect(planReplyState(reply('r1', all))).toBe('working');
    expect(planReplyState(reply('r1', { ...all, working: false }))).toBe('failed');
    expect(planReplyState(reply('r1', { proposed_change: CHANGE, messages: answered }))).toBe(
      'ready'
    );
    expect(planReplyState(reply('r1', { messages: answered }))).toBe('answered');
    expect(planReplyState(reply('r1'))).toBe('waiting');
  });

  test('goes to the next open reply of the plan, wrapping, else none', () => {
    const list = [
      reply('r1'),
      reply('r2', { status: 'dismissed' }),
      reply('r3'),
      reply('r4', { decision_id: 'dec-2' })
    ];

    expect(nextReplyAfter(list, list[0])).toBe('r3');
    expect(nextReplyAfter(list, list[2])).toBe('r1');
    expect(nextReplyAfter([list[0], list[3]], list[0])).toBeNull();
  });
});

describe('queued feedback', () => {
  test('keeps every entry in order, one per line', () => {
    const file = { id: 'a1' } as Attachment;
    const first = appendQueuedFeedback(undefined, { content: 'Make it 7 days', attachments: [] });
    const second = appendQueuedFeedback(first, { content: 'And say why', attachments: [file] });

    expect(first.content).toBe('Make it 7 days');
    expect(appendQueuedFeedback(second, { content: 'Thanks', attachments: [] })).toEqual({
      content: 'Make it 7 days\nAnd say why\nThanks',
      attachments: [file]
    });
  });
});

describe('newer updated_at wins', () => {
  const older = reply('r1', { updated_at: '2026-01-01T00:00:00.100+00:00', working: true });
  const newer = reply('r1', { updated_at: '2026-01-01T00:00:00.200+00:00' });

  test('whichever of the response and the event arrives first', () => {
    const list = [newer];

    expect(mergePlanReply(list, older)).toBe(list);
    expect(mergePlanReply([older], newer)).toEqual([newer]);
    expect(mergePlanReply([], older)).toEqual([older]);
  });

  test('orders timestamps that differ below a millisecond', () => {
    const early = reply('r1', { updated_at: '2026-01-01T00:00:00.100100+00:00' });
    const late = reply('r1', { updated_at: '2026-01-01T00:00:00.100900+00:00' });
    const list = [late];

    expect(mergePlanReply(list, early)).toBe(list);
  });

  test('a snapshot drops unknown replies but never rolls one back', () => {
    expect(mergePlanReplySnapshot([newer, reply('r2')], [older])).toEqual([newer]);
    expect(mergePlanReplySnapshot([older], [newer])).toEqual([newer]);
  });
});

describe('draft carry-over', () => {
  const before = plan('dec-1', {
    status: 'resolved',
    questions: [question('q1'), question('q2'), question('q3'), question('q4')]
  });
  const after = plan('dec-2', {
    questions: [
      question('n1', { prompt: 'Prompt q1' }),
      question('n2', { prompt: 'Prompt q2' }),
      question('n3', { prompt: 'Reworded' }),
      question('n4', {
        prompt: 'Prompt q4',
        options: [{ id: 'other', label: 'C', description: null, recommended: true }]
      })
    ]
  });
  const draft = {
    ...createPlanDraft(before),
    note: 'still thinking',
    stepIndex: 3,
    visitedMaxStep: 4,
    answers: {
      q1: { optionId: 'q1-b', customText: '', note: 'unsent' },
      q2: { optionId: PLAN_OTHER_OPTION_ID, customText: 'my way', note: '' },
      q3: { optionId: 'q3-b', customText: '', note: 'lost' },
      q4: { optionId: 'q4-b', customText: '', note: 'lost' }
    }
  };

  test('keeps answers for unchanged questions and the unsent note', () => {
    const next = carryOverPlanDraft(before, draft, after);

    expect(next.note).toBe('still thinking');
    expect(next.stepIndex).toBe(0);
    expect(next.visitedMaxStep).toBe(0);
    expect(next.answers.n1).toEqual({ optionId: 'n1-b', customText: '', note: 'unsent' });
    expect(next.answers.n2.customText).toBe('my way');
    expect(next.answers.n3).toEqual({ optionId: 'n3-a', customText: '', note: '' });
    expect(next.answers.n4.optionId).toBe('other');
  });

  test('does not offer an already sent decision note again', () => {
    const sentNotes = markDecisionNotesSent(before.questions!, draft);
    const next = carryOverPlanDraft(before, { ...draft, sentNotes }, after);

    expect(next.answers.n1.note).toBe('');
    expect(next.answers.n2.customText).toBe('my way');
    expect(unsentDecisionNotes(after.questions!, next)).toEqual([]);
  });

  test('a held note carries only the decisions the user wrote on', () => {
    const questions = [question('q1'), question('q5')];
    const held = { ...draft, answers: { ...draft.answers, q5: createPlanDraft(before).answers.q1 } };
    const content = formatHeldPlanNote({ questions, draft: held, discourse: 'and this' });

    expect(content).toBe(
      'Decision notes:\n1. Prompt q1\n   Answer: B\n   Note: unsent\n\nand this'
    );
  });
});

describe('files on decision notes', () => {
  const questions = [question('q1'), question('q2')];
  const before = plan('dec-1', { status: 'resolved', questions });
  const after = plan('dec-2', {
    questions: [
      question('n2', { prompt: 'Prompt q2', options: questions[1].options }),
      question('n1', { prompt: 'Reworded' })
    ]
  });
  const file = { id: 'att-1', filename: 'att-1.png', original_name: 'shot.png' } as Attachment;
  const files = { q2: [file] };
  const draft = createPlanDraft(before);

  test('a file alone is an unsent note until it is sent', () => {
    expect(unsentDecisionNotes(questions, draft, files).map((q) => q.id)).toEqual(['q2']);
    expect(formatHeldPlanNote({ questions, draft, discourse: '', filesByQuestionId: files })).toBe(
      'Decision notes:\n2. Prompt q2\n   Answer: A\n   Files: shot.png (att-1.png)'
    );

    const sentFiles = markDecisionFilesSent(questions, draft, files);
    expect(unsentDecisionNotes(questions, { ...draft, sentFiles }, files)).toEqual([]);
    expect(
      unsentDecisionNotes(questions, { ...draft, sentFiles }, { q2: [file, { ...file, id: 'att-2' }] })
    ).toHaveLength(1);
  });

  test('sent files of a custom answer stay sent in the next plan version', () => {
    const answers = {
      ...draft.answers,
      q2: { optionId: PLAN_OTHER_OPTION_ID, customText: '', note: '' }
    };
    const sentFiles = markDecisionFilesSent(questions, draft, files);
    const next = carryOverPlanDraft(before, { ...draft, answers, sentFiles }, after);

    expect(next.sentFiles).toEqual({ n2: ['att-1'] });
    expect(unsentDecisionNotes(after.questions!, next, { n2: [file] })).toEqual([]);
  });

  test('pending files move with the note and the unchanged questions', () => {
    expect(planFileMoves(before, after)).toEqual([
      { from: 'orch-dec:dec-1', to: 'orch-dec:dec-2' },
      { from: 'orch-dec:dec-1:q2', to: 'orch-dec:dec-2:n2' }
    ]);
  });
});

describe('previous plan replies', () => {
  const decisions = [
    plan('dec-3', { created_at: '2026-01-03T00:00:00Z' }),
    plan('dec-2', { created_at: '2026-01-02T00:00:00Z', status: 'resolved' }),
    plan('dec-1', { created_at: '2026-01-01T00:00:00Z', status: 'resolved' }),
    plan('mid', { kind: 'decision', created_at: '2026-01-02T12:00:00Z' }),
    plan('elsewhere', { task_id: 'task-2', created_at: '2026-01-02T12:00:00Z' })
  ];
  const replies = [
    reply('r1'),
    reply('r2', { decision_id: 'dec-2', status: 'applied' }),
    reply('r3', { decision_id: 'dec-2', status: 'dismissed' }),
    reply('r4', { decision_id: 'dec-2', status: 'applied', kind: 'note' }),
    reply('r5', { decision_id: 'elsewhere', status: 'applied' })
  ];

  test('lists finished replies of the plan immediately before this one', () => {
    expect(findPreviousPlanReplies(decisions, replies, decisions[0]).map((r) => r.id)).toEqual([
      'r2',
      'r3',
      'r4'
    ]);
    expect(findPreviousPlanReplies(decisions, replies, decisions[2])).toEqual([]);
  });
});
