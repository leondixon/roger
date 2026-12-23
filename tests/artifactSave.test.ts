import { afterEach, beforeEach, describe, expect, jest, test } from 'bun:test';
import {
  artifactSaveFilename,
  artifactSaveSource,
  canCopyArtifactImage,
  canOpenArtifactFile,
  createActionFeedback,
  saveArtifact,
  type ActionState
} from '../src/lib/artifactSave';
import { COPY_FEEDBACK_MS } from '../src/lib/clipboard';
import type { OrchArtifactKind } from '../src/lib/types';

function artifact(
  kind: OrchArtifactKind,
  fields: { title?: string; path?: string | null; content?: string | null } = {}
) {
  return { kind, title: 'Login Flow: v2!', path: null, content: null, ...fields };
}

describe('artifactSaveFilename', () => {
  test.each([
    ['spec', '# x', 'login-flow-v2.md'],
    ['doc', 'x', 'login-flow-v2.md'],
    ['mockup', '<p/>', 'login-flow-v2.html'],
    ['mermaid', 'flowchart TD', 'login-flow-v2.mmd'],
    ['diff', 'diff --git', 'login-flow-v2.diff'],
    ['review_guide', '# x', 'login-flow-v2.md']
  ] as const)('names inline %s content from its title', (kind, content, expected) => {
    expect(artifactSaveFilename(artifact(kind, { content }))).toBe(expected);
  });

  test.each([
    ['image', 'shots/Home Screen.JPG', 'Home Screen.JPG'],
    ['doc', '/tmp/recording.mp4', 'recording.mp4'],
    ['doc', 'C:\\work\\Makefile', 'Makefile'],
    ['mockup', 'designs/landing.html', 'landing.html']
  ] as const)('keeps the file name of a file-backed %s', (kind, path, expected) => {
    expect(artifactSaveFilename(artifact(kind, { path }))).toBe(expected);
  });

  test('keeps a media file over its caption', () => {
    const video = artifact('doc', { path: 'out/demo.mov', content: 'Screen recording' });
    expect(artifactSaveSource(video)).toBe('file');
    expect(artifactSaveFilename(video)).toBe('demo.mov');
  });

  test('does not give inline text the extension of a source file it cites', () => {
    const spec = artifact('spec', { path: 'src/App.svelte', content: '# Plan' });
    expect(artifactSaveFilename(spec)).toBe('login-flow-v2.md');
  });

  test('preserves an extension written into the title', () => {
    const script = artifact('doc', { title: 'set-keys.sh', content: 'echo hi' });
    expect(artifactSaveFilename(script)).toBe('set-keys.sh');
  });

  test('takes the extension of a data URL image from its mime type', () => {
    const image = artifact('image', { content: 'data:image/jpeg;base64,aGk=' });
    expect(artifactSaveFilename(image)).toBe('login-flow-v2.jpg');
  });

  test('saves a link as text and survives a title with no usable characters', () => {
    const link = artifact('url', { title: '///', path: 'https://example.com' });
    expect(artifactSaveSource(link)).toBe('link');
    expect(artifactSaveFilename(link)).toBe('artifact.txt');
    const remoteMp4 = artifact('url', { path: 'https://example.com/clip.mp4' });
    expect(artifactSaveSource(remoteMp4)).toBe('link');
  });

  test('saves local video files published as url or video as media files', () => {
    const urlVideo = artifact('url', {
      title: 'Full-quality MP4 (1080p60)',
      path: '/Users/leon/Library/Application Support/Clankers/worktrees/video-engine/10s-clip/films/duck-bar/out/duck-bar.mp4'
    });
    expect(artifactSaveSource(urlVideo)).toBe('file');
    expect(artifactSaveFilename(urlVideo)).toBe('duck-bar.mp4');

    const fileUriVideo = artifact('url', {
      path: 'file:///Users/leon/Library/Application%20Support/duck%20bar.mov'
    });
    expect(artifactSaveSource(fileUriVideo)).toBe('file');
    expect(artifactSaveFilename(fileUriVideo)).toBe('duck bar.mov');

    const videoData = artifact('video', { content: 'data:video/webm;base64,AAAA' });
    expect(artifactSaveSource(videoData)).toBe('data');
    expect(artifactSaveFilename(videoData)).toBe('login-flow-v2.webm');
  });

  test('has nothing to save for a remote image or an empty artifact', () => {
    expect(artifactSaveSource(artifact('image', { content: 'https://x.test/a.png' }))).toBeNull();
    expect(artifactSaveSource(artifact('diff'))).toBeNull();
  });
});

describe('file action gates', () => {
  test('offers image copy only for formats the clipboard decodes', () => {
    expect(canCopyArtifactImage(artifact('image', { path: 'a.png' }))).toBe(true);
    expect(canCopyArtifactImage(artifact('image', { path: 'a.webp' }))).toBe(false);
  });

  test('never offers to open a runnable file', () => {
    expect(canOpenArtifactFile('/tmp/a.pdf')).toBe(true);
    expect(canOpenArtifactFile('/tmp/a.command')).toBe(false);
    expect(canOpenArtifactFile('/tmp/a.sh')).toBe(false);
  });
});

describe('save flow', () => {
  const originalWindow = (globalThis as { window?: unknown }).window;
  // Other suites leave `window` defined as read-only, so plain assignment throws.
  const setWindow = (value: unknown) =>
    Object.defineProperty(globalThis, 'window', { configurable: true, writable: true, value });
  let requests: { url: string; filename?: string }[];
  let response: { saved: boolean; path?: string; canceled?: boolean; error?: string };

  beforeEach(() => {
    jest.useFakeTimers();
    requests = [];
    response = { saved: true, path: '/Users/me/Downloads/shot.png' };
    setWindow({
      rogerDesktop: {
        saveAttachment: async (opts: { url: string; filename?: string }) => {
          requests.push(opts);
          return response;
        }
      }
    });
  });

  afterEach(() => {
    jest.useRealTimers();
    setWindow(originalWindow);
  });

  const shot = artifact('image', { path: 'out/shot.png' });

  async function click() {
    const states: ActionState[] = [];
    const feedback = createActionFeedback((s) => states.push(s));
    await feedback.run(async () => (await saveArtifact(shot, '/download')).status === 'saved');
    return states;
  }

  test('asks the native dialog for the named file, shows done, then reverts', async () => {
    const states = await click();
    expect(requests).toEqual([{ url: '/download', filename: 'shot.png' }]);
    expect(states.map((s) => s.status)).toEqual(['busy', 'done']);
    jest.advanceTimersByTime(COPY_FEEDBACK_MS);
    expect(states.at(-1)).toEqual({ status: 'idle' });
  });

  test('returns quietly to idle when the dialog is cancelled', async () => {
    response = { saved: false, canceled: true };
    expect((await click()).map((s) => s.status)).toEqual(['busy', 'idle']);
  });

  test('surfaces the failure reason', async () => {
    response = { saved: false, error: 'disk full' };
    expect((await click()).at(-1)).toEqual({ status: 'failed', message: 'disk full' });
  });
});
