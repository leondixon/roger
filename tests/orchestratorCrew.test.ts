import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { inflateSync } from 'node:zlib';
import {
  CREW_BOT_DEFS,
  CREW_BOT_ORDER,
  CREW_BOT_PALETTES,
  INNER_RADIUS_DUAL,
  INNER_RADIUS_SINGLE,
  OUTER_RADIUS_DUAL,
  ROBOT_SPRITE_DEFS,
  ROBOT_SPRITE_ORDER,
  ROGER_APP_AVATAR_JOY,
  ROGER_APP_AVATAR_PALETTE,
  ROGER_APP_AVATAR_ROWS,
  ROGER_BOT_DEF,
  STAGE_CENTER,
  compressSilhouetteRows,
  compressSpriteRows,
  computeOrbitLayout,
  computeTrailArc,
  resolveCrewIdentities
} from '../src/lib/orchestratorCrew';
import {
  IDLE_BLINK_PERIOD,
  IDLE_LIFT_PERIOD,
  ROBOT_FACE_META,
  ROBOT_WORKING_BEAT,
  ROGER_NOD_STEPS,
  ROGER_NOD_TICKS,
  computeRobotFrameRects,
  resolveRobotInks,
  robotFrameKey,
  robotStateForTaskStatus
} from '../src/lib/robotFaces';
import type { SpriteInk, SpriteRect } from '../src/lib/orchestratorCrew';

function rasterizeRects(rects: readonly SpriteRect[]): Map<string, SpriteInk> {
  const map = new Map<string, SpriteInk>();
  for (const r of rects) {
    for (let dy = 0; dy < r.height; dy++) {
      for (let dx = 0; dx < r.width; dx++) {
        map.set(`${r.x + dx},${r.y + dy}`, r.ink);
      }
    }
  }
  return map;
}

