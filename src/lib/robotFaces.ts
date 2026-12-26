import {
  ROBOT_SPRITE_DEFS,
  ROBOT_SPRITE_ORDER,
  type CrewBotPalette,
  type RobotSpriteId,
  type SpriteInk,
  type SpriteRect
} from './orchestratorCrew';
import type { OrchTaskStatus } from './types';

export type RobotFaceState =
  | 'idle'
  | 'starting'
  | 'working'
  | 'needs_you'
  | 'review'
  | 'done'
  | 'failed'
  | 'asleep'
  | 'roger_that';

export const ROBOT_TICK_MS = 180;
export const ROBOT_WORKING_BEAT = 16;
export const ROBOT_STARTING_STEPS = 22;
export const IDLE_BLINK_PERIOD = 56;
export const IDLE_LIFT_PERIOD = 64;
export const NEEDS_YOU_PERIOD = 18;
export const FAILED_BLINK_PERIOD = 33;
export const ROGER_NOD_STEPS = [0, 1, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0] as const;
export const ROGER_NOD_TICKS = ROGER_NOD_STEPS.length;

const SIDES = [-1, 1, -16, 16] as const;
const AROUND = [-1, 1, -16, 16, -17, -15, 15, 17] as const;

interface LoosePart {
  readonly cells: ReadonlySet<number>;
  readonly hasGlass: boolean;
  readonly lift: boolean;
}

interface VisorFace {
  readonly glass: ReadonlySet<number>;
  readonly eyes: readonly number[];
  readonly lowestEyes: readonly number[];
  readonly scanRowY: number;
  readonly scanXs: readonly number[];
  readonly alertEyes: readonly number[];
}

export interface RobotFaceMeta {
  readonly id: RobotSpriteId;
  readonly index: number;
  readonly grid: ReadonlyMap<number, SpriteInk>;
  readonly loose: readonly LoosePart[];
  readonly faces: readonly VisorFace[];
  readonly joyKeys: ReadonlySet<number>;
}

const at = (x: number, y: number): number => y * 16 + x;

function flood(keys: Iterable<number>, reach: readonly number[]): number[][] {
  const left = new Set(keys);
  const groups: number[][] = [];
  while (left.size > 0) {
    const first = left.values().next().value as number;
    left.delete(first);
    const group: number[] = [];
    const stack = [first];
    while (stack.length > 0) {
      const k = stack.pop()!;
      group.push(k);
      for (const d of reach) {
        const n = k + d;
        if (left.has(n) && Math.abs((n & 15) - (k & 15)) < 2) {
          left.delete(n);
          stack.push(n);
        }
      }
    }
    groups.push(group);
  }
  return groups;
}

function buildFaceMeta(id: RobotSpriteId, index: number): RobotFaceMeta {
  const def = ROBOT_SPRITE_DEFS[id];
  const grid = new Map<number, SpriteInk>();
  def.rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      const c = row[x];
      if (c === 'B' || c === 'M' || c === 'H' || c === 'V') grid.set(at(x, y), c);
    }
  });

  const parts = flood(grid.keys(), AROUND).sort((a, b) => b.length - a.length);
  const body = new Set(parts[0]);
  const loose: LoosePart[] = parts.slice(1).map((cells) => ({
    cells: new Set(cells),
    hasGlass: cells.some((k) => grid.get(k) === 'V'),
    lift: id !== 'roger' && cells.every((k) => AROUND.every((d) => !body.has(k - 16 + d)))
  }));

  const glassRegions = flood(
    [...grid.entries()].filter(([, c]) => c === 'V' || c === 'H').map(([k]) => k),
    SIDES
  ).filter((g) => g.some((k) => grid.get(k) === 'V') && g.some((k) => grid.get(k) === 'H'));

  const joyKeys = new Set(def.joy.map(([x, y]) => at(x, y)));
  const faces: VisorFace[] = glassRegions
    .filter((g) => g.some((k) => joyKeys.has(k)))
    .map((g) => {
      const glass = new Set(g);
      // why: Spectre's lower grin shares the visor region and must stay fixed when eyes animate.
      const eyes = g.filter((k) => grid.get(k) === 'H' && !(id === 'spectre' && k >> 4 >= 9));
      const lowestEyes = eyes.filter((k) => !eyes.includes(k + 16));
      const scanRowY = Math.max(...eyes.map((k) => k >> 4));
      const scanXs = [...glass]
        .filter((k) => k >> 4 === scanRowY)
        .map((k) => k & 15)
        .sort((a, b) => a - b);
      const up = eyes.map((k) => k - 16).filter((k) => glass.has(k) && !eyes.includes(k));
      const alertEyes = [...eyes, ...(up.length > 0 ? up : eyes.map((k) => k + 16))];
      return { glass, eyes, lowestEyes, scanRowY, scanXs, alertEyes };
    });

  return { id, index, grid, loose, faces, joyKeys };
}

