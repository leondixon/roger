import { api } from './api';
import { store } from './stores/app.svelte';
import type { ComposerAttachment } from './composerAttachments';
import type { Attachment } from './types';

let orchAttSeq = 0;

function nextOrchAttachmentKey(): string {
  orchAttSeq += 1;
  return `orch-att-${Date.now()}-${orchAttSeq}`;
}

function finishPendingUpload(draftKey: string, key: string, uploaded: Attachment) {
  if (!store.hasPendingAttachment(draftKey, key)) {
    void api.deleteAttachment(uploaded.filename).catch(() => {});
    return;
  }
  store.updatePendingAttachment(draftKey, key, (item) => ({
    ...item,
    name: uploaded.original_name || item.name,
    isImage: uploaded.is_image,
    uploading: false,
    attachment: uploaded
  }));
}

function failPendingUpload(draftKey: string, key: string, message: string) {
  store.updatePendingAttachment(draftKey, key, (item) => ({
    ...item,
    uploading: false,
    error: message
  }));
  store.showToast(message, { variant: 'error', autoFix: false });
}

async function runUpload(
  draftKey: string,
  key: string,
  upload: () => Promise<Attachment>
) {
  try {
    finishPendingUpload(draftKey, key, await upload());
  } catch (e: unknown) {
    failPendingUpload(draftKey, key, e instanceof Error ? e.message : 'Upload failed');
  }
}

/** Queue and upload a list of browser/clipboard `File` objects under `draftKey`. */
export async function addOrchestratorFiles(
  draftKey: string,
  files: FileList | File[]
): Promise<void> {
  const list = Array.from(files);
  if (list.length === 0) return;

  const entries = list.map((file) => {
    const isImage = file.type.startsWith('image/');
    const key = nextOrchAttachmentKey();
    const previewUrl = isImage ? URL.createObjectURL(file) : undefined;
    return {
      item: {
        key,
        name: file.name || 'attachment',
        isImage,
        previewUrl,
        uploading: true,
        attachment: null,
        upload: () => store.uploadAttachmentRaw(file)
      } satisfies ComposerAttachment
    };
  });

  store.addPendingAttachments(
    draftKey,
    entries.map((e) => e.item)
  );

  await Promise.all(entries.map(({ item }) => runUpload(draftKey, item.key, item.upload)));
}

/** Retry a failed pending attachment upload under `draftKey`. */
export function retryOrchestratorAttachment(draftKey: string, key: string): void {
  const target = store.getPendingAttachments(draftKey).find((item) => item.key === key);
  if (!target?.upload || target.uploading) return;
  const upload = target.upload;
  store.updatePendingAttachment(draftKey, key, (item) => ({
    ...item,
    uploading: true,
    error: undefined
  }));
  void runUpload(draftKey, key, upload);
}

/**
 * Open Electron's native file picker (falling back to triggering a hidden `<input type="file">`)
 * and upload any selected files under `draftKey`.
 */
export async function pickOrchestratorFiles(
  draftKey: string,
  fallbackFileInput: HTMLInputElement | null
): Promise<void> {
  if (window.rogerDesktop?.pickFileRefs && window.rogerDesktop?.uploadPickedFile) {
    let refs;
    try {
      refs = await window.rogerDesktop.pickFileRefs();
    } catch (e: unknown) {
      store.showToast(e instanceof Error ? e.message : 'Failed to select files');
      return;
    }
    if (!refs || refs.length === 0) return;

    const entries = refs.map((ref) => ({
      item: {
        key: nextOrchAttachmentKey(),
        name: ref.name,
        isImage: ref.isImage,
        uploading: true,
        attachment: null,
        upload: () => window.rogerDesktop!.uploadPickedFile!(ref.token)
      } satisfies ComposerAttachment
    }));

    store.addPendingAttachments(
      draftKey,
      entries.map((e) => e.item)
    );
    await Promise.all(entries.map(({ item }) => runUpload(draftKey, item.key, item.upload)));
    return;
  }

  if (window.rogerDesktop?.pickFiles) {
    let picked;
    try {
      picked = await window.rogerDesktop.pickFiles();
    } catch (e: unknown) {
      store.showToast(e instanceof Error ? e.message : 'Upload failed');
      return;
    }
    if (!picked || picked.length === 0) return;

    const entries = picked.map((f) => ({
      item: {
        key: nextOrchAttachmentKey(),
        name: f.name,
        isImage: f.mime.startsWith('image/'),
        uploading: true,
        attachment: null,
        upload: () => store.uploadAttachment({ name: f.name, mime: f.mime, base64: f.base64 })
      } satisfies ComposerAttachment
    }));
    store.addPendingAttachments(
      draftKey,
      entries.map((e) => e.item)
    );
    await Promise.all(entries.map(({ item }) => runUpload(draftKey, item.key, item.upload)));
    return;
  }

  fallbackFileInput?.click();
}