describe('orchestratorCrew sprites', () => {
  test('all 19 crew bots and Roger have valid 16x16 compressed rects and silhouettes', () => {
    const expectedCrew = [
      'envoy',
      'vanguard',
      'nova',
      'sentinel',
      'orbit',
      'spark',
      'forge',
      'astro',
      'cipher',
      'prism',
      'bolt',
      'atlas',
      'spectre',
      'echo',
      'pixel',
      'titan',
      'gizmo',
      'flux',
      'zenith'
    ];
    expect(CREW_BOT_ORDER).toHaveLength(19);
    for (const id of expectedCrew) {
      expect(CREW_BOT_ORDER).toContain(id);
      expect(CREW_BOT_DEFS[id as keyof typeof CREW_BOT_DEFS]).toBeDefined();
    }
    expect(ROBOT_SPRITE_ORDER).toEqual(['roger', ...CREW_BOT_ORDER]);

    for (const id of ROBOT_SPRITE_ORDER) {
      const def = ROBOT_SPRITE_DEFS[id];
      expect(def.id).toBe(id);
      expect(def.name.length).toBeGreaterThan(0);
      expect(def.rows).toHaveLength(16);
      expect(def.rects.length).toBeGreaterThan(10);
      expect(def.silhouetteRects.length).toBeGreaterThan(6);

      for (const rect of def.rects) {
        expect(rect.x).toBeGreaterThanOrEqual(0);
        expect(rect.y).toBeGreaterThanOrEqual(0);
        expect(rect.x + rect.width).toBeLessThanOrEqual(16);
        expect(rect.y + rect.height).toBeLessThanOrEqual(16);
        expect(rect.width).toBeGreaterThan(0);
      }
    }
  });

  test('compressSpriteRows merges contiguous horizontal runs of identical ink', () => {
    const rects = compressSpriteRows(['..BBB..HH..', '.VMMV......']);
    expect(rects).toEqual([
      { x: 2, y: 0, width: 3, height: 1, ink: 'B' },
      { x: 7, y: 0, width: 2, height: 1, ink: 'H' },
      { x: 1, y: 1, width: 1, height: 1, ink: 'V' },
      { x: 2, y: 1, width: 2, height: 1, ink: 'M' },
      { x: 4, y: 1, width: 1, height: 1, ink: 'V' }
    ]);

    const silhouette = compressSilhouetteRows(['..BBB..HH..', '.VMMV......']);
    expect(silhouette).toEqual([
      { x: 2, y: 0, width: 3, height: 1 },
      { x: 7, y: 0, width: 2, height: 1 },
      { x: 1, y: 1, width: 4, height: 1 }
    ]);
  });
  test('Roger centerpiece avatar matches electron/icon.png pixel-for-pixel', () => {
    const buf = readFileSync(resolve(import.meta.dir, '..', 'electron', 'icon.png'));
    let pos = 8;
    let width = 0;
    let height = 0;
    let colorType = 0;
    const idat: Buffer[] = [];
    while (pos < buf.length) {
      const len = buf.readUInt32BE(pos);
      const type = buf.toString('ascii', pos + 4, pos + 8);
      const data = buf.subarray(pos + 8, pos + 8 + len);
      if (type === 'IHDR') {
        width = data.readUInt32BE(0);
        height = data.readUInt32BE(4);
        colorType = data[9];
      } else if (type === 'IDAT') {
        idat.push(data);
      }
      pos += 12 + len;
    }

    expect(width).toBe(512);
    expect(height).toBe(512);

    const bpp = colorType === 6 ? 4 : 3;
    const stride = width * bpp;
    const raw = inflateSync(Buffer.concat(idat));
    const px = new Uint8Array(height * stride);
    for (let y = 0; y < height; y++) {
      const filter = raw[y * (stride + 1)];
      for (let x = 0; x < stride; x++) {
        const cur = raw[y * (stride + 1) + 1 + x];
        const a = x >= bpp ? px[y * stride + x - bpp] : 0;
        const b = y > 0 ? px[(y - 1) * stride + x] : 0;
        const c = x >= bpp && y > 0 ? px[(y - 1) * stride + x - bpp] : 0;
        let pred = 0;
        if (filter === 1) pred = a;
        else if (filter === 2) pred = b;
        else if (filter === 3) pred = (a + b) >> 1;
        else if (filter === 4) {
          const p = a + b - c;
          const pa = Math.abs(p - a);
          const pb = Math.abs(p - b);
          const pc = Math.abs(p - c);
          pred = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
        }
        px[y * stride + x] = (cur + pred) & 0xff;
      }
    }

    const raster: string[][] = Array.from({ length: 16 }, () =>
      Array<string>(16).fill(ROGER_APP_AVATAR_PALETTE.V)
    );
    expect(ROGER_APP_AVATAR_ROWS).toHaveLength(16);
    for (let y = 0; y < 16; y++) {
      const row = ROGER_APP_AVATAR_ROWS[y];
      for (let x = 0; x < 16; x++) {
        const ch = row[x];
        if (ch === 'B' || ch === 'M' || ch === 'H' || ch === 'V') {
          raster[y][x] = ROGER_APP_AVATAR_PALETTE[ch];
        }
      }
    }

    for (let gy = 0; gy < 16; gy++) {
      for (let gx = 0; gx < 16; gx++) {
        const sampleX = gx * 32 + 16;
        const sampleY = gy * 32 + 16;
        const idx = (sampleY * width + sampleX) * bpp;
        const iconHex =
          '#' +
          [px[idx], px[idx + 1], px[idx + 2]]
            .map((v) => v.toString(16).padStart(2, '0'))
            .join('');
        expect(raster[gy][gx]).toBe(iconHex);
      }
    }
  });
});

