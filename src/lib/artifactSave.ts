import { COPY_FEEDBACK_MS } from './clipboard';
import type { OrchArtifact, OrchArtifactKind } from './types';

type SavableArtifact = Pick<OrchArtifact, 'kind' | 'title' | 'path' | 'content'>;

export type ArtifactSaveSource = 'data' | 'content' | 'file' | 'link';

const MEDIA_EXTENSIONS = new Set([
  'png', 'jpg', 'jpeg', 'gif', 'webp', 'mp4', 'm4v', 'mov', 'webm', 'mkv', 'ogv',
  'mp3', 'wav', 'm4a', 'pdf', 'zip'
]);

const TEXT_EXTENSIONS = new Set([
  'md', 'markdown', 'mdx', 'txt', 'html', 'htm', 'mmd', 'sh', 'bash', 'zsh', 'json', 'yaml',
  'yml', 'toml', 'csv', 'tsv', 'diff', 'patch', 'svg', 'xml', 'py', 'rs', 'ts', 'js', 'css',
  'sql', 'log'
]);

/** Types that open in a viewer rather than executing, so agent-authored files are safe to hand to the OS. */
const OPENABLE_EXTENSIONS = new Set([
  'png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'pdf', 'mp4', 'm4v', 'mov', 'webm', 'mp3', 'wav',
  'm4a', 'md', 'txt', 'html', 'htm', 'json', 'csv'
]);

const KIND_EXTENSIONS: Record<OrchArtifactKind, string> = {
  spec: 'md',
  doc: 'md',
  design: 'html',
  review_guide: 'md',
  mockup: 'html',
  mermaid: 'mmd',
  script: 'sh',
  diff: 'diff',
  url: 'txt',
  image: 'png',
  video: 'mp4'
};

const DATA_URL_EXTENSIONS: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/webp': 'webp',
  'image/svg+xml': 'svg',
  'video/mp4': 'mp4',
  'video/webm': 'webm',
  'video/quicktime': 'mov'
};

const MAX_SLUG_CHARS = 80;

export function normalizeLocalFilePath(path: string | null | undefined): string | null {
  const trimmed = path?.trim() ?? '';
  if (!trimmed) return null;
  if (/^file:\/\//i.test(trimmed)) {
    const rest = trimmed.slice('file://'.length);
    const stripped = rest.startsWith('localhost/') ? rest.slice('localhost'.length) : rest;
    if (!stripped.startsWith('/')) return null;
    try {
      return decodeURIComponent(stripped);
    } catch {
      return stripped;
    }
  }
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed)) return null;
  return trimmed;
}

export function isLocalFilePath(path: string | null | undefined): boolean {
  return normalizeLocalFilePath(path) !== null;
}

function basename(path: string): string {
  const resolved = normalizeLocalFilePath(path) ?? path.trim();
  return resolved.split(/[\\/]/).filter(Boolean).pop() ?? '';
}

export function fileExtension(path: string | null | undefined): string {
  const match = /[^.]\.([a-z0-9]+)$/i.exec(basename(path ?? ''));
  return match ? match[1].toLowerCase() : '';
}

export function slugifyTitle(title: string): string {
  const slug = title
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .slice(0, MAX_SLUG_CHARS)
    .replace(/^-+|-+$/g, '');
  return slug || 'artifact';
}

/** Must match the precedence of `api_artifact_download` in the backend. `null` means nothing to save. */
export function artifactSaveSource(artifact: SavableArtifact): ArtifactSaveSource | null {
  const content = artifact.content?.trim() ?? '';
  const path = artifact.path?.trim() ?? '';
  const localMedia = isLocalFilePath(path) && MEDIA_EXTENSIONS.has(fileExtension(path));
  if (artifact.kind === 'url') {
    if (localMedia) return 'file';
    return path || content ? 'link' : null;
  }
  if (artifact.kind === 'image' || artifact.kind === 'video') {
    if (content.startsWith('data:')) return 'data';
    if (/^https?:\/\//.test(content)) return null;
    return path ? 'file' : null;
  }
  if (content && !localMedia) return 'content';
  return path ? 'file' : null;
}

export function artifactSaveFilename(artifact: SavableArtifact): string {
  const source = artifactSaveSource(artifact);
  const path = artifact.path ?? '';
  if (source === 'file') return basename(path);
  if (source === 'content' && TEXT_EXTENSIONS.has(fileExtension(path))) return basename(path);

  const titleExtension = fileExtension(artifact.title);
  const namedByTitle = TEXT_EXTENSIONS.has(titleExtension) || MEDIA_EXTENSIONS.has(titleExtension);
  const stem = slugifyTitle(
    namedByTitle ? artifact.title.slice(0, -(titleExtension.length + 1)) : artifact.title
  );

  if (source === 'data') {
    const mime = /^\s*data:([^;,]+)/.exec(artifact.content ?? '')?.[1] ?? '';
    return `${stem}.${DATA_URL_EXTENSIONS[mime] ?? KIND_EXTENSIONS[artifact.kind]}`;
  }
  const keepTitleExtension = source === 'content' && TEXT_EXTENSIONS.has(titleExtension);
  return `${stem}.${keepTitleExtension ? titleExtension : KIND_EXTENSIONS[artifact.kind]}`;
}

/** The clipboard bridge decodes only PNG and JPEG. */
export function canCopyArtifactImage(artifact: SavableArtifact): boolean {
  return (
    artifactSaveSource(artifact) !== null &&
    ['png', 'jpg', 'jpeg'].includes(fileExtension(artifactSaveFilename(artifact)))
  );
}

export function canOpenArtifactFile(path: string): boolean {
  return OPENABLE_EXTENSIONS.has(fileExtension(path));
}

export type SaveOutcome = { status: 'saved'; path: string | null } | { status: 'canceled' };

export async function saveArtifact(artifact: SavableArtifact, url: string): Promise<SaveOutcome> {
  const filename = artifactSaveFilename(artifact);
  const save = window.rogerDesktop?.saveAttachment;
  if (save) {
    const res = await save({ url, filename });
    if (res.saved) return { status: 'saved', path: res.path ?? null };
    if (res.canceled) return { status: 'canceled' };
    throw new Error(res.error || 'Save failed');
  }

  // Browser dev: the backend is cross-origin, where `download` is ignored unless the href is a blob.
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Save failed (HTTP ${response.status})`);
  const href = URL.createObjectURL(await response.blob());
  const link = document.createElement('a');
  link.href = href;
  link.download = filename;
  link.click();
  URL.revokeObjectURL(href);
  return { status: 'saved', path: null };
}

export type ActionState =
  | { status: 'idle' }
  | { status: 'busy' }
  | { status: 'done' }
  | { status: 'failed'; message: string };

/** Button feedback for an async action: `run` resolving `false` means the user backed out. */
export function createActionFeedback(onState: (state: ActionState) => void) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let busy = false;
  let disposed = false;

  return {
    async run(action: () => Promise<boolean>) {
      if (busy) return;
      busy = true;
      clearTimeout(timer);
      onState({ status: 'busy' });
      let state: ActionState;
      try {
        state = { status: (await action()) ? 'done' : 'idle' };
      } catch (err) {
        state = { status: 'failed', message: err instanceof Error ? err.message : String(err) };
      }
      busy = false;
      if (disposed) return;
      onState(state);
      if (state.status !== 'idle') {
        timer = setTimeout(() => onState({ status: 'idle' }), COPY_FEEDBACK_MS);
      }
    },
    dispose() {
      disposed = true;
      clearTimeout(timer);
    }
  };
}
