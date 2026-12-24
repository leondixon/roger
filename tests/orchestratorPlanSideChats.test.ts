import { describe, expect, it } from 'bun:test';
import {
  activeEditCount,
  deriveSideChatTabTitle,
  firstEditSectionHeading,
  groupEditsByMessage,
  hasUnmergedEdits,
  nextSideChatAfterDiscard,
  resolveEffectivePlanState,
  sideChatHighlightQuote,
  sideChatsForDecision,
  unmergedSideChatsForDecision,
  upsertPlanSideChat
} from '../src/lib/orchestratorPlanSideChats';
import type { OrchDecisionQuestion, OrchPlanSideChat, OrchPlanSideChatEdit } from '../src/lib/types';

function makeEdit(overrides: Partial<OrchPlanSideChatEdit> = {}): OrchPlanSideChatEdit {
  return {
    id: 'edit-1',
    summary: 'Clarified retry behavior',
    spec_edits: [{ section_heading: 'Retries', before: 'old', after: 'new' }],
    question_updates: [],
    undone: false,
    message_id: 'msg-a1',
    created_at: '2026-12-24T15:00:00Z',
    ...overrides
  };
}

function makeSideChat(overrides: Partial<OrchPlanSideChat> = {}): OrchPlanSideChat {
  return {
    id: 'sc-1',
    decision_id: 'dec-1',
    task_id: 'task-1',
    title: 'Retry logic',
    highlight_text: 'Retry up to 3 times with backoff',
    section_heading: 'Retries',
    status: 'open',
    model_override: null,
    draft_spec_markdown: null,
    draft_questions: null,
    edits: [],
    conflict_note: null,
    position: 0,
    created_at: '2026-12-24T15:00:00Z',
    updated_at: '2026-12-24T15:00:00Z',
    messages: [],
    ...overrides
  };
}

const baseQuestions: OrchDecisionQuestion[] = [
  {
    id: 'q1',
    prompt: 'Which backoff?',
    options: [{ id: 'o1', label: 'Exponential', description: null, recommended: true }]
  }
];

