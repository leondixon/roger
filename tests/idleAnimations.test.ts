import { describe, expect, test } from 'bun:test';
import { pauseAnimationsWhileIdle } from '../src/lib/idleAnimations';

type FakeAnimation = { iterations: number; pseudoElement?: string; currentTime?: number; css?: boolean };

function element(...initial: FakeAnimation[]) {
  const attributes = new Map<string, string>();
  const fake = {
    isConnected: true,
    animations: initial,
    paused: () => attributes.get('data-idle-paused') ?? null,
    setAttribute: (name: string, value: string) => void attributes.set(name, value),
    removeAttribute: (name: string) => void attributes.delete(name),
    getAnimations: (): unknown[] =>
      fake.animations.map(({ iterations, pseudoElement = null, currentTime = 0, css = true }) => ({
        ...(css ? { animationName: 'spin' } : {}),
        currentTime,
        effect: {
          target: fake,
          pseudoElement,
          getComputedTiming: () => ({ iterations, endTime: iterations * 1000 })
        }
      }))
  };
  return fake;
}

function harness(elements: ReturnType<typeof element>[], { bridge = true } = {}) {
  const doc = Object.assign(new EventTarget(), {
    visibilityState: 'visible',
    focused: true,
    hasFocus: () => doc.focused,
    getAnimations: () => elements.flatMap((item) => item.getAnimations())
  });
  const win = new EventTarget();
  let setFocused: (focused: boolean) => void = () => {};
  let unsubscribed = false;
  const stop = pauseAnimationsWhileIdle(
    doc as unknown as Document,
    win as unknown as Window,
    bridge
      ? (callback: (focused: boolean) => void) => {
          setFocused = callback;
          return () => (unsubscribed = true);
        }
      : undefined
  );
  const setVisibility = (state: 'visible' | 'hidden') => {
    doc.visibilityState = state;
    doc.dispatchEvent(new Event('visibilitychange'));
  };
  const emit = (type: string, target: ReturnType<typeof element>) => {
    const event = new Event(type);
    Object.defineProperty(event, 'target', { value: target });
    doc.dispatchEvent(event);
  };
  return { doc, win, stop, setFocused: (focused: boolean) => setFocused(focused), setVisibility, emit, unsubscribed: () => unsubscribed };
}

describe('pausing animations while idle', () => {
  test('marks only boxes whose unfinished CSS animations are all endless', () => {
    const endless = element({ iterations: Infinity });
    const finite = element({ iterations: 1 });
    const scripted = element({ iterations: Infinity, css: false });
    const mixed = element({ iterations: 1 }, { iterations: Infinity });
    const entered = element({ iterations: 1, currentTime: 1000 }, { iterations: Infinity });
    const pseudo = element(
      { iterations: 1 },
      { iterations: Infinity, pseudoElement: '::before' },
      { iterations: Infinity, pseudoElement: '::after' }
    );
    const all = [endless, finite, scripted, mixed, entered, pseudo];
    const { setFocused } = harness(all);

    setFocused(false);
    expect(all.map((item) => item.paused())).toEqual(['self', null, null, null, 'self', 'before after']);
    setFocused(true);
    expect(all.map((item) => item.paused())).toEqual([null, null, null, null, null, null]);
  });

  test('stays paused until the window is both visible and focused', () => {
    const item = element({ iterations: Infinity });
    const { setFocused, setVisibility } = harness([item]);

    setVisibility('hidden');
    setFocused(false);
    setVisibility('visible');
    expect(item.paused()).toBe('self');
    setFocused(true);
    expect(item.paused()).toBeNull();
  });

  test('follows animations that start or are replaced while idle', () => {
    const { setFocused, emit } = harness([]);
    const item = element({ iterations: Infinity });
    emit('animationstart', item);
    expect(item.paused()).toBeNull();

    setFocused(false);
    emit('animationstart', item);
    expect(item.paused()).toBe('self');

    item.animations = [{ iterations: 1 }];
    emit('animationcancel', item);
    expect(item.paused()).toBeNull();
  });

  test('unmarks removed elements so they cannot come back paused', () => {
    const removed = element({ iterations: Infinity });
    const { setFocused, emit } = harness([removed]);

    setFocused(false);
    removed.isConnected = false;
    emit('animationstart', element());
    expect(removed.paused()).toBeNull();
  });

  test('without the desktop bridge, keeps running while one of the page\'s iframes has focus', async () => {
    const item = element({ iterations: Infinity });
    const { doc, win } = harness([item], { bridge: false });
    const blur = async () => {
      win.dispatchEvent(new Event('blur'));
      await new Promise((resolve) => setTimeout(resolve));
    };

    await blur();
    expect(item.paused()).toBeNull();
    doc.focused = false;
    await blur();
    expect(item.paused()).toBe('self');
  });

  test('cleanup resumes and stops listening', () => {
    const item = element({ iterations: Infinity });
    const { stop, setFocused, setVisibility, unsubscribed } = harness([item]);
    setFocused(false);
    stop();
    expect(item.paused()).toBeNull();
    expect(unsubscribed()).toBe(true);
    setVisibility('hidden');
    expect(item.paused()).toBeNull();
  });
});
