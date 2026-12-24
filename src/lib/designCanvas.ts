import { formatFilesLine } from './composerAttachments';
import { detectLanguageFromPath } from './highlight';
import type { Attachment, OrchArtifact, OrchArtifactAnnotation, OrchArtifactKind } from './types';

export interface DesignVariant {
  id: string;
  label: string;
  description?: string;
  html?: string;
  css?: string;
}

export interface ParsedDesignContent {
  format: 'single_html' | 'template_variants' | 'json_bundle';
  variants: DesignVariant[];
}

export type DesignViewportPreset = 'desktop' | 'tablet' | 'mobile';

export const DESIGN_VIEWPORT_WIDTHS: Record<DesignViewportPreset, string> = {
  desktop: '100%',
  tablet: '768px',
  mobile: '390px'
};

export function isDesignArtifactKind(kind: OrchArtifactKind): boolean {
  return kind === 'design' || kind === 'mockup';
}

export function isEditableDocumentKind(kind: OrchArtifactKind): boolean {
  return kind === 'spec' || kind === 'doc' || kind === 'mermaid' || kind === 'script';
}

export function isVersionedArtifactKind(kind: OrchArtifactKind): boolean {
  return isDesignArtifactKind(kind) || isEditableDocumentKind(kind);
}

function slugifyVariantId(label: string, fallback: string): string {
  const slug = label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return slug || fallback;
}

function readAttr(attrs: string, name: string): string | null {
  const re = new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i');
  const match = attrs.match(re);
  if (!match) return null;
  return (match[1] ?? match[2] ?? match[3] ?? '').trim() || null;
}

/**
 * Parse a `design` or `mockup` artifact payload into selectable variants.
 * Supports:
 * - JSON variant bundles: `{ variants: [{ id?, label, description?, html?, css? }] }`
 * - Multi-variant HTML: `<template data-variant="Label" data-variant-id="id">...</template>`
 * - Standard single-file HTML mockups (returns empty variants list)
 */
export function parseDesignContent(raw: string | null | undefined): ParsedDesignContent {
  const text = (raw ?? '').trim();
  if (!text) {
    return { format: 'single_html', variants: [] };
  }

  if (text.startsWith('{')) {
    try {
      const parsed = JSON.parse(text) as { variants?: unknown };
      if (Array.isArray(parsed.variants) && parsed.variants.length > 0) {
        const variants: DesignVariant[] = [];
        parsed.variants.forEach((entry, idx) => {
          if (!entry || typeof entry !== 'object') return;
          const obj = entry as Record<string, unknown>;
          const label =
            typeof obj.label === 'string' && obj.label.trim()
              ? obj.label.trim()
              : `Variant ${idx + 1}`;
          const id =
            typeof obj.id === 'string' && obj.id.trim()
              ? obj.id.trim()
              : slugifyVariantId(label, `variant-${idx + 1}`);
          variants.push({
            id,
            label,
            description:
              typeof obj.description === 'string' && obj.description.trim()
                ? obj.description.trim()
                : undefined,
            html: typeof obj.html === 'string' ? obj.html : '',
            css: typeof obj.css === 'string' ? obj.css : undefined
          });
        });
        if (variants.length > 0) {
          return { format: 'json_bundle', variants };
        }
      }
    } catch {
      // Fall through to HTML parsing.
    }
  }

  const variants: DesignVariant[] = [];
  const tplRe = /<template\b([^>]*\bdata-variant\s*=[^>]*)>/gi;
  let match: RegExpExecArray | null;
  let idx = 0;
  const seenIds = new Set<string>();
  while ((match = tplRe.exec(text)) !== null) {
    const attrs = match[1] ?? '';
    const label = readAttr(attrs, 'data-variant') ?? `Variant ${idx + 1}`;
    let id = readAttr(attrs, 'data-variant-id') ?? slugifyVariantId(label, `variant-${idx + 1}`);
    if (seenIds.has(id)) {
      id = `${id}-${idx + 1}`;
    }
    seenIds.add(id);
    const description = readAttr(attrs, 'data-variant-description') ?? undefined;
    variants.push({ id, label, description });
    idx += 1;
  }

  if (variants.length > 0) {
    return { format: 'template_variants', variants };
  }

  return { format: 'single_html', variants: [] };
}

