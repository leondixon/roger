import { describe, expect, test } from 'bun:test';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { attachNavigationGuard, shouldBlockFrameNavigation } = require('../electron/navigationGuard.cjs');

const BACKEND = 'http://127.0.0.1:47821';
const PREVIEW = `${BACKEND}/api/orchestrator/artifacts/art_1/preview?pt=abc`;

function fromPreview(url: string, extra: Record<string, unknown> = {}) {
  return shouldBlockFrameNavigation(
    { url, currentUrl: PREVIEW, isMainFrame: false, initiatedByApp: false, ...extra },
    BACKEND
  );
}

describe('mockup frame navigation guard', () => {
  test.each([
    'https://example.com/?leak=1',
    'http://127.0.0.1:9999/api/orchestrator/artifacts/art_1/preview',
    `${BACKEND}/api/orchestrator/artifacts/art_1/content`,
    `${BACKEND}/api/orchestrator/artifacts/art_1/preview/../../../settings`,
    'data:text/html,<p>x</p>',
    'about:blank',
    'not a url'
  ])('blocks a mockup navigating to %s', (url) => {
    expect(fromPreview(url)).toBe(true);
  });

  test('lets a mockup reload or move to another preview', () => {
    expect(fromPreview(PREVIEW)).toBe(false);
    expect(fromPreview(`${BACKEND}/api/orchestrator/artifacts/art_2/preview?sandbox=s1`)).toBe(false);
  });

  test('leaves the app and other frames alone', () => {
    expect(fromPreview('https://example.com/', { initiatedByApp: true })).toBe(false);
    expect(fromPreview('https://example.com/', { isMainFrame: true })).toBe(false);
    for (const currentUrl of ['', 'about:blank', 'https://example.com/', undefined]) {
      expect(fromPreview('https://example.org/', { currentUrl })).toBe(false);
    }
  });

  test('reads Electron will-frame-navigate events', () => {
    let listener: (event: unknown) => void = () => {};
    attachNavigationGuard(
      { on: (name: string, fn: typeof listener) => name === 'will-frame-navigate' && (listener = fn) },
      BACKEND
    );
    const fire = (initiator: unknown) => {
      let prevented = false;
      listener({
        url: 'https://example.com/',
        isMainFrame: false,
        frame: { url: PREVIEW },
        initiator,
        preventDefault: () => (prevented = true)
      });
      return prevented;
    };
    expect(fire({ parent: {} })).toBe(true);
    expect(fire(null)).toBe(true);
    expect(fire({ parent: null })).toBe(false);
  });
});
