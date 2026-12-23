import { fileExtension, isLocalFilePath } from './artifactSave';
import type { OrchArtifact } from './types';

const VIDEO_EXTENSIONS = new Set(['mp4', 'm4v', 'mov', 'webm', 'mkv', 'ogv']);

type VideoCandidate = Pick<OrchArtifact, 'kind' | 'path' | 'content'>;

function isVideoDataUrl(content: string | null): boolean {
  return content?.trimStart().startsWith('data:video/') ?? false;
}

export function isLocalVideoPath(path: string | null | undefined): boolean {
  if (!isLocalFilePath(path)) return false;
  return VIDEO_EXTENSIONS.has(fileExtension(path));
}

/** Decided by the file, not the kind: agents publish recordings as `doc` or `image` too. */
export function isVideoArtifact(artifact: VideoCandidate): boolean {
  return isVideoDataUrl(artifact.content) || isLocalVideoPath(artifact.path);
}

/** `null` when the video is a file the backend has to stream. */
export function inlineVideoSrc(artifact: VideoCandidate): string | null {
  return isVideoDataUrl(artifact.content) ? artifact.content!.trim() : null;
}
