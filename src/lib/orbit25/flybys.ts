import { clamp, context, createCanvas, dither, drawRows, lerp, noiseAt } from './art';

const { sin, cos, min, max, abs, hypot, floor, ceil, round, PI } = Math;

export type FlybyKind =
  | 'star'
  | 'comet'
  | 'satellite'
  | 'courier'
  | 'rocket'
  | 'hauler'
  | 'saucer'
  | 'whale'
  | 'duck';

export type FlybySet = 'sky' | 'ships' | 'oddities';

/** why: `sky` hides behind the floor disc; `over` floats above the floor but behind every planet and bot. */
export type FlybyLane = 'sky' | 'over';

type FlybyInk = Readonly<Record<string, string>>;

interface FlybyArt {
  frames: readonly (readonly string[])[];
  frameSeconds: number;
  dark: FlybyInk;
  light: FlybyInk;
}

interface FlybyTrail {
  portFromCentre: readonly [number, number];
  count: number;
  everySeconds: number;
  size: number;
  dark: readonly string[];
  light: readonly string[];
}

export interface FlybySpec {
  label: string;
  set: FlybySet;
  lane: FlybyLane;
  weight: number;
  pixelsPerSecond: number;
  pixel: number;
  alpha: number;
  bob: { height: number; seconds: number };
  art: FlybyArt | null;
  trail: FlybyTrail | null;
}

const LAMP_OFF = '#6b5f45';
const HULL_DARK = { B: '#7d8499', M: '#535a6e', H: '#b4bacb', D: '#3a4050', V: '#151619' };
const HULL_LIGHT = { B: '#8d95aa', M: '#69718a', H: '#f6f7fb', D: '#565d73', V: '#151619' };

const SATELLITE_TOP = '..........L..........';
const satelliteFrame = (tip: string): string[] => [
  tip,
  '..........M..........',
  'PPPPPPP..HBB..PPPPPPP',
  'PQPPQPP..BBBM.PPQPPQP',
  'QQQQQQQMMBVBMMQQQQQQQ',
  'PQPPQPP..BBBM.PPQPPQP',
  'PPPPPPP..MMM..PPPPPPP',
  '........HHHHH........',
  '.........HMH.........'
];

const COURIER_ROWS = [
  '..AA..................',
  '..ABB.................',
  '..ABBB...HHHHHH.......',
  '.MBBBBHHHBBBBBBHH.....',
  'VMBBBBBBBBVVVVVVBHH...',
  'VMBBBBBBBBVGGGGVBBBHH.',
  'VMBAAAABBBVVVVVVBBBBBB',
  '.MMMMMMMBBBBBBBBBBMMM.',
  '...MBBMMMMMMMMMMMM....',
  '....MMM...............'
];

const ROCKET_ROWS = [
  '................AA',
  '.............AAAA.',
  '...........HAAAAD.',
  '..........HBBAADD.',
  '.........HBBBBDD..',
  '........HVVVBBM...',
  '.......HVVGVVMM...',
  '......HBVGGVMM....',
  '..AAAHHBVVVVM.....',
  '.AAAAHBBBVVMM.....',
  'AAAAHAABBBMM......',
  'AA..HBAABMM.......',
  '....VBBAADD.......',
  '....VVBMMDD.......',
  '......VVDDD.......',
  '........DDD.......',
  '........DD........'
];

const HAULER_ROWS = [
  '.................................HHHHHH......',
  'PPPPPPPPP..QQQQQQQQQ..RRRRRRRRR..HBBBBBHH....',
  'PDPDPDPDP..QDQDQDQDQ..RDRDRDRDR..BBBVVVVBH...',
  'PDPDPDPDP..QDQDQDQDQ..RDRDRDRDR..BBBVGGVBBHH.',
  'PDPDPDPDPMMQDQDQDQDQMMRDRDRDRDRMMBBBVVVVBBBBB',
  'PDPDPDPDP..QDQDQDQDQ..RDRDRDRDR..BBBBBBBBBMM.',
  'PPPPPPPPP..QQQQQQQQQ..RRRRRRRRR.VMMMMMMMMM...',
  '.DD...DD....DD...DD....DD...DD..VMDD...DD....'
];

