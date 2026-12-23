import type { Project } from './types';

const TARGET_PROJECT_LINE = /^\[Target project: [^\n]*\(project_id: [^\n)]*\)\](?:\n\n)?/;

/** Tells Roger which project the launcher had selected. */
export function withTargetProject(
  text: string,
  project: Pick<Project, 'id' | 'name'> | null | undefined
): string {
  if (!project) return text;
  const line = `[Target project: ${project.name} (project_id: ${project.id})]`;
  return text ? `${line}\n\n${text}` : line;
}

/** The text as it was typed, for putting a prompt that could not be sent back in the launcher. */
export function withoutTargetProject(prompt: string): string {
  return prompt.replace(TARGET_PROJECT_LINE, '');
}
