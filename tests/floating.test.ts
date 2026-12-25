import { describe, expect, test } from 'bun:test';
import { computeFloatingPosition } from '../src/lib/floating';

describe('computeFloatingPosition', () => {
  const viewport = { width: 1000, height: 700 };

  test('places below anchor by default when space allows', () => {
    const pos = computeFloatingPosition(
      { top: 100, bottom: 132, left: 200, right: 320 },
      { width: 240, height: 180 },
      { viewport }
    );
    expect(pos.placement).toBe('bottom');
    expect(pos.top).toBe(138); // 132 + 6
    expect(pos.left).toBe(200);
    expect(pos.maxHeight).toBe(700 - 132 - 6 - 8);
  });

  test('flips vertically from bottom to top when insufficient space below', () => {
    const pos = computeFloatingPosition(
      { top: 620, bottom: 652, left: 120, right: 220 },
      { width: 240, height: 220 },
      { placement: 'bottom', viewport }
    );
    expect(pos.placement).toBe('top');
    expect(pos.top).toBe(620 - 6 - 220);
    expect(pos.left).toBe(120);
    expect(pos.maxHeight).toBe(620 - 6 - 8);
  });

  test('flips vertically from top to bottom when insufficient space above', () => {
    const pos = computeFloatingPosition(
      { top: 40, bottom: 72, left: 100, right: 200 },
      { width: 240, height: 200 },
      { placement: 'top', viewport }
    );
    expect(pos.placement).toBe('bottom');
    expect(pos.top).toBe(78);
    expect(pos.maxHeight).toBe(700 - 72 - 6 - 8);
  });

  test('clamps horizontally inside viewport padding for start and end alignments', () => {
    // Near right edge with align='start'
    const rightClamped = computeFloatingPosition(
      { top: 100, bottom: 130, left: 900, right: 980 },
      { width: 280, height: 120 },
      { align: 'start', padding: 12, viewport }
    );
    expect(rightClamped.left).toBe(1000 - 12 - 280);

    // Near left edge with align='end'
    const leftClamped = computeFloatingPosition(
      { top: 100, bottom: 130, left: 20, right: 80 },
      { width: 280, height: 120 },
      { align: 'end', padding: 12, viewport }
    );
    expect(leftClamped.left).toBe(12);
  });

  test('centers horizontally under anchor and clamps inside viewport padding', () => {
    const centered = computeFloatingPosition(
      { top: 12, bottom: 54, left: 460, right: 540 },
      { width: 240, height: 52 },
      { placement: 'bottom', align: 'center', offset: 8, padding: 8, viewport }
    );
    expect(centered.placement).toBe('bottom');
    expect(centered.top).toBe(62);
    expect(centered.left).toBe(380);

    const clampedLeft = computeFloatingPosition(
      { top: 12, bottom: 54, left: 10, right: 70 },
      { width: 240, height: 52 },
      { placement: 'bottom', align: 'center', offset: 8, padding: 8, viewport }
    );
    expect(clampedLeft.left).toBe(8);

    const clampedRight = computeFloatingPosition(
      { top: 12, bottom: 54, left: 930, right: 990 },
      { width: 240, height: 52 },
      { placement: 'bottom', align: 'center', offset: 8, padding: 8, viewport }
    );
    expect(clampedRight.left).toBe(1000 - 8 - 240);
  });

  test('caps rendered top inside viewport when panel exceeds available height', () => {
    const pos = computeFloatingPosition(
      { top: 200, bottom: 230, left: 100, right: 200 },
      { width: 200, height: 900 },
      { placement: 'bottom', offset: 8, padding: 10, viewport: { width: 800, height: 400 } }
    );
    expect(pos.placement).toBe('top');
    expect(pos.maxHeight).toBe(200 - 8 - 10);
    expect(pos.top).toBe(10);
  });
});
