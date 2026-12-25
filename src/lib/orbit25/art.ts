import {
  CREW_BOT_DEFS,
  ROGER_APP_AVATAR_ANTENNA_TIP_RECTS,
  ROGER_APP_AVATAR_BODY_RECTS,
  ROGER_APP_AVATAR_PALETTE,
  ROGER_APP_AVATAR_VISOR_BAR,
  ROGER_APP_AVATAR_VISOR_CAVITY,
  type CrewThreadIdentity
} from '../orchestratorCrew';
import type { OrbitMood, OrbitSign } from './world';
import { ORBIT_TILT } from './world';

const VOID = '#151619';
const NIGHT = '#0b0c14';
const LAMP = '#ffdf94';
const CLOUD = '#e8f1ff';

const { sin, cos, min, max, abs, hypot, floor, ceil, round } = Math;

export function clamp(value: number, lo: number, hi: number): number {
  return min(hi, max(lo, value));
}

export function lerp(a: number, b: number, k: number): number {
  return a + (b - a) * k;
}

export function mixHex(a: string, b: string, k: number): string {
  const channel = (hex: string, i: number) => parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16);
  return `#${[0, 1, 2]
    .map((i) =>
      round(lerp(channel(a, i), channel(b, i), k))
        .toString(16)
        .padStart(2, '0')
    )
    .join('')}`;
}

const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

export function dither(x: number, y: number): number {
  return (BAYER[(x & 3) + (y & 3) * 4] + 0.5) / 16;
}

export function noiseAt(x: number, y: number, seed = 0): number {
  const s = sin(x * 127.1 + y * 311.7 + seed * 74.7) * 43758.5453;
  return s - floor(s);
}

function noise(x: number, y: number, seed: number): number {
  const i = floor(x);
  const j = floor(y);
  const smooth = (t: number) => t * t * (3 - 2 * t);
  const u = smooth(x - i);
  const v = smooth(y - j);
  return lerp(
    lerp(noiseAt(i, j, seed), noiseAt(i + 1, j, seed), u),
    lerp(noiseAt(i, j + 1, seed), noiseAt(i + 1, j + 1, seed), u),
    v
  );
}

export function createCanvas(width: number, height: number): HTMLCanvasElement {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  return canvas;
}

export function context(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('2.5D orbit: this window cannot create a 2D canvas');
  return ctx;
}

export function drawRows(
  ctx: CanvasRenderingContext2D,
  rows: readonly string[],
  ink: Readonly<Record<string, string>>,
  offsetX = 0,
  offsetY = 0
): void {
  rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      const fill = ink[row[x]];
      if (!fill) continue;
      ctx.fillStyle = fill;
      ctx.fillRect(offsetX + x, offsetY + y, 1, 1);
    }
  });
}

export function paintBot(
  identity: CrewThreadIdentity,
  mood: OrbitMood,
  eyesClosed: boolean,
  calm = false
): HTMLCanvasElement {
  const canvas = createCanvas(16, 16);
  const ctx = context(canvas);
  let { B, M, H } = identity.palette;
  if (mood === 'asleep') {
    [B, M, H] = [B, M, H].map((c) => mixHex(c, '#5c616b', 0.62));
  } else if (mood === 'failed') {
    B = mixHex(B, '#333338', 0.5);
    M = mixHex(M, '#26262b', 0.4);
    H = '#ff524d';
  } else if (calm) {
    [B, M, H] = [B, M, H].map((c) => mixHex(c, '#5c616b', 0.28));
  }
  for (const rect of CREW_BOT_DEFS[identity.botId].rects) {
    const isEye = rect.ink === 'H' && rect.y >= 4;
    ctx.fillStyle =
      rect.ink === 'V' || (isEye && eyesClosed) ? VOID : { B, M, H }[rect.ink];
    ctx.fillRect(rect.x, rect.y, rect.width, rect.height);
  }
  return canvas;
}