const saucerFrame = (lamps: string): string[] => [
  '.......HHHHH.......',
  '......HVVVVVH......',
  '.....HVVGVGVVH.....',
  '.....BVVVVVVVB.....',
  '..HHHHHHHHHHHHHHH..',
  'HBBBBBBBBBBBBBBBBBH',
  lamps,
  '..MMMMMMMMMMMMMMM..',
  '......DDDDDDD......'
];

const WHALE_BODY = [
  '...BB...HHBBBBSBBBBBBBBH..',
  '...BBB.HBBBBBBBBBBSBBBBBH.',
  '....BBBBBBSBBBBBBBBBBBBBBB',
  '....BBBBBBBBBBSBBBBBBBVBBB',
  '.....BBBSBBBBBBBBBBBBBVBBB',
  '......MBBBBSBBBBBBBBBBBMMM',
  '.......MMBBBBBMMWWWWWWWWW.',
  '.........MMMBBBMMWMWMWMW..',
  '............MBBBMMMMMM....',
  '.............MMM..........'
];

const DUCK_ROWS = [
  '........HHHH...',
  '.......HBBBBB..',
  '.......BBBVBB..',
  '.......BBBBBOOO',
  '.......BBBBBOO.',
  'B.......BBBB...',
  'BB....HHBBBBB..',
  'BBBHHHBBBBBBBB.',
  'BBBBBMMMMBBBBB.',
  '.BBBBBMMMBBBBB.',
  '.MBBBBBBBBBBBM.',
  '..MMBBBBBBBMM..',
  '....MMMMMMM....'
];

const NO_BOB = { height: 0, seconds: 1 };

