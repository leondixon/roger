import { afterEach, describe, expect, test } from 'bun:test';
import { ms } from '../src/lib/motion';

const originalWindow = (globalThis as { window?: unknown }).window;

function setReducedMotion(reduce: boolean) {
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: { matchMedia: (query: string) => ({ matches: reduce && query.includes('reduce') }) }
  });
}

afterEach(() => {
  Object.defineProperty(globalThis, 'window', { configurable: true, value: originalWindow });
});

describe('ms', () => {
  test('passes durations through when motion is allowed', () => {
    setReducedMotion(false);
    expect(ms(180)).toBe(180);
  });

  test('collapses durations to 0 under prefers-reduced-motion', () => {
    setReducedMotion(true);
    expect(ms(180)).toBe(0);
  });
});