export function paintRoger(eyesClosed: boolean): HTMLCanvasElement {
  const canvas = createCanvas(16, 16);
  const ctx = context(canvas);
  const box = (rect: { x: number; y: number; width: number; height: number }, fill: string) => {
    ctx.fillStyle = fill;
    ctx.fillRect(rect.x, rect.y, rect.width, rect.height);
  };
  for (const rect of ROGER_APP_AVATAR_BODY_RECTS) box(rect, ROGER_APP_AVATAR_PALETTE[rect.ink]);
  for (const tip of ROGER_APP_AVATAR_ANTENNA_TIP_RECTS) box(tip, ROGER_APP_AVATAR_PALETTE.H);
  box(ROGER_APP_AVATAR_VISOR_CAVITY, VOID);
  if (!eyesClosed) box(ROGER_APP_AVATAR_VISOR_BAR, ROGER_APP_AVATAR_PALETTE.H);
  return canvas;
}

interface SignArt {
  rows: readonly string[];
  ink: Readonly<Record<string, string>>;
}

const SIGNS: Readonly<Record<OrbitSign | 'reply', SignArt>> = {
  plan: {
    rows: [
      'BBBBBBB..', 'BHHHHBB.', 'BHHHHBBB', 'BHHHHHHB', 'BHVVVVHB', 'BHHHHHHB',
      'BHVVVVHB', 'BHHHHHHB', 'BHVVVHHB', 'BHHHHHHB', 'BBBBBBBB'
    ],
    ink: { B: '#3fb950', H: '#e9fbec', V: VOID }
  },
  decision: {
    rows: [
      '.BBBBBB.', 'BBBBBBBB', 'BB....BB', '......BB', '....BBBB',
      '...BBBB.', '...BB...', '........', '...BB...', '...BB...'
    ],
    ink: { B: '#e6b93a' }
  },
  permission: {
    rows: [
      '..BBBB..', '.BB..BB.', '.BB..BB.', 'BBBBBBBB',
      'BBBVVBBB', 'BBBVVBBB', 'BBBVVBBB', 'BBBBBBBB'
    ],
    ink: { B: '#e5686c', V: VOID }
  },
  review: {
    rows: [
      'MBBBBBBBBBBB', 'MBBBBBBBBHBB', 'MBBBBBBBHHBB', 'MBBHBBBHHBBB', 'MBBHHBHHBBBB',
      'MBBBHHHBBBBB', 'MBBBBHBBBBBB', 'MBBBBBBBBBBB', 'M', 'M', 'M', 'M', 'M', 'M'
    ],
    ink: { B: '#7f8af2', M: '#ced2dc', H: '#ffffff' }
  },
  reply: {
    rows: [
      '.BBBBBBBBB.', 'BBBBBBBBBBB', 'BBVBBVBBVBB', 'BBVBBVBBVBB', 'BBBBBBBBBBB',
      '.BBBBBBBBB.', '..BBB......', '..BB.......', '..B........'
    ],
    ink: { B: '#ead292', V: VOID }
  }
};

export function signColor(sign: OrbitSign | 'reply'): string {
  return SIGNS[sign].ink.B;
}

export function paintSign(sign: OrbitSign | 'reply'): HTMLCanvasElement {
  const { rows, ink } = SIGNS[sign];
  const canvas = createCanvas(max(...rows.map((r) => r.length)), rows.length);
  drawRows(context(canvas), rows, ink);
  return canvas;
}

type Surface = 'forge' | 'land' | 'giant' | 'ice' | 'candy';
type Gear = 'mast' | 'hut' | 'tree' | 'twin' | 'dome';

export interface PlanetStyle {
  surface: Surface;
  palette: readonly string[];
  radius: number;
  gear: readonly (readonly [Gear, number])[];
  topGear: number;
  ringed: boolean;
}

function style(
  surface: Surface,
  radius: number,
  palette: readonly [string, string, string, ...string[]],
  gear: PlanetStyle['gear'],
  options: { topGear?: number; ringed?: boolean } = {}
): PlanetStyle {
  const [body, shade, light, ...extra] = palette;
  return {
    surface,
    radius,
    palette: [body, shade, light, VOID, ...extra],
    gear,
    topGear: options.topGear ?? 0,
    ringed: options.ringed ?? false
  };
}

