import {
  ExternalLink,
  FileCode2,
  FileText,
  Film,
  GitCompare,
  Image as ImageIcon,
  LayoutTemplate,
  ListChecks,
  Network,
  Terminal
} from 'lucide-svelte';
import { isShellScriptArtifact } from '../../orchestratorShellScript';
import { isVideoArtifact } from '../../orchestratorVideo';
import type { OrchArtifact, OrchArtifactKind } from '../../types';
import type { BadgeTone } from '../ui/types';

export function artifactKindTone(kind: OrchArtifactKind): BadgeTone {
  switch (kind) {
    case 'design':
    case 'mockup':
    case 'mermaid':
      return 'accent';
    case 'image':
    case 'video':
    case 'script':
      return 'success';
    case 'diff':
    case 'review_guide':
      return 'warning';
    case 'spec':
    case 'url':
      return 'neutral';
    default:
      return 'muted';
  }
}

export function artifactKindLabel(kind: OrchArtifactKind): string {
  switch (kind) {
    case 'spec':
      return 'Spec';
    case 'design':
      return 'Design canvas';
    case 'mockup':
      return 'Visual mockup';
    case 'mermaid':
      return 'Diagram';
    case 'script':
      return 'Script';
    case 'image':
      return 'Screenshot';
    case 'video':
      return 'Video';
    case 'diff':
      return 'Diff';
    case 'review_guide':
      return 'Review guide';
    case 'url':
      return 'Link';
    default:
      return 'Doc';
  }
}

export function artifactKindIcon(kind: OrchArtifactKind) {
  switch (kind) {
    case 'spec':
      return FileCode2;
    case 'design':
    case 'mockup':
      return LayoutTemplate;
    case 'mermaid':
      return Network;
    case 'script':
      return Terminal;
    case 'image':
      return ImageIcon;
    case 'video':
      return Film;
    case 'diff':
      return GitCompare;
    case 'review_guide':
      return ListChecks;
    case 'url':
      return ExternalLink;
    default:
      return FileText;
  }
}

/** Returns a Terminal icon for runnable shell script artifacts, falling back to kind icon. */
export function artifactDisplayIcon(
  artifact: Pick<OrchArtifact, 'kind' | 'title' | 'path' | 'content'>
) {
  if (isShellScriptArtifact(artifact)) {
    return Terminal;
  }
  if (isVideoArtifact(artifact)) {
    return Film;
  }
  return artifactKindIcon(artifact.kind);
}

/** Artifact URLs come from agents unvalidated; only http(s) may become an external link. */
export function safeHttpUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  try {
    const url = new URL(raw.trim());
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : null;
  } catch {
    return null;
  }
}

export function mermaidFence(content: string): string {
  const longestRun = Math.max(2, ...(content.match(/`+/g) ?? []).map((run) => run.length));
  const fence = '`'.repeat(longestRun + 1);
  return `${fence}mermaid\n${content}\n${fence}`;
}