export const FLYBYS: Readonly<Record<FlybyKind, FlybySpec>> = {
  star: {
    label: 'Shooting star',
    set: 'sky',
    lane: 'sky',
    weight: 34,
    pixelsPerSecond: 330,
    pixel: 1.5,
    alpha: 0.9,
    bob: NO_BOB,
    art: null,
    trail: null
  },
  comet: {
    label: 'Comet',
    set: 'sky',
    lane: 'over',
    weight: 10,
    pixelsPerSecond: 34,
    pixel: 1.5,
    alpha: 0.8,
    bob: NO_BOB,
    art: null,
    trail: null
  },
  satellite: {
    label: 'Satellite',
    set: 'sky',
    lane: 'over',
    weight: 14,
    pixelsPerSecond: 26,
    pixel: 1.25,
    alpha: 0.75,
    bob: NO_BOB,
    art: {
      frames: [satelliteFrame(SATELLITE_TOP), satelliteFrame(SATELLITE_TOP.replace('L', 'O'))],
      frameSeconds: 1.1,
      dark: { ...HULL_DARK, P: '#46587c', Q: '#33415e', L: '#d9b277', O: LAMP_OFF },
      light: { ...HULL_LIGHT, P: '#7d92bb', Q: '#61759e', L: '#c98a2b', O: '#a59b86' }
    },
    trail: null
  },
  courier: {
    label: 'Courier',
    set: 'ships',
    lane: 'over',
    weight: 13,
    pixelsPerSecond: 62,
    pixel: 1.4,
    alpha: 0.85,
    bob: { height: 2, seconds: 3.4 },
    art: {
      frames: [COURIER_ROWS],
      frameSeconds: 1,
      dark: { ...HULL_DARK, A: '#4f8f95', G: '#d49a24' },
      light: { ...HULL_LIGHT, A: '#4f9aa1', G: '#ead292' }
    },
    trail: {
      portFromCentre: [-11, 0.5],
      count: 9,
      everySeconds: 0.17,
      size: 1.8,
      dark: ['#6fb3b8', '#4f8f95', '#3d5f6b'],
      light: ['#5fa7ae', '#83b5bd', '#a7bcc8']
    }
  },
  rocket: {
    label: 'Rocket',
    set: 'ships',
    lane: 'over',
    weight: 10,
    pixelsPerSecond: 92,
    pixel: 1.4,
    alpha: 0.85,
    bob: NO_BOB,
    art: {
      frames: [ROCKET_ROWS],
      frameSeconds: 1,
      dark: { ...HULL_DARK, B: '#9aa0b2', H: '#cdd1dd', A: '#a5604a', D: '#6d4038', G: '#d49a24' },
      light: { ...HULL_LIGHT, B: '#c3c8d6', A: '#b96f57', D: '#8a5145', G: '#ead292' }
    },
    trail: {
      portFromCentre: [-5.5, 6],
      count: 13,
      everySeconds: 0.09,
      size: 2.6,
      dark: ['#e0a868', '#a8765a', '#5d5f6c', '#434654'],
      light: ['#d08d4a', '#c3a08c', '#a9aebf', '#bcc1cf']
    }
  },
  hauler: {
    label: 'Long hauler',
    set: 'ships',
    lane: 'over',
    weight: 7,
    pixelsPerSecond: 30,
    pixel: 1.3,
    alpha: 0.8,
    bob: { height: 1, seconds: 5 },
    art: {
      frames: [HAULER_ROWS],
      frameSeconds: 1,
      dark: { ...HULL_DARK, P: '#7a5a48', Q: '#4a6f78', R: '#645d86', G: '#d49a24' },
      light: { ...HULL_LIGHT, P: '#b08d78', Q: '#7fa5ad', R: '#968fb8', G: '#ead292' }
    },
    trail: {
      portFromCentre: [-24, 0],
      count: 5,
      everySeconds: 0.5,
      size: 1.4,
      dark: ['#5d6478', '#474d5f'],
      light: ['#9aa2b8', '#b3b9ca']
    }
  },
  saucer: {
    label: 'Saucer',
    set: 'oddities',
    lane: 'over',
    weight: 6,
    pixelsPerSecond: 78,
    pixel: 1.35,
    alpha: 0.85,
    bob: { height: 4, seconds: 1.9 },
    art: {
      frames: [
        saucerFrame('MBLBBBOBBBLBBBOBBBM'),
        saucerFrame('MBOBBBLBBBOBBBLBBBM')
      ],
      frameSeconds: 0.45,
      dark: { ...HULL_DARK, G: '#8fc7b4', L: '#8fc7b4', O: '#46655f' },
      light: { ...HULL_LIGHT, G: '#a8e0cd', L: '#e4fff6', O: '#6d9488' }
    },
    trail: null
  },
  whale: {
    label: 'Star whale',
    set: 'oddities',
    lane: 'over',
    weight: 2,
    pixelsPerSecond: 24,
    pixel: 2.1,
    alpha: 0.75,
    bob: { height: 5, seconds: 7 },
    art: {
      frames: [
        ['.BB..BB...................', '..BBBB.......HHHHHHH......', '...BB.....HHHBBBBBBBHHH...', ...WHALE_BODY],
        ['..........................', 'BB..BB.......HHHHHHH......', '.BBBBB....HHHBBBBBBBHHH...', ...WHALE_BODY]
      ],
      frameSeconds: 1.75,
      dark: { B: '#3f4d6e', M: '#2f3a56', H: '#5f7096', S: '#a9b6d4', W: '#8792ad', V: '#0d0e11' },
      light: { B: '#8291b3', M: '#6b7a9d', H: '#a9b5d0', S: '#eef2fb', W: '#dbe1ee', V: '#151619' }
    },
    trail: {
      portFromCentre: [-10, -4],
      count: 7,
      everySeconds: 1.1,
      size: 0.9,
      dark: ['#a9b6d4', '#6d7a9b', '#4d5975'],
      light: ['#8291b3', '#a3afc9', '#b9c2d6']
    }
  },
  duck: {
    label: 'Lost rubber duck',
    set: 'oddities',
    lane: 'over',
    weight: 4,
    pixelsPerSecond: 22,
    pixel: 1.35,
    alpha: 0.8,
    bob: { height: 6, seconds: 4.6 },
    art: {
      frames: [DUCK_ROWS],
      frameSeconds: 1,
      dark: { B: '#b59a5c', M: '#836c3e', H: '#d8c490', O: '#a8694a', V: '#151619' },
      light: { B: '#d9bc78', M: '#b0934f', H: '#f3e3b8', O: '#c27b56', V: '#151619' }
    },
    trail: null
  }
};

