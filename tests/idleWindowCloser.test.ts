import { describe, expect, test } from 'bun:test';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { createIdleWindowCloser, QUICK_ENTRY_IDLE_MS } = require('../electron/idleWindowCloser.cjs');

function harness(answer: () => Promise<unknown> = async () => true) {
  const timers: { run: () => Promise<void>; ms: number; cleared: boolean; unrefed: boolean }[] = [];
  const state = { visible: false, destroyed: false, busy: false, destroyCalls: 0 };
  const win = {
    isDestroyed: () => state.destroyed,
    isVisible: () => state.visible,
    destroy: () => {
      state.destroyed = true;
      state.destroyCalls += 1;
    },
    webContents: { executeJavaScript: answer }
  };
  const closer = createIdleWindowCloser({
    getWindow: () => win,
    isBusy: () => state.busy,
    setTimer: (run: () => Promise<void>, ms: number) => {
      const timer = { run, ms, cleared: false, unrefed: false, unref: () => (timer.unrefed = true) };
      timers.push(timer);
      return timer;
    },
    clearTimer: (timer: { cleared: boolean }) => (timer.cleared = true)
  });
  const elapse = async () => {
    for (const timer of timers.splice(0)) if (!timer.cleared) await timer.run();
  };
  return { closer, state, timers, elapse };
}

describe('idle window closer', () => {
  test('destroys a window left hidden for five minutes, without holding the process open', async () => {
    const { closer, state, timers, elapse } = harness();
    closer.schedule();
    expect(timers[0].ms).toBe(QUICK_ENTRY_IDLE_MS);
    expect(QUICK_ENTRY_IDLE_MS).toBe(5 * 60 * 1000);
    expect(timers[0].unrefed).toBe(true);
    await elapse();
    expect(state.destroyCalls).toBe(1);
  });

  test('keeps a window with unsent text, or whose page cannot answer', async () => {
    for (const answer of [
      async () => false,
      async () => undefined,
      async () => {
        throw new Error('renderer gone');
      }
    ]) {
      const { closer, state, elapse } = harness(answer);
      closer.schedule();
      await elapse();
      expect(state.destroyCalls).toBe(0);
    }
  });

  test('is cancelled when the window is shown', async () => {
    const { closer, state, elapse } = harness();
    closer.schedule();
    closer.cancel();
    await elapse();
    expect(state.destroyCalls).toBe(0);
  });

  test('keeps a visible or busy window', async () => {
    for (const key of ['visible', 'busy'] as const) {
      const { closer, state, elapse } = harness();
      closer.schedule();
      state[key] = true;
      await elapse();
      expect(state.destroyCalls).toBe(0);
    }
  });

  test('keeps a window shown while the text check is running, even if hidden again', async () => {
    let reply: (empty: boolean) => void = () => {};
    const { closer, state, elapse } = harness(() => new Promise((resolve) => (reply = resolve)));
    closer.schedule();
    const check = elapse();
    closer.cancel();
    closer.schedule();
    reply(true);
    await check;
    expect(state.destroyCalls).toBe(0);
  });

  test('does nothing for a window destroyed before the deadline', async () => {
    const { closer, state, elapse } = harness();
    closer.schedule();
    state.destroyed = true;
    await elapse();
    expect(state.destroyCalls).toBe(0);
  });
});