const PLANET_STYLES: readonly PlanetStyle[] = [
  style('forge', 11, ['#bc5c15', '#7d3a12', '#ffb45e'], [['mast', 0.62], ['hut', 1.02]]),
  style('land', 15, ['#3fb950', '#267a34', '#a7f3b5', '#60a5fa', '#2c68b8', CLOUD], [['tree', 0.42], ['hut', 0.74], ['tree', 1.08]]),
  style('giant', 15, ['#7f8af2', '#515bc4', '#cfd4ff', '#a78bfa', '#6f4ec9'], [['twin', 0]], { topGear: 3, ringed: true }),
  style('ice', 12, ['#22d3ee', '#0e8ea3', '#b4f5ff', '#60d9ee'], [['dome', 0.5], ['mast', 1]]),
  style('candy', 11, ['#f472b6', '#b53f7d', '#fbcfe8', '#f9a8d4'], [['tree', 0.55], ['dome', 1.05]]),
  style('forge', 12, ['#b83c3c', '#7a2626', '#fecaca'], [['hut', 0.5], ['mast', 0.95]]),
  style('land', 13, ['#a3e635', '#629416', '#e0f9b5', '#2dd4bf', '#0f8c7d', CLOUD], [['hut', 0.45], ['tree', 0.8]]),
  style('giant', 13, ['#fb923c', '#bc5c15', '#fed7aa', '#ead292', '#d49a24'], [['twin', 0]], { topGear: 3 }),
  style('ice', 11, ['#a78bfa', '#6f4ec9', '#e4d8ff', '#c4b5fd'], [['mast', 0.45], ['dome', 0.95]]),
  style('candy', 12, ['#2dd4bf', '#0f8c7d', '#b5f5ec', '#7ee8dc'], [['dome', 0.5], ['tree', 1]])
];

export function planetStyle(index: number): PlanetStyle {
  return PLANET_STYLES[index % PLANET_STYLES.length];
}

const GIANT_BANDS = [0, 1, 4, 4, 0, 2, 4, 0, 5, 1, 0, 4, 5, 0, 2, 1, 0];
const CANDY_BANDS = [0, 0, 4, 1, 1, 4];

function wrap(value: number, size: number): number {
  return ((value % size) + size) % size;
}

function surfaceInk(surface: Surface, x: number, y: number, radius: number): number {
  switch (surface) {
    case 'land': {
      if (abs(y) > radius * 0.86) return 6;
      const n = noise(x * 0.17, y * 0.21, 4) * 0.7 + noise(x * 0.4, y * 0.4, 8) * 0.3;
      if (n > 0.66) return 2;
      if (n > 0.57) return 0;
      if (n > 0.52) return 1;
      return n > 0.45 ? 4 : 5;
    }
    case 'forge': {
      const n = noise(x * 0.23, y * 0.23, 3);
      if (abs(n - 0.5) < 0.045) return 2;
      if (n > 0.74) return 3;
      return n > 0.5 ? 0 : 1;
    }
    case 'giant': {
      if (hypot((wrap(x, 46) - 23) * 0.7, y - radius * 0.3) < 3) return 2;
      const band = floor((y + radius + noise(x * 0.12, y * 0.2, 1) * 3.2) / 2.1);
      return GIANT_BANDS[band % GIANT_BANDS.length];
    }
    case 'ice': {
      const n = noise(x * 0.21, y * 0.21, 6);
      if (abs(n - 0.45) < 0.035) return 1;
      if (n > 0.55) return 2;
      return n > 0.4 ? 0 : 4;
    }
    case 'candy':
      return CANDY_BANDS[wrap(floor((y + x * 0.45) / 2), CANDY_BANDS.length)];
  }
}