export const FLYBY_KINDS: readonly FlybyKind[] = [
  'star',
  'comet',
  'satellite',
  'courier',
  'rocket',
  'hauler',
  'saucer',
  'whale',
  'duck'
];

/** why: the light orbit style is the calm one, so only sky pieces may pass there. */
const QUIET_KINDS: readonly FlybyKind[] = ['star', 'comet', 'satellite'];

export function paintFlybySprite(
  kind: FlybyKind,
  frame: number,
  light: boolean,
  flipped = false
): HTMLCanvasElement | null {
  const { art } = FLYBYS[kind];
  if (!art) return null;
  const rows = art.frames[frame % art.frames.length];
  const width = max(...rows.map((r) => r.length));
  const canvas = createCanvas(width, rows.length);
  const facing = flipped
    ? rows.map((r) => [...r.padEnd(width, '.')].reverse().join(''))
    : rows;
  drawRows(context(canvas), facing, light ? art.light : art.dark);
  return canvas;
}

export interface FlybyPoint {
  x: number;
  y: number;
}

export interface FlybyScene {
  width: number;
  height: number;
  insetLeft: number;
  insetRight: number;
  centerX: number;
  centerY: number;
  floorHalfWidth: number;
  floorHalfHeight: number;
  unit: number;
  isQuiet: boolean;
  waiting: readonly FlybyPoint[];
  isHeld: boolean;
}

export interface Flyby {
  kind: FlybyKind;
  from: FlybyPoint;
  to: FlybyPoint;
  bend: number;
  seconds: number;
  unit: number;
  direction: 1 | -1;
}

type Random = () => number;

export function flybyPose(flyby: Flyby, age: number): FlybyPoint {
  const { from, to, kind, unit } = flyby;
  const { bob } = FLYBYS[kind];
  const t = age / flyby.seconds;
  const k = kind === 'saucer' ? saucerProgress(t) : t;
  return {
    x: lerp(from.x, to.x, k),
    y:
      lerp(from.y, to.y, k) -
      sin(PI * k) * flyby.bend +
      sin((age / bob.seconds) * PI * 2) * bob.height * unit
  };
}

/** why: a saucer that glides in, stops for a look and darts away reads as a character, not traffic. */
function saucerProgress(t: number): number {
  if (t < 0.4) return 0.42 * (1 - (1 - t / 0.4) ** 2);
  if (t < 0.72) return 0.42 + (t - 0.4) * 0.03;
  return 0.4296 + 0.5704 * ((t - 0.72) / 0.28) ** 2.4;
}

function route(kind: FlybyKind, scene: FlybyScene, random: Random): Pick<Flyby, 'from' | 'to' | 'bend'> {
  const { width, height, unit } = scene;
  const left = scene.insetLeft;
  const right = width - scene.insetRight;
  const span = right - left;
  const isRightward = random() < 0.5;
  const cross = (y0: number, y1: number, bend: number) => {
    const margin = 70 * unit;
    return {
      from: { x: isRightward ? left - margin : right + margin, y: y0 },
      to: { x: isRightward ? right + margin : left - margin, y: y1 },
      bend
    };
  };

  switch (kind) {
    case 'star': {
      const length = (210 + random() * 130) * unit;
      const slope = 0.32 + random() * 0.3;
      const x = left + random() * span;
      const y = random() * height * 0.55;
      const run = (isRightward ? 1 : -1) * cos(slope) * length;
      return { from: { x, y }, to: { x: x + run, y: y + sin(slope) * length }, bend: 0 };
    }
    case 'comet': {
      const y = height * (0.16 + random() * 0.1);
      return cross(y, y + height * 0.06, height * 0.14);
    }
    case 'rocket': {
      const margin = 50 * unit;
      const y = height * (0.55 + random() * 0.4);
      const rise = y + margin;
      const x = isRightward ? left - margin + random() * span * 0.4 : right + margin - random() * span * 0.4;
      const isInside = x > left && x < right;
      const from = isInside ? { x, y: height + margin } : { x, y };
      const climb = isInside ? height + margin * 2 : rise;
      return { from, to: { x: x + (isRightward ? climb : -climb), y: from.y - climb }, bend: 0 };
    }
    default: {
      const isLow = random() < 0.3;
      const y = height * (isLow ? 0.78 + random() * 0.1 : 0.1 + random() * 0.24);
      return cross(y, y + (random() - 0.5) * height * 0.1, (isLow ? -1 : 1) * height * 0.03);
    }
  }
}