/** Detect syntax highlighting language for a `script` artifact. */
export function detectScriptLanguage(
  artifact: Pick<OrchArtifact, 'path' | 'title' | 'metadata' | 'content'>
): string {
  const metaLang = artifact.metadata?.language;
  if (typeof metaLang === 'string' && metaLang.trim()) {
    return metaLang.trim().toLowerCase();
  }
  const byPath = artifact.path ? detectLanguageFromPath(artifact.path) : null;
  if (byPath) return byPath;
  const byTitle = detectLanguageFromPath(artifact.title);
  if (byTitle) return byTitle;

  const firstLine = (artifact.content ?? '').split('\n', 1)[0]?.trim() ?? '';
  if (firstLine.startsWith('#!')) {
    if (/python/i.test(firstLine)) return 'python';
    if (/node|bun|deno/i.test(firstLine)) return 'javascript';
    return 'bash';
  }
  return 'bash';
}

export interface FormatAnnotationsPromptOptions {
  artifact: Pick<OrchArtifact, 'id' | 'kind' | 'title' | 'version' | 'edited_by_user'>;
  annotations: readonly OrchArtifactAnnotation[];
  includeUserEdits?: boolean;
  userEditSummary?: string | null;
}

export function collectAnnotationFiles(
  annotations: readonly OrchArtifactAnnotation[]
): Attachment[] {
  const files = annotations.flatMap((ann) => ann.attachments);
  return [...new Map(files.map((file) => [file.id, file])).values()];
}

/** Build a structured prompt sending pinned spatial/text annotations back to the owning thread. */
export function formatAnnotationsForThreadPrompt(
  opts: FormatAnnotationsPromptOptions
): string {
  const { artifact, annotations, includeUserEdits = false, userEditSummary = null } = opts;
  const version = artifact.version ?? 1;
  const lines: string[] = [
    `Feedback on ${artifact.kind} artifact **"${artifact.title}"** (\`${artifact.id}\`, v${version}):`,
    ''
  ];

  if (includeUserEdits && artifact.edited_by_user) {
    lines.push(
      userEditSummary?.trim()
        ? `- Note: I also saved direct edits (${userEditSummary.trim()}) to v${version}. Build on that saved version.`
        : `- Note: I saved direct edits to v${version}. Build on that saved version.`
    );
    lines.push('');
  }

  const byVariant = new Map<string, OrchArtifactAnnotation[]>();
  const textNotes: OrchArtifactAnnotation[] = [];

  for (const ann of annotations) {
    if (ann.kind === 'pin') {
      const key = ann.variant_id?.trim() || 'default';
      const bucket = byVariant.get(key) ?? [];
      bucket.push(ann);
      byVariant.set(key, bucket);
    } else {
      textNotes.push(ann);
    }
  }

  let ordinal = 1;
  for (const [variant, pins] of byVariant.entries()) {
    lines.push(`### Spatial pins (${variant === 'default' ? 'Main view' : variant})`);
    for (const pin of pins) {
      const targetBits: string[] = [];
      if (pin.element_label) targetBits.push(pin.element_label);
      if (pin.selector) targetBits.push(`\`${pin.selector}\``);
      if (typeof pin.x_pct === 'number' && typeof pin.y_pct === 'number') {
        targetBits.push(`(${Math.round(pin.x_pct)}%, ${Math.round(pin.y_pct)}%)`);
      }
      if (pin.viewport) targetBits.push(pin.viewport);
      const header = targetBits.length > 0 ? targetBits.join(' · ') : 'Canvas area';
      lines.push(`${ordinal}. **${header}** — ${pin.body.trim() || 'See attached files'}`);
      if (pin.attachments.length > 0) lines.push(`   ${formatFilesLine(pin.attachments)}`);
      ordinal += 1;
    }
    lines.push('');
  }

  if (textNotes.length > 0) {
    lines.push('### Inline document comments');
    for (const note of textNotes) {
      const locBits: string[] = [];
      if (note.heading) locBits.push(`§ ${note.heading}`);
      if (note.line_start !== null) {
        locBits.push(
          note.line_end && note.line_end !== note.line_start
            ? `L${note.line_start}-${note.line_end}`
            : `L${note.line_start}`
        );
      }
      const loc = locBits.length > 0 ? ` (${locBits.join(' · ')})` : '';
      lines.push(`${ordinal}.${loc} ${note.body.trim() || 'See attached files'}`);
      if (note.attachments.length > 0) lines.push(`   ${formatFilesLine(note.attachments)}`);
      if (note.quote?.trim()) {
        lines.push(`   > ${note.quote.trim().replace(/\n+/g, ' ')}`);
      }
      ordinal += 1;
    }
    lines.push('');
  }

  lines.push(
    `Please address these updates and publish the revised artifact in-place using \`task_publish_artifact\` with \`artifact_id: "${artifact.id}"\`.`
  );
  return lines.join('\n').trim();
}

