import { afterEach, beforeEach, describe, expect, test } from 'bun:test';
import {
  isTargetInsideAny,
  listenOutsideClick,
  type ContainableElement,
  type OutsideClickTarget
} from '../src/lib/outsideClick';

class FakeNode {
  isConnected = true;
  private children = new Set<FakeNode>();

  append(child: FakeNode) {
    this.children.add(child);
    return child;
  }

  contains(node: Node | null): boolean {
    if (!node) return false;
    if ((node as unknown as FakeNode) === this) return true;
    for (const child of this.children) {
      if (child.contains(node)) return true;
    }
    return false;
  }
}

class FakeEventTarget implements OutsideClickTarget {
  listeners: Array<{ type: string; listener: EventListener; capture: boolean }> = [];

  addEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) {
    const capture = typeof options === 'boolean' ? options : Boolean(options?.capture);
    this.listeners.push({ type, listener, capture });
  }

  removeEventListener(
    type: string,
    listener: EventListener,
    options?: boolean | AddEventListenerOptions
  ) {
    const capture = typeof options === 'boolean' ? options : Boolean(options?.capture);
    this.listeners = this.listeners.filter(
      (entry) => !(entry.type === type && entry.listener === listener && entry.capture === capture)
    );
  }

  dispatch(type: string, target: unknown, extra: Record<string, unknown> = {}) {
    const event = { target, ...extra } as unknown as Event;
    for (const entry of [...this.listeners]) {
      if (entry.type === type) {
        entry.listener(event);
      }
    }
  }
}

const originalNode = (globalThis as { Node?: unknown }).Node;

beforeEach(() => {
  Object.defineProperty(globalThis, 'Node', {
    configurable: true,
    value: FakeNode
  });
});

afterEach(() => {
  if (originalNode === undefined) {
    delete (globalThis as { Node?: unknown }).Node;
  } else {
    Object.defineProperty(globalThis, 'Node', {
      configurable: true,
      value: originalNode
    });
  }
});

describe('isTargetInsideAny', () => {
  test('returns true when target is inside any provided container', () => {
    const popover = new FakeNode();
    const child = popover.append(new FakeNode());
    const trigger = new FakeNode();
    const outside = new FakeNode();

    const containers: Array<ContainableElement | null> = [popover, trigger, null];

    expect(isTargetInsideAny(popover as unknown as EventTarget, containers)).toBe(true);
    expect(isTargetInsideAny(child as unknown as EventTarget, containers)).toBe(true);
    expect(isTargetInsideAny(trigger as unknown as EventTarget, containers)).toBe(true);
    expect(isTargetInsideAny(outside as unknown as EventTarget, containers)).toBe(false);
    expect(isTargetInsideAny(null, containers)).toBe(false);
  });
});

describe('listenOutsideClick', () => {
  test('fires once for a primary outside click and ignores inside clicks and detached nodes', () => {
    const targetBus = new FakeEventTarget();
    const popover = new FakeNode();
    const trigger = new FakeNode();
    const outside = new FakeNode();

    let closedCount = 0;
    const stop = listenOutsideClick(
      () => [popover, trigger],
      () => {
        closedCount += 1;
      },
      targetBus
    );

    expect(targetBus.listeners.length).toBe(4);
    expect(targetBus.listeners.every((l) => l.capture)).toBe(true);

    // Clicking inside popover or trigger should NOT dismiss
    targetBus.dispatch('pointerdown', popover, { button: 0 });
    targetBus.dispatch('click', trigger, { button: 0 });
    expect(closedCount).toBe(0);

    // A single outside click dispatches pointerdown then click, and must invoke onOutside only once
    targetBus.dispatch('pointerdown', outside, { button: 0 });
    expect(closedCount).toBe(1);
    targetBus.dispatch('click', outside, { button: 0 });
    expect(closedCount).toBe(1);

    // A standalone click (e.g. keyboard activation without pointerdown) still closes
    targetBus.dispatch('click', outside, { button: 0 });
    expect(closedCount).toBe(2);

    // Detached nodes are ignored
    const detached = new FakeNode();
    detached.isConnected = false;
    targetBus.dispatch('pointerdown', detached, { button: 0 });
    targetBus.dispatch('click', detached, { button: 0 });
    expect(closedCount).toBe(2);

    stop();
    expect(targetBus.listeners.length).toBe(0);
  });

  test('does not dismiss when drag-selecting text starting inside and releasing outside', () => {
    const targetBus = new FakeEventTarget();
    const popover = new FakeNode();
    const innerText = popover.append(new FakeNode());
    const outside = new FakeNode();

    let closedCount = 0;
    const stop = listenOutsideClick(
      () => [popover],
      () => {
        closedCount += 1;
      },
      targetBus
    );

    // Drag starts inside popover and mouseup/click lands outside
    targetBus.dispatch('pointerdown', innerText, { button: 0 });
    targetBus.dispatch('click', outside, { button: 0 });
    expect(closedCount).toBe(0);

    // A subsequent genuine outside click closes normally
    targetBus.dispatch('pointerdown', outside, { button: 0 });
    targetBus.dispatch('click', outside, { button: 0 });
    expect(closedCount).toBe(1);

    stop();
  });

  test('ignores non-primary mouse buttons (right-click and middle-click)', () => {
    const targetBus = new FakeEventTarget();
    const popover = new FakeNode();
    const outside = new FakeNode();

    let closedCount = 0;
    const stop = listenOutsideClick(
      () => [popover],
      () => {
        closedCount += 1;
      },
      targetBus
    );

    // Right-click (button 2) and middle-click (button 1) outside must NOT dismiss
    targetBus.dispatch('pointerdown', outside, { button: 2 });
    targetBus.dispatch('click', outside, { button: 2 });
    targetBus.dispatch('pointerdown', outside, { button: 1 });
    targetBus.dispatch('click', outside, { button: 1 });
    expect(closedCount).toBe(0);

    // Primary button (0) still dismisses
    targetBus.dispatch('pointerdown', outside, { button: 0 });
    expect(closedCount).toBe(1);

    stop();
  });

  test('resets drag state after pointerup without click so a later keyboard click outside still closes', async () => {
    const targetBus = new FakeEventTarget();
    const popover = new FakeNode();
    const innerText = popover.append(new FakeNode());
    const outside = new FakeNode();

    let closedCount = 0;
    const stop = listenOutsideClick(
      () => [popover],
      () => {
        closedCount += 1;
      },
      targetBus
    );

    // Drag starts inside and finishes with pointerup but no click event
    targetBus.dispatch('pointerdown', innerText, { button: 0 });
    targetBus.dispatch('pointerup', outside, { button: 0 });
    expect(closedCount).toBe(0);

    // Let the post-pointerup macrotask clear stale gesture state
    await new Promise((resolve) => setTimeout(resolve, 10));

    // Subsequent keyboard-triggered click outside must NOT be swallowed
    targetBus.dispatch('click', outside, { button: 0 });
    expect(closedCount).toBe(1);

    stop();
  });
});
