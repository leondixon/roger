import { normalizePlanHeading } from './orchestratorPlanCard';
import type { PlanDiffSection, PlanDiffSectionStatus } from './orchestratorPlanDiff';

export interface PlanDisplaySection {
  id: string;
  slug: string;
  heading: string;
  previousHeading: string | null;
  status: PlanDiffSectionStatus;
  rawBody: string;
  previousRawBody: string | null;
  childSectionIds: string[];
  childHeadings: string[];
}

function appendMarkdownBlock(existing: string, heading: string, body: string): string {
  const trimmedBody = body.trim();
  const block = trimmedBody ? `### ${heading}\n\n${trimmedBody}` : `### ${heading}`;
  const trimmedExisting = existing.trim();
  return trimmedExisting ? `${trimmedExisting}\n\n${block}` : block;
}

function combineStatuses(
  parentStatus: PlanDiffSectionStatus,
  childStatus: PlanDiffSectionStatus
): PlanDiffSectionStatus {
  if (parentStatus === 'unchanged' && childStatus !== 'unchanged') return 'updated';
  if (parentStatus === 'removed' && childStatus !== 'removed') return 'updated';
  if (parentStatus === 'added' && childStatus !== 'added') return 'updated';
  return parentStatus;
}

export function groupPlanDisplaySections(
  sections: readonly PlanDiffSection[]
): PlanDisplaySection[] {
  if (sections.length === 0) return [];
  const hasTopLevel = sections.some((sec) => sec.level <= 2);
  const out: PlanDisplaySection[] = [];
  let currentParent: PlanDisplaySection | null = null;

  for (const sec of sections) {
    if (hasTopLevel && sec.level >= 3 && currentParent !== null) {
      currentParent.childSectionIds.push(sec.id);
      if (sec.heading && !currentParent.childHeadings.includes(sec.heading)) {
        currentParent.childHeadings.push(sec.heading);
      }
      if (
        sec.previousHeading &&
        sec.previousHeading !== sec.heading &&
        !currentParent.childHeadings.includes(sec.previousHeading)
      ) {
        currentParent.childHeadings.push(sec.previousHeading);
      }
      if (sec.status !== 'removed') {
        currentParent.rawBody = appendMarkdownBlock(currentParent.rawBody, sec.heading, sec.rawBody);
      }
      if (sec.status !== 'added' && (sec.previousHeading || sec.heading || sec.previousRawBody)) {
        currentParent.previousRawBody = appendMarkdownBlock(
          currentParent.previousRawBody ?? '',
          sec.previousHeading ?? sec.heading,
          sec.previousRawBody ?? ''
        );
      }
      currentParent.status = combineStatuses(currentParent.status, sec.status);
      continue;
    }

    const display: PlanDisplaySection = {
      id: sec.id,
      slug: sec.slug,
      heading: sec.heading,
      previousHeading: sec.previousHeading,
      status: sec.status,
      rawBody: sec.rawBody,
      previousRawBody: sec.previousRawBody,
      childSectionIds: [],
      childHeadings: []
    };
    out.push(display);
    currentParent = hasTopLevel && sec.level <= 2 ? display : null;
  }

  return out;
}

export function findDisplaySectionById(
  sections: readonly PlanDisplaySection[],
  targetId: string | null | undefined
): PlanDisplaySection | null {
  if (!targetId) return null;
  return (
    sections.find((sec) => sec.id === targetId || sec.childSectionIds.includes(targetId)) ?? null
  );
}

export function findDisplaySectionByHeading(
  sections: readonly PlanDisplaySection[],
  heading: string | null | undefined
): PlanDisplaySection | null {
  if (!heading || !heading.trim()) return null;
  for (const sec of sections) {
    if (
      sec.heading === heading ||
      sec.previousHeading === heading ||
      sec.childHeadings.includes(heading)
    ) {
      return sec;
    }
  }
  const normalized = normalizePlanHeading(heading);
  if (!normalized) return null;
  for (const sec of sections) {
    if (normalizePlanHeading(sec.heading) === normalized) return sec;
    if (sec.previousHeading && normalizePlanHeading(sec.previousHeading) === normalized) {
      return sec;
    }
    if (sec.childHeadings.some((child) => normalizePlanHeading(child) === normalized)) {
      return sec;
    }
  }
  return null;
}

export function pickDefaultPlanSectionId(
  sections: readonly PlanDisplaySection[],
  options: { hasPreviousVersion: boolean }
): string | null {
  if (sections.length === 0) return null;
  if (options.hasPreviousVersion) {
    return sections.find((sec) => sec.status !== 'unchanged')?.id ?? sections[0].id;
  }
  return sections[0].id;
}
