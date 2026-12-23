import { fileExtension } from './artifactSave';
import type { OrchArtifact } from './types';

const VIDEO_EXTENSIONS = new Set(['mp4', 'm4v', 'mov', 'webm', 'mkv', 'ogv']);

type VideoCandidate = Pick<OrchArtifact, 'kind' | 'path' | 'content'>;

function isVideoDataUrl(content: string | null): boolean {
  return content?.trimStart().startsWith('data:video/') ?? false;
}

/** Decided by the file, not the kind: agents publish recordings as `doc` or `image` too. */
export function isVideoArtifact(artifact: VideoCandidate): boolean {
  if (artifact.kind === 'url') return false;
  return isVideoDataUrl(artifact.content) || VIDEO_EXTENSIONS.has(fileExtension(artifact.path));
}

/** `null` when the video is a file the backend has to stream. */
export function inlineVideoSrc(artifact: VideoCandidate): string | null {
  return isVideoDataUrl(artifact.content) ? artifact.content!.trim() : null;
}
