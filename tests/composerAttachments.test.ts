import { describe, expect, test } from 'bun:test';
import {
  addChatAttachments,
  attachChatContextItem,
  clearChatContextItems,
  findChatAttachmentKey,
  formatFilesLine,
  getChatAttachments,
  getChatContextItems,
  LAUNCHER_DRAFT_KEY,
  moveChatAttachments,
  readyAttachments,
  removeChatAttachments,
  restoreChatContextItems,
  toComposerAttachment,
  updateChatAttachment,
  upsertChatContextItem,
  type ComposerAttachment
} from '../src/lib/composerAttachments';
import type { AttachedContextItem, Attachment } from '../src/lib/types';

function makeContextItem(overrides: Partial<AttachedContextItem> = {}): AttachedContextItem {
  return {
    id: overrides.id ?? 'linear:ENG-101',
    kind: overrides.kind ?? 'linear',
    ref_id: overrides.ref_id ?? 'ENG-101',
    title: overrides.title ?? 'ENG-101 Fix leak',
    subtitle: overrides.subtitle ?? 'In Progress',
    url: overrides.url ?? null,
    snippet: overrides.snippet ?? 'Details'
  };
}

function makePendingAttachment(overrides: Partial<ComposerAttachment> = {}): ComposerAttachment {
  return {
    key: overrides.key ?? 'att-1',
    name: overrides.name ?? 'screenshot.png',
    isImage: overrides.isImage ?? true,
    previewUrl: overrides.previewUrl ?? 'blob:preview-1',
    uploading: overrides.uploading ?? true,
    attachment: overrides.attachment ?? null
  };
}

describe('per-chat composer context items', () => {
  test('isolates attached context items between chats and the launcher', () => {
    const issueA = makeContextItem({ id: 'linear:ENG-101', ref_id: 'ENG-101' });
    const issueB = makeContextItem({ id: 'linear:ENG-202', ref_id: 'ENG-202' });

    let byChat: Record<string, AttachedContextItem[]> = {};
    const resA = attachChatContextItem(byChat, 'chat-a', issueA);
    expect(resA.status).toBe('added');
    byChat = resA.byChat;

    // The launcher and Chat B must not see Chat A's context.
    expect(getChatContextItems(byChat, LAUNCHER_DRAFT_KEY)).toEqual([]);
    expect(getChatContextItems(byChat, 'chat-b')).toEqual([]);
    expect(getChatContextItems(byChat, 'chat-a')).toEqual([issueA]);

    // Attaching the same issue to Chat B is allowed independently of Chat A.
    const resB = attachChatContextItem(byChat, 'chat-b', issueA);
    expect(resB.status).toBe('added');
    byChat = resB.byChat;

    // Duplicate attach within the same chat is ignored.
    const dupA = attachChatContextItem(byChat, 'chat-a', issueA);
    expect(dupA.status).toBe('duplicate');

    // Attaching in the launcher and then clearing it leaves Chat A and Chat B untouched.
    byChat = attachChatContextItem(byChat, LAUNCHER_DRAFT_KEY, issueB).byChat;
    expect(getChatContextItems(byChat, LAUNCHER_DRAFT_KEY)).toEqual([issueB]);
    byChat = clearChatContextItems(byChat, LAUNCHER_DRAFT_KEY);
    expect(getChatContextItems(byChat, LAUNCHER_DRAFT_KEY)).toEqual([]);
    expect(getChatContextItems(byChat, 'chat-a')).toEqual([issueA]);
    expect(getChatContextItems(byChat, 'chat-b')).toEqual([issueA]);
  });

  test('replaces diff context items in place only for the target chat', () => {
    const diffV1 = makeContextItem({
      id: 'diff:main',
      kind: 'diff',
      ref_id: 'main',
      title: 'Git diff (v1)'
    });
    const diffV2 = makeContextItem({
      id: 'diff:main',
      kind: 'diff',
      ref_id: 'main',
      title: 'Git diff (v2)'
    });

    let byChat: Record<string, AttachedContextItem[]> = {};
    byChat = attachChatContextItem(byChat, 'chat-a', diffV1).byChat;
    byChat = attachChatContextItem(byChat, 'chat-b', diffV1).byChat;

    const updated = attachChatContextItem(byChat, 'chat-a', diffV2);
    expect(updated.status).toBe('updated');
    expect(getChatContextItems(updated.byChat, 'chat-a')[0].title).toBe('Git diff (v2)');
    expect(getChatContextItems(updated.byChat, 'chat-b')[0].title).toBe('Git diff (v1)');
  });

  test('upserts and restores context items within the specified chat only', () => {
    const first = makeContextItem({ id: 'side_chat:sc-1', kind: 'side_chat', ref_id: 'sc-1', title: 'v1' });
    const second = makeContextItem({ id: 'side_chat:sc-1', kind: 'side_chat', ref_id: 'sc-1', title: 'v2' });
    const extra = makeContextItem({ id: 'slack:C1', kind: 'slack', ref_id: 'C1' });

    let byChat: Record<string, AttachedContextItem[]> = {};
    byChat = upsertChatContextItem(byChat, 'chat-a', first);
    byChat = upsertChatContextItem(byChat, 'chat-a', second);
    expect(getChatContextItems(byChat, 'chat-a')).toEqual([second]);
    expect(getChatContextItems(byChat, LAUNCHER_DRAFT_KEY)).toEqual([]);

    byChat = restoreChatContextItems(byChat, 'chat-a', [second, extra]);
    expect(getChatContextItems(byChat, 'chat-a')).toEqual([second, extra]);
  });
});

