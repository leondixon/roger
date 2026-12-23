import { describe, expect, test } from 'bun:test';
import {
  fileTargetsEqual,
  findArtifactForPath,
  isImagePath,
  resolveDocRelativePath,
  type OrchestratorFileTarget
} from '../src/lib/fileTarget';
import type { OrchArtifact } from '../src/lib/types';

const target: OrchestratorFileTarget = {
  kind: 'file',
  taskId: 'otask_1',
  path: 'src/a.ts',
  lineStart: 3
};

function artifact(id: string, taskId: string, path: string, updated: string): OrchArtifact {
  return { id, task_id: taskId, path, created_at: updated, updated_at: updated } as OrchArtifact;
}

describe('fileTargetsEqual', () => {
  test('matches only the same thread, path and lines', () => {
    expect(fileTargetsEqual(target, { ...target })).toBe(true);
    expect(fileTargetsEqual(target, { ...target, taskId: null })).toBe(false);
    expect(fileTargetsEqual(target, { ...target, path: 'src/b.ts' })).toBe(false);
    expect(fileTargetsEqual(target, { ...target, lineStart: 4 })).toBe(false);
    expect(fileTargetsEqual(target, { ...target, lineEnd: 9 })).toBe(false);
  });
});

describe('findArtifactForPath', () => {
  const artifacts = [
    artifact('old', 'otask_1', 'docs/plan.md', '2026-01-01T00:00:00Z'),
    artifact('new', 'otask_1', 'docs/plan.md', '2026-02-01T00:00:00Z'),
    artifact('other', 'otask_2', 'notes.md', '2026-03-01T00:00:00Z')
  ];

  test('matches a relative or absolute path and prefers the newest', () => {
    expect(findArtifactForPath(artifacts, 'docs/plan.md', 'otask_1')?.id).toBe('new');
    expect(findArtifactForPath(artifacts, '/tmp/wt/docs/plan.md', null)?.id).toBe('new');
  });

  test('keeps to the thread the link belongs to', () => {
    expect(findArtifactForPath(artifacts, 'notes.md', 'otask_1')).toBeNull();
    expect(findArtifactForPath(artifacts, 'notes.md', null)?.id).toBe('other');
  });

  test('does not match part of a file name', () => {
    expect(findArtifactForPath(artifacts, 'release-notes.md', null)).toBeNull();
  });
});

describe('resolveDocRelativePath', () => {
  test('resolves against the folder of the document', () => {
    expect(resolveDocRelativePath('docs/plan.md', './other.md')).toBe('docs/other.md');
    expect(resolveDocRelativePath('docs/plan.md', '../README.md')).toBe('README.md');
    expect(resolveDocRelativePath('/a/b/c.md', '../../../d.md')).toBe('/d.md');
  });

  test('leaves absolute paths alone', () => {
    expect(resolveDocRelativePath('docs/plan.md', '/etc/x.md')).toBe('/etc/x.md');
  });
});

test('isImagePath recognises the images a thread can serve', () => {
  expect(isImagePath('shots/a.PNG')).toBe(true);
  expect(isImagePath('a.ts')).toBe(false);
});