describe('resolveCrewIdentities', () => {
  test('assigns distinct bots and color palettes across concurrent threads', () => {
    const ids = ['t1', 't2', 't3', 't4', 't5', 't6'];
    const map = resolveCrewIdentities(ids);

    const bots = new Set(ids.map((id) => map[id].botId));
    const palettes = new Set(ids.map((id) => map[id].palette.id));
    expect(bots.size).toBe(ids.length);
    expect(palettes.size).toBe(ids.length);
  });

  test('preserves existing bot identities when new threads spawn or old threads finish', () => {
    const initial = resolveCrewIdentities(['task-a', 'task-b']);
    const afterSpawn = resolveCrewIdentities(['task-a', 'task-b', 'task-c'], initial);

    expect(afterSpawn['task-a']).toEqual(initial['task-a']);
    expect(afterSpawn['task-b']).toEqual(initial['task-b']);
    expect(afterSpawn['task-c'].botId).not.toBe(initial['task-a'].botId);
    expect(afterSpawn['task-c'].botId).not.toBe(initial['task-b'].botId);

    const afterRetire = resolveCrewIdentities(['task-b', 'task-c'], afterSpawn);
    expect(afterRetire['task-b']).toEqual(afterSpawn['task-b']);
    expect(afterRetire['task-c']).toEqual(afterSpawn['task-c']);
    expect(afterRetire['task-a']).toBeUndefined();
  });

  test('handles more concurrent threads than available palettes cleanly without throwing', () => {
    const ids = Array.from({ length: CREW_BOT_PALETTES.length + 5 }, (_, i) => `task-${i}`);
    const map = resolveCrewIdentities(ids);
    expect(Object.keys(map)).toHaveLength(ids.length);
    for (const id of ids) {
      expect(CREW_BOT_DEFS[map[id].botId]).toBeDefined();
      expect(map[id].accent).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });
});

describe('crew sprite viewBox', () => {
  test('centres Roger and every crew variant vertically in its round badge', () => {
    expect(ROGER_BOT_DEF.viewBox).toBe('0 0 16 16');
    for (const def of Object.values(ROBOT_SPRITE_DEFS)) {
      const offsetY = Number(def.viewBox.split(' ')[1]);
      const rows = def.silhouetteRects.map((rect) => rect.y);
      const above = Math.min(...rows) - offsetY;
      const below = offsetY + 16 - (Math.max(...rows) + 1);
      expect(above).toBe(below);
    }
  });
});

describe('robotFaces', () => {
  test('detects at least one visor face per robot with all joy cells inside a visor face', () => {
    for (const id of ROBOT_SPRITE_ORDER) {
      const meta = ROBOT_FACE_META[id];
      expect(meta.faces.length).toBeGreaterThanOrEqual(1);
      expect(meta.joyKeys.size).toBeGreaterThan(0);
      for (const key of meta.joyKeys) {
        expect(meta.faces.some((face) => face.glass.has(key))).toBe(true);
      }
    }
  });

  test('shares a single ROBOT_WORKING_BEAT sweep phase across all working robots', () => {
    const validVariants = new Set(Array.from({ length: ROBOT_WORKING_BEAT }, (_, i) => `w${i}`));
    for (let t = 0; t < ROBOT_WORKING_BEAT * 2; t++) {
      const expected = `w${t % ROBOT_WORKING_BEAT}`;
      expect(validVariants.has(expected)).toBe(true);
      for (const id of ROBOT_SPRITE_ORDER) {
        const variant = robotFrameKey(id, 'working', t).split(':')[2];
        expect(variant).toBe(expected);
      }
    }
  });

  test('keeps Roger antenna and ears static in idle and review states so only eyes blink', () => {
    const baseIdle = computeRobotFrameRects('roger', 'idle', 0);
    const baseCells = rasterizeRects(baseIdle);
    const rogerFace = ROBOT_FACE_META.roger.faces[0];
    const eyeCoords = new Set(rogerFace.eyes.map((k) => `${k & 15},${k >> 4}`));
    const lowestSet = new Set(rogerFace.lowestEyes);

    for (const state of ['idle', 'review'] as const) {
      const base = computeRobotFrameRects('roger', state, 0);
      for (let t = 0; t < Math.max(IDLE_BLINK_PERIOD, IDLE_LIFT_PERIOD) * 2; t++) {
        const isBlink = t % IDLE_BLINK_PERIOD === IDLE_BLINK_PERIOD - 1;
        expect(robotFrameKey('roger', state, t)).toBe(`roger:${state}:i${isBlink ? 1 : 0}0:0`);

        const rects = computeRobotFrameRects('roger', state, t);
        if (!isBlink) {
          expect(rects).toEqual(base);
          continue;
        }

        const cells = rasterizeRects(rects);
        expect(cells.size).toBe(baseCells.size);
        for (const [coord, ink] of baseCells) {
          if (!eyeCoords.has(coord)) {
            expect(cells.get(coord)).toBe(ink);
          }
        }
        for (const k of rogerFace.eyes) {
          const coord = `${k & 15},${k >> 4}`;
          expect(cells.get(coord)).toBe(lowestSet.has(k) ? 'H' : 'V');
        }
      }
    }

    expect(ROBOT_FACE_META.roger.loose.every((part) => !part.lift)).toBe(true);
    expect(robotFrameKey('envoy', 'idle', IDLE_LIFT_PERIOD / 2 - ROBOT_FACE_META.envoy.index * 3)).toBe(
      'envoy:idle:i01:0'
    );
  });

  test('animates Roger nod with body shifting +1 on ticks [1,2,4,5], fixed antenna pip, and joy smile on steps 6..13', () => {
    const nodTicks = new Set([1, 2, 4, 5]);
    const joyCoords = new Set(ROGER_APP_AVATAR_JOY.map(([x, y]) => `${x},${y}`));
    const face = ROBOT_FACE_META.roger.faces[0];

    for (let t = 0; t < ROGER_NOD_TICKS; t++) {
      expect(ROGER_NOD_STEPS[t]).toBe(nodTicks.has(t) ? 1 : 0);
      const rects = computeRobotFrameRects('roger', 'roger_that', t);
      const cells = rasterizeRects(rects);
      expect(cells.get('7,1')).toBe('H');
      expect(cells.get('8,1')).toBe('H');
      expect(cells.get('7,2')).toBe('H');
      expect(cells.get('8,2')).toBe('H');

      const bodyTop = Math.min(
        ...rects.filter((r) => r.y >= 4).map((r) => r.y)
      );
      expect(bodyTop).toBe(nodTicks.has(t) ? 5 : 4);

      if (t >= 6) {
        for (const [x, y] of ROGER_APP_AVATAR_JOY) {
          expect(cells.get(`${x},${y}`)).toBe('H');
        }
        for (const k of face.eyes) {
          const x = k & 15;
          const y = k >> 4;
          if (!joyCoords.has(`${x},${y}`)) {
            expect(cells.get(`${x},${y}`)).toBe('V');
          }
        }
      }
    }
  });

  test('renders asleep, failed, done, and reducedMotion states accurately', () => {
    const asleepInks = resolveRobotInks(ROGER_APP_AVATAR_PALETTE, 'asleep');
    expect(asleepInks.B).not.toBe(ROGER_APP_AVATAR_PALETTE.B);
    expect(asleepInks.M).not.toBe(ROGER_APP_AVATAR_PALETTE.M);
    expect(asleepInks.H).not.toBe(ROGER_APP_AVATAR_PALETTE.H);

    const asleepCells = rasterizeRects(computeRobotFrameRects('roger', 'asleep', 0));
    const rogerFace = ROBOT_FACE_META.roger.faces[0];
    const lowestSet = new Set(rogerFace.lowestEyes);
    for (const k of rogerFace.eyes) {
      const coord = `${k & 15},${k >> 4}`;
      expect(asleepCells.get(coord)).toBe(lowestSet.has(k) ? 'M' : 'V');
    }

    const failedInks = resolveRobotInks(ROGER_APP_AVATAR_PALETTE, 'failed');
    expect(failedInks.H).toBe('#ff524d');

    for (const id of ROBOT_SPRITE_ORDER) {
      const doneCells = rasterizeRects(computeRobotFrameRects(id, 'done', 0));
      for (const [x, y] of ROBOT_SPRITE_DEFS[id].joy) {
        expect(doneCells.get(`${x},${y}`)).toBe('H');
      }
    }

    const states = [
      'idle',
      'starting',
      'working',
      'needs_you',
      'review',
      'done',
      'failed',
      'asleep',
      'roger_that'
    ] as const;
    for (const state of states) {
      const firstKey = robotFrameKey('roger', state, 0, { reducedMotion: true });
      const firstRects = computeRobotFrameRects('roger', state, 0, { reducedMotion: true });
      for (const t of [1, 5, 11, 16, 23]) {
        expect(robotFrameKey('roger', state, t, { reducedMotion: true })).toBe(firstKey);
        expect(computeRobotFrameRects('roger', state, t, { reducedMotion: true })).toEqual(firstRects);
      }
    }
  });

  test('maps task statuses and flags to robot face states', () => {
    expect(robotStateForTaskStatus('running')).toBe('working');
    expect(robotStateForTaskStatus('testing')).toBe('working');
    expect(robotStateForTaskStatus('shipping')).toBe('working');
    expect(robotStateForTaskStatus('needs_decision')).toBe('needs_you');
    expect(robotStateForTaskStatus('needs_approval')).toBe('needs_you');
    expect(robotStateForTaskStatus('ready_to_ship')).toBe('review');
    expect(robotStateForTaskStatus('completed')).toBe('done');
    expect(robotStateForTaskStatus('failed')).toBe('failed');
    expect(robotStateForTaskStatus('paused')).toBe('asleep');
    expect(robotStateForTaskStatus('queued')).toBe('asleep');
    expect(robotStateForTaskStatus('running', { blocked: true })).toBe('asleep');
    expect(robotStateForTaskStatus('queued', { forging: true })).toBe('starting');
    expect(robotStateForTaskStatus(null)).toBe('idle');
    expect(robotStateForTaskStatus(undefined, { needsCard: true })).toBe('needs_you');
  });
});

describe('computeOrbitLayout', () => {
  test('returns empty layout when no threads are active', () => {
    expect(computeOrbitLayout([])).toEqual([]);
  });

  test('places 1 to 3 threads evenly on a single clockwise inner ring', () => {
    const three = computeOrbitLayout(['a', 'b', 'c']);
    expect(three).toHaveLength(3);
    expect(three.every((s) => s.ring === 'inner')).toBe(true);
    expect(three.every((s) => s.radius === INNER_RADIUS_SINGLE)).toBe(true);
    expect(three.every((s) => s.clockwise)).toBe(true);
    expect(three[1].startAngle - three[0].startAngle).toBeCloseTo(120, 5);
    expect(three[2].startAngle - three[1].startAngle).toBeCloseTo(120, 5);
  });

  test('splits 4+ threads across balanced inner CW and outer CCW rings', () => {
    const five = computeOrbitLayout(['a', 'b', 'c', 'd', 'e']);
    const inner = five.slice(0, 3);
    const outer = five.slice(3);

    expect(inner.every((s) => s.ring === 'inner' && s.radius === INNER_RADIUS_DUAL && s.clockwise)).toBe(
      true
    );
    expect(outer.every((s) => s.ring === 'outer' && s.radius === OUTER_RADIUS_DUAL && !s.clockwise)).toBe(
      true
    );
    expect(outer[1].startAngle - outer[0].startAngle).toBeCloseTo(180, 5);
  });
});

describe('computeTrailArc', () => {
  test('ends at top-center and trails behind direction of travel', () => {
    const cw = computeTrailArc(INNER_RADIUS_SINGLE, true);
    const ccw = computeTrailArc(OUTER_RADIUS_DUAL, false);

    expect(cw.x2).toBe(STAGE_CENTER);
    expect(cw.y2).toBe(STAGE_CENTER - INNER_RADIUS_SINGLE);
    expect(cw.x1).toBeLessThan(STAGE_CENTER);
    expect(cw.path).toContain(`A ${INNER_RADIUS_SINGLE} ${INNER_RADIUS_SINGLE} 0 0 1`);

    expect(ccw.x2).toBe(STAGE_CENTER);
    expect(ccw.y2).toBe(STAGE_CENTER - OUTER_RADIUS_DUAL);
    expect(ccw.x1).toBeGreaterThan(STAGE_CENTER);
    expect(ccw.path).toContain(`A ${OUTER_RADIUS_DUAL} ${OUTER_RADIUS_DUAL} 0 0 0`);
  });
});