export const ROBOT_FACE_META: Readonly<Record<RobotSpriteId, RobotFaceMeta>> = Object.fromEntries(
  ROBOT_SPRITE_ORDER.map((id, index) => [id, buildFaceMeta(id, index)])
) as Readonly<Record<RobotSpriteId, RobotFaceMeta>>;

function mixHex(a: string, b: string, k: number): string {
  const channel = (hex: string, offset: number) => parseInt(hex.slice(offset, offset + 2), 16);
  return `#${[1, 3, 5]
    .map((offset) =>
      Math.round(channel(a, offset) * (1 - k) + channel(b, offset) * k)
        .toString(16)
        .padStart(2, '0')
    )
    .join('')}`;
}

export function resolveRobotInks(
  palette: CrewBotPalette,
  state: RobotFaceState,
  calm = false
): Readonly<Record<SpriteInk, string>> {
  let { B, M, H, V } = palette;
  if (state === 'asleep') {
    B = mixHex(B, '#5c616b', 0.62);
    M = mixHex(M, '#5c616b', 0.62);
    H = mixHex(H, '#5c616b', 0.62);
  } else if (state === 'failed') {
    B = mixHex(B, '#333338', 0.5);
    M = mixHex(M, '#26262b', 0.4);
    H = '#ff524d';
  } else if (calm) {
    B = mixHex(B, '#5c616b', 0.28);
    M = mixHex(M, '#5c616b', 0.28);
    H = mixHex(H, '#5c616b', 0.28);
  }
  return { B, M, H, V };
}

export function robotStateForTaskStatus(
  status: OrchTaskStatus | null | undefined,
  options: { needsCard?: boolean; blocked?: boolean; forging?: boolean } = {}
): RobotFaceState {
  if (options.forging) return 'starting';
  if (options.blocked || status === 'paused' || status === 'queued') return 'asleep';
  switch (status) {
    case 'failed':
      return 'failed';
    case 'completed':
      return 'done';
    case 'ready_to_ship':
      return 'review';
    case 'needs_decision':
    case 'needs_approval':
      return 'needs_you';
    case 'running':
    case 'testing':
    case 'shipping':
      return 'working';
    default:
      return options.needsCard ? 'needs_you' : 'idle';
  }
}

export interface RobotFrameOptions {
  readonly reducedMotion?: boolean;
  readonly allowHop?: boolean;
  readonly buildStep?: number;
  readonly offsetY?: number;
}

function effectiveTick(
  meta: RobotFaceMeta,
  state: RobotFaceState,
  tick: number,
  reducedMotion: boolean
): number {
  if (reducedMotion) {
    if (state === 'working') return ROBOT_WORKING_BEAT / 4;
    if (state === 'roger_that') return 6;
    if (state === 'starting') return ROBOT_STARTING_STEPS;
    return 0;
  }
  // why: all working robots share tick phase so narrow and wide visors sweep in lockstep.
  if (state === 'working' || state === 'roger_that' || state === 'starting') {
    return Math.max(0, Math.floor(tick));
  }
  return Math.max(0, Math.floor(tick)) + meta.index * 3;
}

export function robotFrameKey(
  botId: RobotSpriteId,
  state: RobotFaceState,
  tick: number,
  options: RobotFrameOptions = {}
): string {
  const meta = ROBOT_FACE_META[botId];
  const reduced = Boolean(options.reducedMotion);
  const offsetY = options.offsetY ?? 0;
  const t = effectiveTick(meta, state, tick, reduced);
  let variant: string;
  switch (state) {
    case 'working':
      variant = `w${t % ROBOT_WORKING_BEAT}`;
      break;
    case 'roger_that':
      variant = `n${Math.min(ROGER_NOD_TICKS - 1, t)}`;
      break;
    case 'starting':
      variant = `s${options.buildStep !== undefined ? options.buildStep : t % ROBOT_STARTING_STEPS}`;
      break;
    case 'needs_you':
      variant = t % NEEDS_YOU_PERIOD < (NEEDS_YOU_PERIOD * 2) / 3 ? 'a1' : 'a0';
      break;
    case 'done': {
      const hop = options.allowHop && !reduced ? [0, -1, -2, -1, 0, 0][t % 6] : 0;
      variant = `d${hop}`;
      break;
    }
    case 'failed':
      variant = !reduced && t % FAILED_BLINK_PERIOD > FAILED_BLINK_PERIOD - 3 ? 'f0' : 'f1';
      break;
    case 'asleep':
      variant = 'z0';
      break;
    case 'idle':
    case 'review': {
      const blink = !reduced && t % IDLE_BLINK_PERIOD === IDLE_BLINK_PERIOD - 1 ? 1 : 0;
      const lift =
        !reduced &&
        meta.loose.some((part) => part.lift) &&
        t % IDLE_LIFT_PERIOD >= IDLE_LIFT_PERIOD / 2
          ? 1
          : 0;
      variant = `i${blink}${lift}`;
      break;
    }
  }
  return `${botId}:${state}:${variant}:${offsetY}`;
}

