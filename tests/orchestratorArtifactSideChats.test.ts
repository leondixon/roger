import { describe, expect, it } from 'bun:test';
import {
  activeArtifactEditCount,
  activeArtifactSideChatEdits,
  dedupeSideChatQuotes,
  deriveArtifactSideChatTitle,
  formatQuoteChipLabel,
  groupArtifactEditsByMessage,
  hasUnappliedArtifactEdits,
  nextArtifactSideChatAfterDiscard,
  sideChatsForArtifact,
  starterPromptsForArtifactKind,
  upsertArtifactSideChat
} from '../src/lib/orchestratorArtifactSideChats';
import type {
  OrchArtifactSideChat,
  OrchArtifactSideChatEdit,
  OrchSideChatQuote
} from '../src/lib/types';

function makeEdit(overrides: Partial<OrchArtifactSideChatEdit> = {}): OrchArtifactSideChatEdit {
  return {
    id: 'edit-1',
    summary: 'Adjusted button spacing',
    content_edits: [{ section_heading: 'Actions', before: 'gap: 4px', after: 'gap: 8px' }],
    undone: false,
    message_id: 'msg-a1',
    created_at: '2026-12-25T12:00:00Z',
    ...overrides
  };
}

function makeQuote(overrides: Partial<OrchSideChatQuote> = {}): OrchSideChatQuote {
  return {
    id: 'q-1',
    kind: 'text',
    label: 'Primary button',
    text: 'Keep the primary CTA above the fold',
    section_heading: 'Hero',
    ...overrides
  };
}

function makeSideChat(overrides: Partial<OrchArtifactSideChat> = {}): OrchArtifactSideChat {
  return {
    id: 'asc-1',
    artifact_id: 'art-1',
    task_id: 'task-1',
    title: 'Hero layout',
    anchor_kind: 'general',
    anchor: null,
    status: 'open',
    model_override: null,
    draft_content: null,
    edits: [],
    conflict_note: null,
    sent_to_thread_at: null,
    position: 0,
    created_at: '2026-12-25T12:00:00Z',
    updated_at: '2026-12-25T12:00:00Z',
    messages: [],
    ...overrides
  };
}

