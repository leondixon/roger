import type { WorkbenchStoryEntry, WorkbenchStoryModule } from './types';

declare global {
  interface ImportMeta {
    glob<T = unknown>(
      pattern: string,
      options?: { eager?: boolean }
    ): Record<string, () => Promise<T>>;
  }
}

const COMPONENTS_PREFIX = '../lib/components/';
const STORY_SUFFIX = '.workbench.svelte';

export function buildStoryEntries(
  globMap: Record<string, () => Promise<WorkbenchStoryModule>>
): WorkbenchStoryEntry[] {
  const entries: WorkbenchStoryEntry[] = [];

  for (const [path, load] of Object.entries(globMap)) {
    const normalized = path.replace(/\\/g, '/');
    const prefixIdx = normalized.indexOf(COMPONENTS_PREFIX);
    const withoutPrefix =
      prefixIdx >= 0
        ? normalized.slice(prefixIdx + COMPONENTS_PREFIX.length)
        : normalized.replace(/^(\.\/|\.\.\/)+/, '');
    const id = withoutPrefix.endsWith(STORY_SUFFIX)
      ? withoutPrefix.slice(0, -STORY_SUFFIX.length)
      : withoutPrefix.replace(/\.svelte$/, '');
    const segments = id.split('/').filter(Boolean);
    const name = segments[segments.length - 1] ?? id;
    const category = segments.length > 1 ? segments[0] : 'general';

    entries.push({
      id,
      path,
      slug: id.toLowerCase(),
      category,
      name,
      load
    });
  }

  return entries.sort((a, b) => {
    const catCmp = a.category.toLowerCase().localeCompare(b.category.toLowerCase());
    if (catCmp !== 0) return catCmp;
    return a.name.toLowerCase().localeCompare(b.name.toLowerCase());
  });
}

export function resolveStoryEntry(
  entries: readonly WorkbenchStoryEntry[],
  query: string | null | undefined
): WorkbenchStoryEntry | null {
  const raw = query?.trim();
  if (!raw || entries.length === 0) return null;
  const q = raw.toLowerCase();

  return (
    entries.find((e) => e.id.toLowerCase() === q) ??
    entries.find((e) => e.slug === q) ??
    entries.find((e) => e.name.toLowerCase() === q) ??
    entries.find((e) => e.slug.includes(q) || e.name.toLowerCase().includes(q)) ??
    null
  );
}

function loadDefaultGlob(): Record<string, () => Promise<WorkbenchStoryModule>> {
  try {
    return import.meta.glob<WorkbenchStoryModule>('../lib/components/**/*.workbench.svelte', {
      eager: false
    });
  } catch {
    return {};
  }
}

export const storyEntries: WorkbenchStoryEntry[] = buildStoryEntries(loadDefaultGlob());