function isOverFloor(point: FlybyPoint, scene: FlybyScene): boolean {
  if (!scene.floorHalfWidth || !scene.floorHalfHeight) return false;
  return hypot((point.x - scene.centerX) / scene.floorHalfWidth, (point.y - scene.centerY) / scene.floorHalfHeight) < 1;
}

const SAMPLES = Array.from({ length: 41 }, (_, i) => i / 40);

function clearanceOf(kind: FlybyKind, unit: number): number {
  const { art, pixel } = FLYBYS[kind];
  return (52 + (art ? (art.frames[0][0].length * pixel) / 2 : 0)) * unit;
}

export function planFlyby(kind: FlybyKind, scene: FlybyScene, random: Random = Math.random): Flyby | null {
  const spec = FLYBYS[kind];
  const clearance = clearanceOf(kind, scene.unit);
  let best: { flyby: Flyby; score: number } | null = null;

  for (let attempt = 0; attempt < 24; attempt++) {
    const path = route(kind, scene, random);
    const length = hypot(path.to.x - path.from.x, path.to.y - path.from.y);
    const flyby: Flyby = {
      ...path,
      kind,
      seconds: length / (spec.pixelsPerSecond * scene.unit),
      unit: scene.unit,
      direction: path.to.x >= path.from.x ? 1 : -1
    };
    const points = SAMPLES.map((t) => flybyPose(flyby, t * flyby.seconds));
    const nearest = min(
      Infinity,
      ...points.flatMap((p) => scene.waiting.map((w) => hypot(p.x - w.x, p.y - w.y)))
    );
    if (nearest < clearance) continue;
    const inView = points.filter(
      (p) =>
        p.x > scene.insetLeft &&
        p.x < scene.width - scene.insetRight &&
        p.y > 0 &&
        p.y < scene.height &&
        (spec.lane === 'over' || !isOverFloor(p, scene))
    ).length;
    const score = inView / points.length + random() * 0.35;
    if (!best || score > best.score) best = { flyby, score };
  }
  return best?.flyby ?? null;
}

export function pickFlybyKind(kinds: readonly FlybyKind[], random: Random = Math.random): FlybyKind {
  let ticket = random() * kinds.reduce((sum, kind) => sum + FLYBYS[kind].weight, 0);
  for (const kind of kinds) {
    ticket -= FLYBYS[kind].weight;
    if (ticket <= 0) return kind;
  }
  return kinds[kinds.length - 1];
}

export interface FlybyBrush {
  stamp: (image: HTMLCanvasElement, x: number, y: number, pixel: number, alpha: number) => void;
  dot: (x: number, y: number, size: number, color: string, alpha: number) => void;
}

const sprites = new Map<string, HTMLCanvasElement | null>();

function spriteOf(kind: FlybyKind, frame: number, light: boolean, flipped: boolean): HTMLCanvasElement | null {
  const key = `${kind}:${frame}:${light}:${flipped}`;
  if (!sprites.has(key)) sprites.set(key, paintFlybySprite(kind, frame, light, flipped));
  return sprites.get(key) ?? null;
}

export function drawFlyby(
  brush: FlybyBrush,
  flyby: Flyby,
  age: number,
  scene: Pick<FlybyScene, 'centerX' | 'centerY'>,
  light: boolean,
  strength = 1
): void {
  const spec = FLYBYS[flyby.kind];
  const alpha = spec.alpha * strength;
  if (flyby.kind === 'star') return drawStar(brush, flyby, age, light, alpha);
  if (flyby.kind === 'comet') return drawComet(brush, flyby, age, scene, light, alpha);

  const pixel = spec.pixel * flyby.unit;
  if (spec.trail) drawTrail(brush, flyby, spec.trail, age, light, alpha, pixel);
  const at = flybyPose(flyby, age);
  if (!spec.art) return;
  const frame = floor(age / spec.art.frameSeconds) % spec.art.frames.length;
  const image = spriteOf(flyby.kind, frame, light, flyby.direction < 0);
  if (image) brush.stamp(image, at.x, at.y, pixel, alpha);
}