describe('orchestratorArtifactSideChats', () => {
  it('filters discarded tabs and other artifacts while sorting by position then created_at', () => {
    const list = [
      makeSideChat({ id: 'asc-3', position: 1, created_at: '2026-12-25T12:05:00Z' }),
      makeSideChat({ id: 'asc-discarded', position: 0, status: 'discarded' }),
      makeSideChat({ id: 'asc-other', artifact_id: 'art-2', position: 0 }),
      makeSideChat({ id: 'asc-2', position: 1, created_at: '2026-12-25T12:01:00Z' }),
      makeSideChat({ id: 'asc-1', position: 0, created_at: '2026-12-25T12:00:00Z' })
    ];
    expect(sideChatsForArtifact(list, 'art-1').map((c) => c.id)).toEqual([
      'asc-1',
      'asc-2',
      'asc-3'
    ]);
  });

  it('upserts artifact side chats while maintaining order', () => {
    const initial = [makeSideChat({ id: 'asc-2', position: 2 })];
    const added = upsertArtifactSideChat(initial, makeSideChat({ id: 'asc-1', position: 1 }));
    expect(added.map((c) => c.id)).toEqual(['asc-1', 'asc-2']);
    const updated = upsertArtifactSideChat(
      added,
      makeSideChat({ id: 'asc-2', position: 2, title: 'Updated title' })
    );
    expect(updated).toHaveLength(2);
    expect(updated[1].title).toBe('Updated title');
  });

  it('tracks active edits and unapplied status', () => {
    const open = makeSideChat({
      edits: [makeEdit({ id: 'e1' }), makeEdit({ id: 'e2', undone: true })]
    });
    const applied = makeSideChat({
      status: 'applied',
      edits: [makeEdit({ id: 'e3' })]
    });
    expect(activeArtifactSideChatEdits(open).map((e) => e.id)).toEqual(['e1']);
    expect(activeArtifactEditCount(open)).toBe(1);
    expect(hasUnappliedArtifactEdits(open)).toBe(true);
    expect(hasUnappliedArtifactEdits(applied)).toBe(false);
    expect(activeArtifactEditCount(null)).toBe(0);
    expect(hasUnappliedArtifactEdits(undefined)).toBe(false);
  });

  it('groups edits by assistant message id and collects unlinked edits', () => {
    const chat = makeSideChat({
      messages: [
        {
          id: 'msg-a1',
          chat_id: 'asc-1',
          role: 'assistant',
          content: 'Updated.',
          created_at: '2026-12-25T12:00:00Z'
        }
      ],
      edits: [makeEdit({ id: 'e1', message_id: 'msg-a1' }), makeEdit({ id: 'e2', message_id: null })]
    });
    const grouped = groupArtifactEditsByMessage(chat);
    expect(grouped.byMessageId['msg-a1'].map((e) => e.id)).toEqual(['e1']);
    expect(grouped.unlinked.map((e) => e.id)).toEqual(['e2']);
  });

  it('selects fallback tab after discard', () => {
    const list = [
      makeSideChat({ id: 'asc-1', position: 0 }),
      makeSideChat({ id: 'asc-2', position: 1 })
    ];
    expect(nextArtifactSideChatAfterDiscard(list, 'art-1', 'asc-2')).toBe('asc-1');
    expect(nextArtifactSideChatAfterDiscard([list[0]], 'art-1', 'asc-1')).toBeNull();
  });

  it('derives titles from element anchor, text anchor, or artifact title', () => {
    const elemAnchor = makeQuote({
      kind: 'element',
      element_label: 'button: Save changes and continue',
      selector: '#save-btn',
      text: null
    });
    expect(deriveArtifactSideChatTitle(elemAnchor, 'Mockup', 20)).toBe('button: Save change…');
    expect(
      deriveArtifactSideChatTitle(makeQuote({ kind: 'text', text: 'Retry  with\nbackoff' }), 'Spec')
    ).toBe('Retry with backoff');
    expect(deriveArtifactSideChatTitle(null, 'Architecture Spec')).toBe('Architecture Spec');
    expect(deriveArtifactSideChatTitle(null, '')).toBe('Side chat');
  });

  it('formats quote chip labels cleanly for element and text quotes', () => {
    const elem = makeQuote({
      kind: 'element',
      element_label: 'button: Save',
      selector: 'button.save',
      text: null
    });
    expect(formatQuoteChipLabel(elem)).toBe('Inspect · button: Save');
    expect(
      formatQuoteChipLabel(makeQuote({ kind: 'text', text: 'highlighted text passage' }))
    ).toBe('“highlighted text passage”');
    expect(
      formatQuoteChipLabel(makeQuote({ kind: 'text', text: 'a very long highlighted text passage' }), 20)
    ).toBe('“a very long highl…”');
  });

  it('dedupes quotes with matching kind, selector, and normalized text', () => {
    const first = makeQuote({ id: 'q1', kind: 'text', text: 'Retry  logic', selector: null });
    const dup = makeQuote({ id: 'q2', kind: 'text', text: 'Retry logic', selector: null });
    const elem1 = makeQuote({
      id: 'q3',
      kind: 'element',
      selector: '#cta',
      element_label: 'button: Go',
      text: null
    });
    const elemDup = makeQuote({
      id: 'q4',
      kind: 'element',
      selector: '#cta',
      element_label: 'button: Go',
      text: null
    });
    const elemOther = makeQuote({
      id: 'q5',
      kind: 'element',
      selector: '#cancel',
      element_label: 'button: Cancel',
      text: null
    });
    const result = dedupeSideChatQuotes([first, elem1], [dup, elemDup, elemOther]);
    expect(result.map((q) => q.id)).toEqual(['q1', 'q3', 'q5']);
  });

  it('returns tailored starter prompts per artifact kind', () => {
    expect(starterPromptsForArtifactKind('design')).toEqual([
      'Critique the layout & hierarchy',
      'Refine this element live'
    ]);
    expect(starterPromptsForArtifactKind('mockup')).toEqual([
      'Critique the layout & hierarchy',
      'Refine this element live'
    ]);
    expect(starterPromptsForArtifactKind('image')).toEqual([
      'Spot visual or alignment issues',
      'Suggest what to improve'
    ]);
    expect(starterPromptsForArtifactKind('video')).toEqual([
      'Summarize what to verify here',
      'Suggest next steps for the thread'
    ]);
    expect(starterPromptsForArtifactKind('spec')).toEqual([
      'Explain the trade-offs here',
      'Refine this section live'
    ]);
    expect(starterPromptsForArtifactKind('url')).toEqual([
      'Explain this artifact',
      'Suggest what to improve'
    ]);
  });
});