function sweepProgress(t: number): number {
  const half = ROBOT_WORKING_BEAT / 2;
  const step = t % ROBOT_WORKING_BEAT;
  return (step > half ? ROBOT_WORKING_BEAT - step : step) / half;
}

export function computeRobotFrameRects(
  botId: RobotSpriteId,
  state: RobotFaceState,
  tick: number,
  options: RobotFrameOptions = {}
): SpriteRect[] {
  const meta = ROBOT_FACE_META[botId];
  const reduced = Boolean(options.reducedMotion);
  const offsetY = options.offsetY ?? 0;
  const t = effectiveTick(meta, state, tick, reduced);
  const cells = new Map(meta.grid);

  for (const face of meta.faces) {
    const { glass, eyes, lowestEyes, scanRowY, scanXs, alertEyes } = face;
    const show = (keys: readonly number[]) => {
      for (const k of eyes) cells.set(k, 'V');
      for (const k of keys) {
        if (glass.has(k)) cells.set(k, 'H');
      }
    };

    if (state === 'roger_that') {
      const step = Math.min(ROGER_NOD_TICKS - 1, t);
      show(ROGER_NOD_STEPS[step] ? lowestEyes : step > 5 ? [...meta.joyKeys] : eyes);
    } else if (state === 'working') {
      const width = scanXs.length > 6 ? 3 : 2;
      const span = Math.max(0, scanXs.length - width);
      const from = Math.round(sweepProgress(t) * span);
      show(scanXs.slice(from, from + width).map((x) => at(x, scanRowY)));
    } else if (state === 'needs_you' && t % NEEDS_YOU_PERIOD < (NEEDS_YOU_PERIOD * 2) / 3) {
      show(alertEyes);
    } else if (state === 'done') {
      show([...meta.joyKeys]);
    } else if (state === 'asleep') {
      for (const k of eyes) cells.set(k, 'V');
      for (const k of lowestEyes) cells.set(k, 'M');
    } else if (state === 'failed' && !reduced && t % FAILED_BLINK_PERIOD > FAILED_BLINK_PERIOD - 3) {
      show([]);
    } else if ((state === 'idle' || state === 'review') && !reduced && t % IDLE_BLINK_PERIOD === IDLE_BLINK_PERIOD - 1) {
      show(eyes.some((k) => eyes.includes(k + 16)) ? lowestEyes : []);
    }
  }

  const hop = options.allowHop && !reduced && state === 'done' ? [0, -1, -2, -1, 0, 0][t % 6] : 0;
  const built =
    state === 'starting'
      ? options.buildStep !== undefined
        ? options.buildStep
        : reduced
          ? 99
          : t % ROBOT_STARTING_STEPS
      : 99;
  const nodDy =
    state === 'roger_that' && !reduced ? ROGER_NOD_STEPS[Math.min(ROGER_NOD_TICKS - 1, t)] : 0;

  const byRow = new Map<number, Map<number, SpriteInk>>();
  const put = (x: number, y: number, ink: SpriteInk) => {
    const outY = y + offsetY;
    let row = byRow.get(outY);
    if (!row) {
      row = new Map<number, SpriteInk>();
      byRow.set(outY, row);
    }
    row.set(x, ink);
  };

  for (const [k, c] of cells) {
    const x = k & 15;
    const y = k >> 4;
    const part = meta.loose.find((l) => l.cells.has(k));
    let dy = hop + (part ? 0 : nodDy);
    let ink: SpriteInk = c;

    if (part && part.lift && !reduced) {
      if ((state === 'idle' || state === 'review') && t % IDLE_LIFT_PERIOD >= IDLE_LIFT_PERIOD / 2) dy -= 1;
      if (state === 'working' && t % ROBOT_WORKING_BEAT < ROBOT_WORKING_BEAT / 2) dy -= 1;
      if (state === 'needs_you' && t % NEEDS_YOU_PERIOD < (NEEDS_YOU_PERIOD * 2) / 3) dy -= 1;
      if (state === 'done' && hop !== 0) dy -= 1;
    }

    if (
      part &&
      !part.hasGlass &&
      !reduced &&
      state === 'working' &&
      c === 'B' &&
      t % ROBOT_WORKING_BEAT < ROBOT_WORKING_BEAT / 2
    ) {
      ink = 'H';
    }

    if (y === 15 - built) {
      put(x, y, 'H');
    } else if (y < 15 - built) {
      if (SIDES.some((d) => !meta.grid.has(k + d))) put(x, y, 'M');
    } else {
      put(x, y + dy, ink);
    }
  }

  const rects: SpriteRect[] = [];
  const ys = [...byRow.keys()].sort((a, b) => a - b);
  for (const y of ys) {
    const row = byRow.get(y)!;
    let x = 0;
    while (x < 16) {
      const ink = row.get(x);
      if (!ink) {
        x++;
        continue;
      }
      let end = x + 1;
      while (end < 16 && row.get(end) === ink) end++;
      rects.push({ x, y, width: end - x, height: 1, ink });
      x = end;
    }
  }
  return rects;
}
