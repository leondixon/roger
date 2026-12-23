import { afterEach, beforeEach, describe, expect, jest, test } from 'bun:test';
import { COPY_FEEDBACK_MS, createCopyFeedback, type CopyState } from '../src/lib/clipboard';
import { handleMarkdownClickEvent } from '../src/lib/markdown';

let written: string[];
let fail: boolean;
const originalWindow = globalThis.window;

beforeEach(() => {
  jest.useFakeTimers();
  written = [];
  fail = false;
  globalThis.window = {
    rogerDesktop: {
      copyText: async (text: string) => {
        if (fail) throw new Error('denied');
        written.push(text);
        return true;
      }
    },
    setTimeout,
    clearTimeout
  } as unknown as Window & typeof globalThis;
});

afterEach(() => {
  jest.useRealTimers();
  globalThis.window = originalWindow;
});

describe('createCopyFeedback', () => {
  test('writes the text, reports copied, then returns to idle', async () => {
    const states: CopyState[] = [];
    await createCopyFeedback((s) => states.push(s)).copy('hello');

    expect(written).toEqual(['hello']);
    expect(states).toEqual(['copied']);
    jest.advanceTimersByTime(COPY_FEEDBACK_MS - 1);
    expect(states).toEqual(['copied']);
    jest.advanceTimersByTime(1);
    expect(states).toEqual(['copied', 'idle']);
  });

  test('restarts the reset timer on a repeat click', async () => {
    const states: CopyState[] = [];
    const feedback = createCopyFeedback((s) => states.push(s));
    await feedback.copy('a');
    jest.advanceTimersByTime(COPY_FEEDBACK_MS - 1);
    await feedback.copy('a');
    jest.advanceTimersByTime(COPY_FEEDBACK_MS - 1);
    expect(states).toEqual(['copied', 'copied']);
  });

  test('reports failed when the clipboard write rejects', async () => {
    fail = true;
    const states: CopyState[] = [];
    await createCopyFeedback((s) => states.push(s)).copy('hello');
    expect(states).toEqual(['failed']);
  });

  test('reset drops an in-flight result and any pending timer', async () => {
    const states: CopyState[] = [];
    const feedback = createCopyFeedback((s) => states.push(s));
    const pending = feedback.copy('hello');
    feedback.reset();
    await pending;
    jest.advanceTimersByTime(COPY_FEEDBACK_MS);
    expect(states).toEqual(['idle']);
  });
});

describe('markdown code copy without a custom handler', () => {
  function makeCopyButton(code: string) {
    const attrs = new Map([['aria-label', 'Copy ts code']]);
    const classes = new Set<string>();
    const btn = {
      isConnected: true,
      textContent: 'Copy',
      dataset: { code } as Record<string, string>,
      classList: {
        toggle: (cls: string, on: boolean) => (on ? classes.add(cls) : classes.delete(cls)),
        remove: (...names: string[]) => names.forEach((n) => classes.delete(n))
      },
      getAttribute: (name: string) => attrs.get(name) ?? null,
      setAttribute: (name: string, value: string) => attrs.set(name, value),
      closest: (selector: string) => (selector === '.code-copy-btn' ? btn : null)
    };
    return { btn, classes };
  }

  async function click(btn: unknown) {
    handleMarkdownClickEvent(
      { target: btn, preventDefault() {}, stopPropagation() {} } as unknown as MouseEvent,
      {}
    );
    for (let i = 0; i < 5; i++) await Promise.resolve();
  }

  test('copies the code, shows Copied, then reverts to Copy', async () => {
    const { btn, classes } = makeCopyButton('const a = 1;');
    await click(btn);

    expect(written).toEqual(['const a = 1;']);
    expect(btn.textContent).toBe('Copied ✓');
    expect(classes.has('copied')).toBe(true);
    jest.advanceTimersByTime(COPY_FEEDBACK_MS);
    expect(btn.textContent).toBe('Copy');
    expect(classes.has('copied')).toBe(false);
    expect(btn.getAttribute('aria-label')).toBe('Copy ts code');
  });

  test('shows Copy failed when the write rejects', async () => {
    fail = true;
    const { btn, classes } = makeCopyButton('x');
    await click(btn);
    expect(btn.textContent).toBe('Copy failed');
    expect(classes.has('copy-failed')).toBe(true);
  });
});