const GEAR: Readonly<Record<Gear, readonly string[]>> = {
  mast: ['.HH.', '.HH.', '..B.', '..B.', '..B.'],
  hut: ['...H..', '..BBB.', '.BBBBB', '.BVHVB', '.BBBBB'],
  tree: ['..H..', '.HBB.', '.BBBM', '.BBMM', '...M.'],
  twin: ['HH.....HH', 'HH.....HH', '.B.....B.', '..B...B..'],
  dome: ['...HH...', '..HHBB..', '.BBBBBB.', 'MBVBBVBM']
};

const PLANET_PAD = 14;
const RING_PAD = 6;

export interface PlanetLight {
  /** why: in eighths, so small moves don't repaint the planet. */
  x: number;
  y: number;
  lamps: number;
}

export function createPlanetCanvas(planet: PlanetStyle): HTMLCanvasElement {
  const size = planet.radius * 2 + 1 + PLANET_PAD * 2;
  return createCanvas(size, size);
}

export function paintPlanet(
  canvas: HTMLCanvasElement,
  planet: PlanetStyle,
  spin: number,
  light: PlanetLight
): void {
  const { radius: R, palette, surface } = planet;
  const ctx = context(canvas);
  const origin = R + PLANET_PAD;
  const slide = floor(spin);
  const cloudSlide = floor(spin * 1.7);
  ctx.clearRect(0, 0, canvas.width, canvas.height);

  for (let y = -R; y <= R; y++) {
    for (let x = -R; x <= R; x++) {
      const distance = hypot(x, y);
      if (distance > R + 0.35) continue;
      const day = (x * light.x + y * light.y) / R;
      const grain = dither(x + R, y + R);
      const isRim = day > 0.45 && hypot(x + light.x * 1.7, y + light.y * 1.7) > R + 0.2;
      const isCloud =
        surface === 'land' &&
        abs(y) < R * 0.72 &&
        noise((x + cloudSlide) * 0.17, y * 0.62, 21) > 0.7;

      let fill = isCloud ? CLOUD : palette[surfaceInk(surface, x + slide, y, R)];
      if (isRim) fill = mixHex(fill, '#ffffff', 0.42);
      else if (day < -0.42 - grain * 0.16) fill = mixHex(fill, NIGHT, 0.62);
      else if (day < 0.02 - grain * 0.3) fill = mixHex(fill, NIGHT, 0.34);

      const hasLamp =
        !isCloud && day < 0.1 && distance < R - 1 && noiseAt(x + slide, y, 5) < light.lamps * 0.022;
      ctx.fillStyle = hasLamp ? LAMP : fill;
      ctx.fillRect(origin + x, origin + y, 1, 1);
    }
  }

  for (const [gear, angle] of planet.gear) {
    const rows = GEAR[gear];
    const isLandHut = surface === 'land' && gear === 'hut';
    drawRows(
      ctx,
      rows,
      {
        B: isLandHut ? '#a7adb6' : palette[0],
        M: isLandHut ? '#6b717c' : palette[1],
        H: gear === 'hut' ? LAMP : palette[2],
        V: VOID
      },
      origin + round(sin(angle) * R) - (rows[0].length >> 1),
      origin - round(cos(angle) * R) - rows.length + 2
    );
  }
}

export function paintRing(planet: PlanetStyle, half: 'back' | 'front'): HTMLCanvasElement {
  const { radius: R, palette } = planet;
  const height = R * 2 + 1 + PLANET_PAD * 2;
  const canvas = createCanvas(height + RING_PAD * 2, height);
  const ctx = context(canvas);
  const reach = canvas.width >> 1;
  for (let y = -PLANET_PAD; y <= PLANET_PAD; y++) {
    for (let x = -reach; x <= reach; x++) {
      const across = y + x * 0.2;
      const distance = hypot(x, across / 0.24);
      if (across >= 0 !== (half === 'front')) continue;
      if (distance < R + 3.5 || distance > reach - 1) continue;
      if (abs(distance - R - 7.6) < 0.9 || noiseAt(x, y, 2) < 0.07) continue;
      const ink = distance > R + 8 ? 1 : distance > R + 5.4 ? 4 : 2;
      ctx.fillStyle = mixHex(palette[ink], NIGHT, half === 'front' ? 0.04 : 0.34);
      ctx.fillRect(reach + x, R + PLANET_PAD + y, 1, 1);
    }
  }
  return canvas;
}

