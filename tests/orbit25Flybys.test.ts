import { describe, expect, test } from 'bun:test';
import {
  FLYBYS,
  FLYBY_KINDS,
  FLYBY_PACING,
  FlybyTraffic,
  flybyPose,
  planFlyby,
  type FlybyScene
} from '../src/lib/orbit25/flybys';

const scene: FlybyScene = {
  width: 1440,
  height: 900,
  insetLeft: 0,
  insetRight: 0,
  centerX: 720,
  centerY: 450,
  floorHalfWidth: 635,
  floorHalfHeight: 394,
  unit: 1.4,
  isQuiet: false,
  waiting: [],
  isHeld: false
};

function seeded(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state * 16807) % 2147483647;
    return state / 2147483647;
  };
}

describe('2.5D orbit flybys', () => {
  test('every sprite row is the same width and every ink has a colour in both themes', () => {
    for (const kind of FLYBY_KINDS) {
      const { art } = FLYBYS[kind];
      for (const rows of art?.frames ?? []) {
        expect(new Set(rows.map((r) => r.length)).size, kind).toBe(1);
        for (const ink of new Set(rows.join('').replaceAll('.', ''))) {
          expect(art?.dark[ink], `${kind} dark ${ink}`).toBeDefined();
          expect(art?.light[ink], `${kind} light ${ink}`).toBeDefined();
        }
      }
    }
  });

  test('routes keep clear of waiting bots', () => {
    const waiting = [{ x: 400, y: 200 }, { x: 1000, y: 640 }];
    for (const kind of FLYBY_KINDS) {
      let planned = 0;
      for (let seed = 1; seed <= 40; seed++) {
        const flyby = planFlyby(kind, { ...scene, waiting }, seeded(seed * 7919));
        if (!flyby) continue;
        planned++;
        for (let i = 0; i <= 40; i++) {
          const at = flybyPose(flyby, (i / 40) * flyby.seconds);
          for (const bot of waiting) {
            expect(Math.hypot(at.x - bot.x, at.y - bot.y), kind).toBeGreaterThan(52 * scene.unit);
          }
        }
      }
      expect(planned, kind).toBeGreaterThan(20);
    }
  });

  test('a flyby fades when a waiting bot drifts into its path', () => {
    const traffic = new FlybyTraffic(FLYBY_KINDS, FLYBY_PACING, seeded(3));
    expect(traffic.send('duck', scene)).toBe(true);
    const alphas: number[] = [];
    const drawn: { x: number; y: number }[] = [];
    const brush = {
      stamp: (_: HTMLCanvasElement, x: number, y: number, __: number, alpha: number) => {
        drawn.push({ x, y });
        alphas.push(alpha);
      },
      dot: () => {}
    };
    const original = globalThis.document;
    const ctx = { fillRect: () => {}, fillStyle: '' };
    globalThis.document = { createElement: () => ({ getContext: () => ctx }) } as unknown as Document;
    try {
      traffic.step(0.1, scene);
      traffic.draw('over', brush, scene, false);
      const near = { ...scene, waiting: [drawn[0]] };
      for (let i = 0; i < 20; i++) traffic.step(0.1, near);
      traffic.draw('over', brush, near, false);
    } finally {
      globalThis.document = original;
    }
    expect(alphas[1]).toBeLessThan(alphas[0] * 0.2);
  });

  test('nothing launches while the user is busy, and gaps stay long', () => {
    const traffic = new FlybyTraffic(FLYBY_KINDS, FLYBY_PACING, seeded(42));
    for (let s = 0; s < 300; s++) traffic.step(1, { ...scene, isHeld: true });
    expect(traffic.active).toBeNull();

    let launches = 0;
    let wasActive = false;
    for (let tick = 0; tick < 36_000; tick++) {
      traffic.step(0.1, scene);
      const isActive = traffic.active !== null;
      if (isActive && !wasActive) launches++;
      wasActive = isActive;
    }
    expect(launches).toBeGreaterThan(30);
    expect(launches).toBeLessThan(90);
  });

  test('the light orbit style only gets sky pieces', () => {
    const traffic = new FlybyTraffic(FLYBY_KINDS, FLYBY_PACING, seeded(7));
    const seen = new Set<string>();
    for (let tick = 0; tick < 100_000; tick++) {
      traffic.step(0.1, { ...scene, isQuiet: true, floorHalfWidth: 0, floorHalfHeight: 0 });
      if (traffic.active) seen.add(FLYBYS[traffic.active].set);
    }
    expect([...seen]).toEqual(['sky']);
  });
});
