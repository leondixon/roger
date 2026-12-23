import { describe, expect, test } from 'bun:test';
import { withTargetProject, withoutTargetProject } from '../src/lib/orchestratorPrompt';

const project = { id: 'proj-1', name: 'Demo [app] (v2)' };

describe('target project line', () => {
  test('is added for the chosen project and can be taken off again', () => {
    const prompt = withTargetProject('Fix the login\n\nand the logout', project);
    expect(prompt).toBe(
      '[Target project: Demo [app] (v2) (project_id: proj-1)]\n\nFix the login\n\nand the logout'
    );
    expect(withoutTargetProject(prompt)).toBe('Fix the login\n\nand the logout');
  });

  test('an attachment-only prompt is just the line', () => {
    expect(withoutTargetProject(withTargetProject('', project))).toBe('');
  });

  test('text without a project is left alone', () => {
    expect(withTargetProject('Hello', null)).toBe('Hello');
    expect(withoutTargetProject('[Target] do this')).toBe('[Target] do this');
  });
});
