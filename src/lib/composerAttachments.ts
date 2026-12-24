import type { AttachedContextItem, Attachment } from './types';

export interface ComposerAttachment {
  key: string;
  name: string;
  isImage: boolean;
  previewUrl?: string;
  uploading: boolean;
  attachment: Attachment | null;
  error?: string;
  upload?: () => Promise<Attachment>;
}

/** The input a new request to Roger is typed in. */
export const LAUNCHER_DRAFT_KEY = '__orch_launcher__';

/** An already uploaded file, put back in an input. */
export function toComposerAttachment(attachment: Attachment): ComposerAttachment {
  return {
    key: `att-${attachment.id}`,
    name: attachment.original_name || attachment.filename,
    isImage: attachment.is_image,
    uploading: false,
    attachment
  };
}

export function planNoteDraftKey(decisionId: string): string {
  return `orch-dec:${decisionId}`;
}

export function planQuestionDraftKey(decisionId: string, questionId: string): string {
  return `orch-dec:${decisionId}:${questionId}`;
}

export function readyAttachments(items: readonly ComposerAttachment[]): Attachment[] {
  return items.map((item) => item.attachment).filter((a): a is Attachment => a !== null);
}

export function formatFilesLine(attachments: readonly Attachment[]): string {
  if (attachments.length === 0) return '';
  // why: pasted images share a name, so only the stored name tells them apart.
  return `Files: ${attachments.map((a) => `${a.original_name} (${a.filename})`).join(', ')}`;
}

export type ContextAttachResult = {
  byChat: Record<string, AttachedContextItem[]>;
  status: 'added' | 'updated' | 'duplicate';
};

export function getChatContextItems(
  byChat: Record<string, AttachedContextItem[]>,
  key: string
): AttachedContextItem[] {
  return byChat[key] ?? [];
}

export function attachChatContextItem(
  byChat: Record<string, AttachedContextItem[]>,
  key: string,
  item: AttachedContextItem
): ContextAttachResult {
  const current = byChat[key] ?? [];
  const existingIdx = current.findIndex(
    (c) => c.id === item.id || (c.kind === item.kind && c.ref_id === item.ref_id)
  );
  if (existingIdx >= 0) {
    if (item.kind === 'diff') {
      const next = [
        ...current.slice(0, existingIdx),
        item,
        ...current.slice(existingIdx + 1)
      ];
      return { byChat: { ...byChat, [key]: next }, status: 'updated' };
    }
    return { byChat, status: 'duplicate' };
  }
  return { byChat: { ...byChat, [key]: [...current, item] }, status: 'added' };
}

export function upsertChatContextItem(
  byChat: Record<string, AttachedContextItem[]>,
  key: string,
  item: AttachedContextItem,
  match?: (existing: AttachedContextItem) => boolean
): Record<string, AttachedContextItem[]> {
  const current = byChat[key] ?? [];
  const predicate = match ?? ((c: AttachedContextItem) => c.id === item.id);
  return {
    ...byChat,
    [key]: [...current.filter((c) => !predicate(c)), item]
  };
}

export function removeChatContextItem(
  byChat: Record<string, AttachedContextItem[]>,
  key: string,
  id: string
): Record<string, AttachedContextItem[]> {
  const current = byChat[key];
  if (!current || current.length === 0) return byChat;
  const next = current.filter((c) => c.id !== id);
  if (next.length === current.length) return byChat;
  if (next.length === 0) {
    const copy = { ...byChat };
    delete copy[key];
    return copy;
  }
  return { ...byChat, [key]: next };
}

export function clearChatContextItems(
  byChat: Record<string, AttachedContextItem[]>,
  key: string
): Record<string, AttachedContextItem[]> {
  if (!(key in byChat)) return byChat;
  const copy = { ...byChat };
  delete copy[key];
  return copy;
}

export function restoreChatContextItems(
  byChat: Record<string, AttachedContextItem[]>,
  key: string,
  items: AttachedContextItem[]
): Record<string, AttachedContextItem[]> {
  if (items.length === 0) return byChat;
  const merged = [...(byChat[key] ?? [])];
  for (const item of items) {
    const exists = merged.some(
      (c) => c.id === item.id || (c.kind === item.kind && c.ref_id === item.ref_id)
    );
    if (!exists) merged.push(item);
  }
  return { ...byChat, [key]: merged };
}

export function getChatAttachments(
  byChat: Record<string, ComposerAttachment[]>,
  key: string
): ComposerAttachment[] {
  return byChat[key] ?? [];
}

export function addChatAttachments(
  byChat: Record<string, ComposerAttachment[]>,
  key: string,
  items: ComposerAttachment[]
): Record<string, ComposerAttachment[]> {
  if (items.length === 0) return byChat;
  const current = byChat[key] ?? [];
  return { ...byChat, [key]: [...current, ...items] };
}

export function updateChatAttachment(
  byChat: Record<string, ComposerAttachment[]>,
  key: string,
  attachmentKey: string,
  updater: (item: ComposerAttachment) => ComposerAttachment
): Record<string, ComposerAttachment[]> {
  const current = byChat[key];
  if (!current || !current.some((item) => item.key === attachmentKey)) return byChat;
  return {
    ...byChat,
    [key]: current.map((item) => (item.key === attachmentKey ? updater(item) : item))
  };
}

// why: a file can move to the next plan version while it is still uploading.
export function findChatAttachmentKey(
  byChat: Record<string, ComposerAttachment[]>,
  attachmentKey: string
): string | null {
  return (
    Object.keys(byChat).find((key) => byChat[key].some((item) => item.key === attachmentKey)) ?? null
  );
}

export function moveChatAttachments(
  byChat: Record<string, ComposerAttachment[]>,
  from: string,
  to: string
): Record<string, ComposerAttachment[]> {
  const { byChat: rest, removed } = removeChatAttachments(byChat, from);
  return addChatAttachments(rest, to, removed);
}

export function removeChatAttachments(
  byChat: Record<string, ComposerAttachment[]>,
  key: string,
  keys?: Set<string>
): { byChat: Record<string, ComposerAttachment[]>; removed: ComposerAttachment[] } {
  const current = byChat[key];
  if (!current || current.length === 0) return { byChat, removed: [] };

  if (!keys) {
    const copy = { ...byChat };
    delete copy[key];
    return { byChat: copy, removed: current };
  }

  const removed: ComposerAttachment[] = [];
  const kept: ComposerAttachment[] = [];
  for (const item of current) {
    if (keys.has(item.key)) removed.push(item);
    else kept.push(item);
  }
  if (removed.length === 0) return { byChat, removed: [] };
  if (kept.length === 0) {
    const copy = { ...byChat };
    delete copy[key];
    return { byChat: copy, removed };
  }
  return { byChat: { ...byChat, [key]: kept }, removed };
}