function drawTrail(
  brush: FlybyBrush,
  flyby: Flyby,
  trail: FlybyTrail,
  age: number,
  light: boolean,
  alpha: number,
  pixel: number
): void {
  const colors = light ? trail.light : trail.dark;
  const newest = floor(age / trail.everySeconds);
  for (let i = 0; i < trail.count; i++) {
    const puff = newest - i;
    if (puff < 0) return;
    const born = puff * trail.everySeconds;
    const k = (age - born) / (trail.count * trail.everySeconds);
    if (k >= 1) continue;
    const at = flybyPose(flyby, born);
    const drift = (noiseAt(puff, 3) - 0.5) * k * 5 * pixel;
    brush.dot(
      at.x + trail.portFromCentre[0] * pixel * flyby.direction,
      at.y + trail.portFromCentre[1] * pixel + drift,
      max(1.5, trail.size * pixel * (1 - k * 0.6)),
      colors[min(colors.length - 1, floor(k * colors.length))],
      (alpha * ceil((1 - k) * 4)) / 5
    );
  }
}

function drawStar(brush: FlybyBrush, flyby: Flyby, age: number, light: boolean, alpha: number): void {
  const t = clamp(age / flyby.seconds, 0, 1);
  const fade = ceil(min(1, t * 6, (1 - t) * 3) * 4) / 4;
  const head = flybyPose(flyby, age);
  const size = FLYBYS.star.pixel * flyby.unit;
  const reach = hypot(flyby.to.x - flyby.from.x, flyby.to.y - flyby.from.y);
  const stepX = ((flyby.to.x - flyby.from.x) / reach) * size;
  const stepY = ((flyby.to.y - flyby.from.y) / reach) * size;
  const count = round(min(t * reach, 95 * flyby.unit) / size);
  const colors = light ? ['#6d7690', '#8790a8', '#a9b0c4'] : ['#f2ead2', '#c6cbdb', '#7c8296'];
  for (let i = count; i > 0; i--) {
    const k = i / count;
    if (k > 0.5 && dither(i, 1) < (k - 0.5) * 1.3) continue;
    brush.dot(
      head.x - stepX * i,
      head.y - stepY * i,
      k < 0.25 ? size : size * 0.75,
      colors[min(2, floor(k * 3))],
      alpha * fade * (ceil((1 - k) * 5) / 5)
    );
  }
  brush.dot(head.x, head.y, size * 1.8, colors[0], alpha * fade);
}

/** why: Roger is this system's sun, so a comet's tail streams away from him rather than behind it. */
function drawComet(
  brush: FlybyBrush,
  flyby: Flyby,
  age: number,
  scene: Pick<FlybyScene, 'centerX' | 'centerY'>,
  light: boolean,
  alpha: number
): void {
  const at = flybyPose(flyby, age);
  const size = FLYBYS.comet.pixel * flyby.unit;
  const away = hypot(at.x - scene.centerX, at.y - scene.centerY) || 1;
  const wind = { x: (at.x - scene.centerX) / away, y: (at.y - scene.centerY) / away };
  const lag = { x: -flyby.direction * 0.85, y: -0.1 };
  const pull = hypot(wind.x + lag.x, wind.y + lag.y) || 1;
  const tail = { x: (wind.x + lag.x) / pull, y: (wind.y + lag.y) / pull };
  const colors = light ? ['#7f8fae', '#9aa8c2', '#b4bfd3'] : ['#b9d3e6', '#6f8ca8', '#43546b'];
  const flicker = floor(age * 3);
  for (let i = 2; i < 40; i++) {
    const k = i / 40;
    const spread = 1 + k * 4.5;
    for (let j = -ceil(spread); j <= ceil(spread); j++) {
      const isOutside = abs(j) > spread;
      if (isOutside || noiseAt(i - flicker, j, 11) < 0.25 + k * 0.65) continue;
      brush.dot(
        at.x + (tail.x * i - tail.y * j) * size,
        at.y + (tail.y * i + tail.x * j) * size,
        size,
        colors[min(2, floor(k * 2.4 + abs(j) / 5))],
        alpha * (ceil((1 - k) * 4) / 4)
      );
    }
  }
  const core = light ? '#66758f' : '#e6f0f6';
  for (const [dx, dy] of [[-2, 0], [2, 0], [0, -2], [0, 2]]) {
    for (const side of [-1, 0, 1]) {
      brush.dot(at.x + (dx || side) * size, at.y + (dy || side) * size, size, colors[1], alpha * 0.6);
    }
  }
  brush.dot(at.x, at.y, size * 3, core, alpha);
}