export function paintShadow(): HTMLCanvasElement {
  const canvas = createCanvas(28, 10);
  const ctx = context(canvas);
  for (let y = 0; y < 10; y++) {
    for (let x = 0; x < 28; x++) {
      const d = hypot((x - 13.5) / 14, (y - 4.5) / 5);
      if (d >= 1) continue;
      ctx.fillStyle = `rgba(3, 4, 9, ${d < 0.5 ? 0.62 : d < 0.76 ? 0.42 : 0.2})`;
      ctx.fillRect(x, y, 1, 1);
    }
  }
  return canvas;
}

export const FLOOR_HALF = 170;
export const FLOOR_REACH = 1.2;

export function paintFloor(light: boolean): HTMLCanvasElement {
  const halfHeight = ceil(FLOOR_HALF * ORBIT_TILT);
  const canvas = createCanvas(FLOOR_HALF * 2, halfHeight * 2);
  const ctx = context(canvas);
  const bands = light
    ? ['#dde1eb', '#d5dae7', '#ccd2e2', '#c2c9dd']
    : ['#131620', '#191d2a', '#202536', '#283047'];
  for (let y = 0; y < halfHeight * 2; y++) {
    for (let x = 0; x < FLOOR_HALF * 2; x++) {
      const q =
        (hypot(x - FLOOR_HALF + 0.5, (y - halfHeight + 0.5) / ORBIT_TILT) / FLOOR_HALF) *
        FLOOR_REACH;
      if (q >= FLOOR_REACH) continue;
      const grain = dither(x, y);
      if (q > 1.13 && grain > (FLOOR_REACH - q) / 0.07) continue;
      const band = clamp(((FLOOR_REACH - q) / FLOOR_REACH) * 4 + (grain - 0.5) * 0.55, 0, 3.99);
      const warmth = floor(((0.44 - q) / 0.44) * 4 + grain) / 4;
      const fill = bands[floor(band)];
      ctx.fillStyle =
        warmth > 0
          ? mixHex(fill, ROGER_APP_AVATAR_PALETTE.G, warmth * (light ? 0.55 : 0.42))
          : fill;
      ctx.fillRect(x, y, 1, 1);
    }
  }
  return canvas;
}

export const HAZE_WIDTH = 300;
export const HAZE_HEIGHT = 190;

export function paintHaze(light: boolean): HTMLCanvasElement {
  const canvas = createCanvas(HAZE_WIDTH, HAZE_HEIGHT);
  const ctx = context(canvas);
  const fills = light ? ['#e3e6f0', '#dce0ee'] : ['#10121a', '#141724'];
  for (let y = 0; y < HAZE_HEIGHT; y++) {
    for (let x = 0; x < HAZE_WIDTH; x++) {
      const n = noise(x * 0.018, y * 0.026, 3) * 0.65 + noise(x * 0.05, y * 0.06, 9) * 0.35;
      const level = floor((n - 0.5) * 9 + dither(x, y));
      if (level <= 0) continue;
      ctx.fillStyle = fills[min(1, level - 1)];
      ctx.fillRect(x, y, 1, 1);
    }
  }
  return canvas;
}

const ROCKS: readonly (readonly string[])[] = [
  ['.BB.', 'BHBB', 'BBBM', '.MM.'],
  ['.BB', 'BBM', '.M.'],
  ['BB', 'BM'],
  ['.BBB.', 'BHHBB', 'BBBBM', 'BBMMM', '.MMM.']
];

export function paintRocks(light: boolean): HTMLCanvasElement[] {
  const ink = light
    ? { B: '#a4abbd', M: '#868da1', H: '#c3c9d8' }
    : { B: '#4a4d5b', M: '#30323d', H: '#6a6e80' };
  return ROCKS.map((rows) => {
    const canvas = createCanvas(rows[0].length, rows.length);
    drawRows(context(canvas), rows, ink);
    return canvas;
  });
}