describe('per-chat composer file attachments', () => {
  test('isolates pending uploads per chat and updates uploads in their originating chat', () => {
    const attA = makePendingAttachment({ key: 'att-a', name: 'a.png', previewUrl: 'blob:a' });
    const attB = makePendingAttachment({ key: 'att-b', name: 'b.txt', isImage: false, previewUrl: undefined });
    const uploaded: Attachment = {
      id: 'srv-1',
      filename: 'srv-a.png',
      original_name: 'a.png',
      mime: 'image/png',
      size: 1024,
      url: '/attachments/srv-a.png',
      is_image: true,
      created_at: '2026-12-16T00:00:00Z'
    };

    let byChat: Record<string, ComposerAttachment[]> = {};
    byChat = addChatAttachments(byChat, 'chat-a', [attA]);
    byChat = addChatAttachments(byChat, 'chat-b', [attB]);

    expect(getChatAttachments(byChat, 'chat-a')).toHaveLength(1);
    expect(getChatAttachments(byChat, 'chat-b')).toHaveLength(1);
    expect(getChatAttachments(byChat, LAUNCHER_DRAFT_KEY)).toEqual([]);

    // Upload finishing for chat-a updates only chat-a.
    byChat = updateChatAttachment(byChat, 'chat-a', 'att-a', (item) => ({
      ...item,
      uploading: false,
      attachment: uploaded
    }));
    expect(getChatAttachments(byChat, 'chat-a')[0].uploading).toBe(false);
    expect(getChatAttachments(byChat, 'chat-a')[0].attachment).toEqual(uploaded);
    expect(getChatAttachments(byChat, 'chat-b')[0].uploading).toBe(true);

    // Clearing the launcher does not remove existing chats' attachments.
    const clearedNew = removeChatAttachments(byChat, LAUNCHER_DRAFT_KEY);
    expect(clearedNew.removed).toEqual([]);
    expect(getChatAttachments(clearedNew.byChat, 'chat-a')).toHaveLength(1);

    // Removing a specific sent key returns it for URL cleanup and deletes empty chat buckets.
    const removed = removeChatAttachments(byChat, 'chat-a', new Set(['att-a']));
    expect(removed.removed).toHaveLength(1);
    expect(removed.removed[0].previewUrl).toBe('blob:a');
    expect(getChatAttachments(removed.byChat, 'chat-a')).toEqual([]);
    expect(getChatAttachments(removed.byChat, 'chat-b')).toEqual([attB]);
  });

  test('an uploaded file can go back in the launcher ready to send', () => {
    const uploaded: Attachment = {
      id: 'srv-1',
      filename: 'srv-a.png',
      original_name: 'a.png',
      mime: 'image/png',
      size: 1024,
      url: '/attachments/srv-a.png',
      is_image: true,
      created_at: '2026-12-16T00:00:00Z'
    };
    const restored = toComposerAttachment(uploaded);
    expect(restored).toMatchObject({ name: 'a.png', isImage: true, uploading: false, attachment: uploaded });
    expect(toComposerAttachment({ ...uploaded, id: 'srv-2' }).key).not.toBe(restored.key);
  });
});

describe('files moving between inputs', () => {
  const uploaded = {
    id: 'a1',
    filename: 'att-a1.png',
    original_name: 'pasted-image.png'
  } as Attachment;

  test('a file still uploading is found in the input it moved to', () => {
    const start = { old: [makePendingAttachment({ key: 'k1' })], next: [makePendingAttachment({ key: 'k2' })] };
    const moved = moveChatAttachments(start, 'old', 'next');

    expect(moved.old).toBeUndefined();
    expect(moved.next.map((item) => item.key)).toEqual(['k2', 'k1']);
    expect(findChatAttachmentKey(moved, 'k1')).toBe('next');
    expect(findChatAttachmentKey(moved, 'removed')).toBeNull();
  });

  test('moving from an empty input changes nothing', () => {
    const start = { next: [makePendingAttachment()] };
    expect(moveChatAttachments(start, 'old', 'next')).toBe(start);
  });

  test('only uploaded files are ready, and same-named files stay distinguishable', () => {
    const ready = readyAttachments([
      makePendingAttachment(),
      makePendingAttachment({ uploading: false, attachment: uploaded })
    ]);
    expect(ready).toEqual([uploaded]);
    expect(formatFilesLine([uploaded, { ...uploaded, filename: 'att-a2.png' }])).toBe(
      'Files: pasted-image.png (att-a1.png), pasted-image.png (att-a2.png)'
    );
    expect(formatFilesLine([])).toBe('');
  });
});