export interface FlybyPacing {
  firstSeconds: readonly [number, number];
  gapSeconds: readonly [number, number];
  quietGapScale: number;
  waitingGapScale: number;
  waitingStrength: number;
  heldStrength: number;
  nearWaitingStrength: number;
}

export const FLYBY_PACING: FlybyPacing = {
  firstSeconds: [10, 20],
  gapSeconds: [25, 70],
  quietGapScale: 2.5,
  waitingGapScale: 1.6,
  waitingStrength: 0.8,
  heldStrength: 0.35,
  nearWaitingStrength: 0.12
};

export class FlybyTraffic {
  private current: Flyby | null = null;
  private age = 0;
  private strength = 1;
  private wait: number;

  constructor(
    private readonly kinds: readonly FlybyKind[] = FLYBY_KINDS,
    private readonly pacing: FlybyPacing = FLYBY_PACING,
    private readonly random: Random = Math.random
  ) {
    this.wait = this.between(pacing.firstSeconds);
  }

  get active(): FlybyKind | null {
    return this.current?.kind ?? null;
  }

  /** why: a shooting star judders at the orbit's drift frame rate, so it needs every display frame. */
  get needsEveryFrame(): boolean {
    return this.current?.kind === 'star';
  }

  step(dt: number, scene: FlybyScene): void {
    const calm = scene.waiting.length ? this.pacing.waitingStrength : 1;
    const usual = scene.isHeld ? this.pacing.heldStrength : calm;
    const target = this.isNearWaiting(scene) ? this.pacing.nearWaitingStrength : usual;
    this.strength += (target - this.strength) * min(1, dt * 4);

    if (this.current) {
      this.age += dt;
      if (this.age < this.current.seconds) return;
      this.current = null;
      this.wait =
        this.between(this.pacing.gapSeconds) *
        (scene.isQuiet ? this.pacing.quietGapScale : 1) *
        (scene.waiting.length ? this.pacing.waitingGapScale : 1);
      return;
    }
    if (scene.isHeld) return;
    this.wait -= dt;
    if (this.wait > 0) return;
    const allowed = scene.isQuiet ? this.kinds.filter((k) => QUIET_KINDS.includes(k)) : this.kinds;
    if (!allowed.length || !this.send(pickFlybyKind(allowed, this.random), scene)) {
      this.wait = this.between(this.pacing.gapSeconds) / 4;
    }
  }

  send(kind: FlybyKind, scene: FlybyScene): boolean {
    const flyby = planFlyby(kind, scene, this.random);
    if (!flyby) return false;
    this.current = flyby;
    this.age = 0;
    return true;
  }

  draw(lane: FlybyLane, brush: FlybyBrush, scene: FlybyScene, light: boolean): void {
    if (!this.current || FLYBYS[this.current.kind].lane !== lane) return;
    drawFlyby(brush, this.current, this.age, scene, light, this.strength);
  }

  /** why: planets keep turning during a slow pass, so a route that started clear can drift near a waiting bot. */
  private isNearWaiting(scene: FlybyScene): boolean {
    if (!this.current) return false;
    const { kind, unit } = this.current;
    const at = flybyPose(this.current, this.age);
    return scene.waiting.some((w) => hypot(at.x - w.x, at.y - w.y) < clearanceOf(kind, unit));
  }

  private between([lo, hi]: readonly [number, number]): number {
    return lerp(lo, hi, this.random());
  }
}
