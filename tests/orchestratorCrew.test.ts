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
  ROGER_APP_AVATAR_ANTENNA_TIP_RECTS,
  ROGER_APP_AVATAR_BODY_RECTS,
  ROGER_APP_AVATAR_PALETTE,
  ROGER_APP_AVATAR_ROWS,
  ROGER_APP_AVATAR_VISOR_BAR,
  ROGER_APP_AVATAR_VISOR_CAVITY,
  STAGE_CENTER,
  compressSilhouetteRows,
  compressSpriteRows,
  computeOrbitLayout,
  computeTrailArc,
  resolveCrewIdentities
} from '../src/lib/orchestratorCrew';

describe('orchestratorCrew sprites', () => {
  test('all crew bot definitions have valid 16x16 compressed rects and silhouettes', () => {
    expect(CREW_BOT_ORDER.length).toBeGreaterThanOrEqual(6);
    for (const id of CREW_BOT_ORDER) {
      const def = CREW_BOT_DEFS[id];
      expect(def.id).toBe(id);
      expect(def.name.length).toBeGreaterThan(0);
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
  test('Roger centerpiece avatar layers match electron/icon.png pixel-for-pixel', () => {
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
    const paint = (x: number, y: number, w: number, h: number, color: string) => {
      for (let dy = 0; dy < h; dy++) {
        for (let dx = 0; dx < w; dx++) {
          raster[y + dy][x + dx] = color;
        }
      }
    };

    for (const r of ROGER_APP_AVATAR_BODY_RECTS) {
      paint(r.x, r.y, r.width, r.height, ROGER_APP_AVATAR_PALETTE[r.ink]);
    }
    for (const tip of ROGER_APP_AVATAR_ANTENNA_TIP_RECTS) {
      paint(tip.x, tip.y, tip.width, tip.height, ROGER_APP_AVATAR_PALETTE.G);
    }
    paint(
      ROGER_APP_AVATAR_VISOR_CAVITY.x,
      ROGER_APP_AVATAR_VISOR_CAVITY.y,
      ROGER_APP_AVATAR_VISOR_CAVITY.width,
      ROGER_APP_AVATAR_VISOR_CAVITY.height,
      ROGER_APP_AVATAR_PALETTE.V
    );
    paint(
      ROGER_APP_AVATAR_VISOR_BAR.x,
      ROGER_APP_AVATAR_VISOR_BAR.y,
      ROGER_APP_AVATAR_VISOR_BAR.width,
      ROGER_APP_AVATAR_VISOR_BAR.height,
      ROGER_APP_AVATAR_PALETTE.G
    );

    expect(ROGER_APP_AVATAR_ROWS).toHaveLength(16);
    for (let gy = 0; gy < 16; gy++) {
      for (let gx = 0; gx < 16; gx++) {
        const sampleX = 56 + gx * 25 + 12;
        const sampleY = 56 + gy * 25 + 12;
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
  test('centres every variant vertically in its round badge', () => {
    for (const def of Object.values(CREW_BOT_DEFS)) {
      const offsetY = Number(def.viewBox.split(' ')[1]);
      const rows = def.silhouetteRects.map((rect) => rect.y);
      const above = Math.min(...rows) - offsetY;
      const below = offsetY + 16 - (Math.max(...rows) + 1);
      expect(above).toBe(below);
    }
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