describe('orchestratorPlanSideChats', () => {
  it('filters discarded tabs and orders by position', () => {
    const list = [
      makeSideChat({ id: 'sc-2', position: 2 }),
      makeSideChat({ id: 'sc-discarded', position: 1, status: 'discarded' }),
      makeSideChat({ id: 'sc-other', decision_id: 'dec-2', position: 0 }),
      makeSideChat({ id: 'sc-0', position: 0 })
    ];
    expect(sideChatsForDecision(list, 'dec-1').map((c) => c.id)).toEqual(['sc-0', 'sc-2']);
  });

  it('upserts side chats while keeping position order', () => {
    const initial = [makeSideChat({ id: 'sc-1', position: 1 })];
    const added = upsertPlanSideChat(initial, makeSideChat({ id: 'sc-0', position: 0 }));
    expect(added.map((c) => c.id)).toEqual(['sc-0', 'sc-1']);
    const updated = upsertPlanSideChat(added, makeSideChat({ id: 'sc-1', position: 1, title: 'Updated' }));
    expect(updated[1].title).toBe('Updated');
    expect(updated).toHaveLength(2);
  });

  it('counts only active (non-undone) edits and identifies unmerged open tabs', () => {
    const open = makeSideChat({
      id: 'sc-open',
      edits: [makeEdit({ id: 'e1' }), makeEdit({ id: 'e2', undone: true })]
    });
    const merged = makeSideChat({
      id: 'sc-merged',
      status: 'merged',
      edits: [makeEdit({ id: 'e3' })]
    });
    expect(activeEditCount(open)).toBe(1);
    expect(hasUnmergedEdits(open)).toBe(true);
    expect(hasUnmergedEdits(merged)).toBe(false);
    expect(unmergedSideChatsForDecision([open, merged], 'dec-1').map((c) => c.id)).toEqual([
      'sc-open'
    ]);
  });

  it('resolves divergent branch state vs base view vs merged tab', () => {
    const draftQuestions: OrchDecisionQuestion[] = [
      {
        id: 'q1',
        prompt: 'Which backoff with jitter?',
        options: [{ id: 'o1', label: 'Full jitter', description: null, recommended: true }]
      }
    ];
    const openBranch = makeSideChat({
      draft_spec_markdown: '# Draft plan',
      draft_questions: draftQuestions,
      edits: [makeEdit()]
    });

    const branchView = resolveEffectivePlanState({
      canonicalMarkdown: '# Base plan',
      canonicalQuestions: baseQuestions,
      sideChatOpen: true,
      activeSideChat: openBranch,
      viewingBasePlan: false
    });
    expect(branchView.markdown).toBe('# Draft plan');
    expect(branchView.questions).toEqual(draftQuestions);
    expect(branchView.isBranchPreview).toBe(true);
    expect(branchView.activeEditCount).toBe(1);

    const baseToggle = resolveEffectivePlanState({
      canonicalMarkdown: '# Base plan',
      canonicalQuestions: baseQuestions,
      sideChatOpen: true,
      activeSideChat: openBranch,
      viewingBasePlan: true
    });
    expect(baseToggle.markdown).toBe('# Base plan');
    expect(baseToggle.questions).toEqual(baseQuestions);
    expect(baseToggle.isBranchPreview).toBe(false);
    expect(baseToggle.activeEditCount).toBe(1);

    const mergedView = resolveEffectivePlanState({
      canonicalMarkdown: '# Canonical merged plan',
      canonicalQuestions: baseQuestions,
      sideChatOpen: true,
      activeSideChat: { ...openBranch, status: 'merged' },
      viewingBasePlan: false
    });
    expect(mergedView.markdown).toBe('# Canonical merged plan');
    expect(mergedView.isBranchPreview).toBe(false);
  });

  it('derives clean truncated tab titles', () => {
    expect(deriveSideChatTabTitle('   ')).toBe('Side chat');
    expect(deriveSideChatTabTitle('Retry  with\nbackoff')).toBe('Retry with backoff');
    expect(deriveSideChatTabTitle('A very long selected passage from the plan document', 16)).toBe(
      'A very long sel…'
    );
  });

  it('picks fallback tab after discard and groups edits by message id', () => {
    const list = [makeSideChat({ id: 'sc-1', position: 0 }), makeSideChat({ id: 'sc-2', position: 1 })];
    expect(nextSideChatAfterDiscard(list, 'dec-1', 'sc-2')).toBe('sc-1');
    expect(nextSideChatAfterDiscard([list[0]], 'dec-1', 'sc-1')).toBeNull();

    const chat = makeSideChat({
      messages: [
        {
          id: 'msg-a1',
          decision_id: 'dec-1',
          question_id: 'sc-1',
          role: 'assistant',
          content: 'Done',
          thoughts: [],
          tool_calls: [],
          created_at: '2026-12-24T15:00:00Z'
        }
      ],
      edits: [makeEdit({ id: 'e1', message_id: 'msg-a1' }), makeEdit({ id: 'e2', message_id: null })]
    });
    const grouped = groupEditsByMessage(chat);
    expect(grouped.byMessageId['msg-a1'].map((e) => e.id)).toEqual(['e1']);
    expect(grouped.unlinked.map((e) => e.id)).toEqual(['e2']);
  });

  it('builds highlight quote and edit heading fallback', () => {
    const chat = makeSideChat();
    expect(sideChatHighlightQuote(chat)).toEqual({
      label: 'Retry up to 3 times with ba…',
      text: 'Retry up to 3 times with backoff',
      section_heading: 'Retries'
    });
    expect(firstEditSectionHeading(makeEdit({ spec_edits: [] }), chat)).toBe('Retries');
    expect(
      firstEditSectionHeading(
        makeEdit({ spec_edits: [{ section_heading: 'Timeouts', before: '', after: 'x' }] }),
        chat
      )
    ).toBe('Timeouts');
  });
});