function escapeHtmlAttr(input: string): string {
  return input
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

/**
 * Compile a JSON design variant bundle (`{ title?, css?, variants: [...] }`) into an HTML
 * document matching backend preview rendering so live edits apply without reloading the iframe.
 * Returns `null` when `raw` is not a valid JSON variant bundle.
 */
export function compileDesignBundleToHtml(raw: string | null | undefined): string | null {
  const text = (raw ?? '').trim();
  if (!text.startsWith('{')) return null;
  let parsed: { title?: unknown; css?: unknown; variants?: unknown };
  try {
    parsed = JSON.parse(text) as { title?: unknown; css?: unknown; variants?: unknown };
  } catch {
    return null;
  }
  if (!Array.isArray(parsed.variants) || parsed.variants.length === 0) return null;
  const title =
    typeof parsed.title === 'string' && parsed.title.trim() ? parsed.title.trim() : 'Design Prototype';
  const sharedCss = typeof parsed.css === 'string' ? parsed.css : '';
  const templates: string[] = [];
  for (let idx = 0; idx < parsed.variants.length; idx++) {
    const entry = parsed.variants[idx];
    if (!entry || typeof entry !== 'object') return null;
    const obj = entry as Record<string, unknown>;
    const label =
      typeof obj.label === 'string' && obj.label.trim() ? obj.label.trim() : `Variant ${idx + 1}`;
    const vid =
      typeof obj.id === 'string' && obj.id.trim()
        ? obj.id.trim()
        : slugifyVariantId(label, `variant-${idx + 1}`);
    const vHtml = typeof obj.html === 'string' ? obj.html : '';
    const vCss = typeof obj.css === 'string' ? obj.css : '';
    templates.push(
      `<template data-variant="${escapeHtmlAttr(label)}" data-variant-id="${escapeHtmlAttr(vid)}">${vCss ? `<style>${vCss}</style>` : ''}${vHtml}</template>`
    );
  }
  return `<!DOCTYPE html><html lang="en"><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1.0"><title>${escapeHtmlAttr(title)}</title><style>:root{color-scheme:dark;font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif}body{margin:0;background:#101012;color:#eef0f2;min-height:100vh}${sharedCss}</style></head><body><div id="roger-variant-mount"></div>${templates.join('\n')}</body></html>`;
}

export function generateBridgeNonce(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID().replace(/[^a-zA-Z0-9]/g, '').slice(0, 24);
  }
  return `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 10)}`;
}
