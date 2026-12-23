import { describe, expect, test } from 'bun:test';
import { inlineVideoSrc, isVideoArtifact } from '../src/lib/orchestratorVideo';

describe('isVideoArtifact', () => {
  test.each([
    ['doc', '/tmp/walkthrough.mp4'],
    ['image', 'shots/demo.WEBM'],
    ['doc', 'demo.mov'],
    ['mockup', 'demo.m4v']
  ] as const)('plays a %s artifact backed by %s', (kind, path) => {
    expect(isVideoArtifact({ kind, path, content: 'A caption' })).toBe(true);
  });

  test('leaves links and non-video files alone', () => {
    expect(isVideoArtifact({ kind: 'url', path: 'https://x.test/a.mp4', content: null })).toBe(false);
    expect(isVideoArtifact({ kind: 'doc', path: 'notes.md', content: null })).toBe(false);
    expect(isVideoArtifact({ kind: 'image', path: 'shot.png', content: null })).toBe(false);
  });

  test('plays inline video data directly and streams files', () => {
    const data = 'data:video/mp4;base64,AAAA';
    expect(isVideoArtifact({ kind: 'image', path: null, content: data })).toBe(true);
    expect(inlineVideoSrc({ kind: 'image', path: null, content: data })).toBe(data);
    expect(inlineVideoSrc({ kind: 'doc', path: 'a.mp4', content: 'A caption' })).toBeNull();
  });
});
