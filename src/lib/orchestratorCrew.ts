export type SpriteInk = 'B' | 'M' | 'H' | 'V';

export type RogerAppInk = 'G' | 'D' | 'H' | 'V';

export interface RogerAppRect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly ink: RogerAppInk;
}

export interface RogerAppBox {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface RogerAppPalette {
  readonly G: string;
  readonly D: string;
  readonly H: string;
  readonly V: string;
}

/** Exact palette of the Roger app icon (`electron/icon.png` / `public/icon.png`). */
export const ROGER_APP_AVATAR_PALETTE: RogerAppPalette = {
  G: '#d49a24',
  D: '#45220d',
  H: '#ead292',
  V: '#151619'
};

/**
 * Exact 16×16 logical pixel grid of the Roger app icon (`electron/icon.png` / `public/icon.png`).
 * `G` = gold chassis/antennae/arms/visor bar, `D` = deep bronze rivets/elbows/shading,
 * `H` = champagne top-left highlight, `V` = dark obsidian visor cavity.
 */
export const ROGER_APP_AVATAR_ROWS: readonly string[] = [
  '................',
  '...GG......GG...',
  '...GG......GG...',
  '....G......G....',
  '.....G....G.....',
  '..HGGDDGGDDGDG..',
  '..HGGGGGGGGGGG..',
  'G.GVVVVVVVVVVG.G',
  'G.GVGGGGGGGGVG.G',
  'G.GVVVVVVVVVVG.G',
  'DDGGGGGGGGGGGGDD',
  'DDGGGGGGGGGGGGDD',
  '..GGGGGGGGGGGG..',
  '..DGGGGGGGGGDD..',
  '..DDGGGGGGGDDD..',
  '................'
];

export const ROGER_APP_AVATAR_VISOR_CAVITY: RogerAppBox = { x: 3, y: 7, width: 10, height: 3 };
export const ROGER_APP_AVATAR_VISOR_BAR: RogerAppBox = { x: 4, y: 8, width: 8, height: 1 };
export const ROGER_APP_AVATAR_ANTENNA_TIP_RECTS: readonly RogerAppBox[] = [
  { x: 3, y: 1, width: 2, height: 2 },
  { x: 11, y: 1, width: 2, height: 2 }
];

function isInBox(x: number, y: number, box: RogerAppBox): boolean {
  return x >= box.x && x < box.x + box.width && y >= box.y && y < box.y + box.height;
}

function buildRogerAppBodyRects(rows: readonly string[]): RogerAppRect[] {
  const rects: RogerAppRect[] = [];
  for (let y = 0; y < rows.length; y++) {
    const row = rows[y];
    let x = 0;
    while (x < row.length) {
      const ch = row[x];
      const skip =
        (ch !== 'G' && ch !== 'D' && ch !== 'H' && ch !== 'V') ||
        isInBox(x, y, ROGER_APP_AVATAR_VISOR_CAVITY) ||
        ROGER_APP_AVATAR_ANTENNA_TIP_RECTS.some((tip) => isInBox(x, y, tip));
      if (skip) {
        x++;
        continue;
      }
      let end = x + 1;
      while (
        end < row.length &&
        row[end] === ch &&
        !isInBox(end, y, ROGER_APP_AVATAR_VISOR_CAVITY) &&
        !ROGER_APP_AVATAR_ANTENNA_TIP_RECTS.some((tip) => isInBox(end, y, tip))
      ) {
        end++;
      }
      rects.push({ x, y, width: end - x, height: 1, ink: ch });
      x = end;
    }
  }
  return rects;
}

/** Static body/arm/stalk/rivet/highlight rects for Roger, excluding animated visor & antenna tips. */
export const ROGER_APP_AVATAR_BODY_RECTS: readonly RogerAppRect[] =
  buildRogerAppBodyRects(ROGER_APP_AVATAR_ROWS);

export type CrewBotSpriteId =
  | 'envoy'
  | 'vanguard'
  | 'nova'
  | 'sentinel'
  | 'orbit'
  | 'spark'
  | 'forge'
  | 'astro'
  | 'cipher'
  | 'prism'
  | 'bolt'
  | 'atlas';

export interface SpriteRect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly ink: SpriteInk;
}

export interface CrewBotPalette {
  readonly id: string;
  readonly B: string;
  readonly M: string;
  readonly H: string;
  readonly V: string;
  readonly accent: string;
}

export interface CrewBotDefinition {
  readonly id: CrewBotSpriteId;
  readonly name: string;
  /** 16×16 window shifted so the opaque pixels sit vertically centred in a round badge. */
  readonly viewBox: string;
  readonly rects: readonly SpriteRect[];
  /** Silhouette cells (all non-transparent pixels) merged per row for blueprint wireframe phase. */
  readonly silhouetteRects: readonly Omit<SpriteRect, 'ink'>[];
}

export interface CrewThreadIdentity {
  readonly botId: CrewBotSpriteId;
  readonly botName: string;
  readonly palette: CrewBotPalette;
  readonly accent: string;
}

export interface OrbitSlotLayout {
  readonly id: string;
  readonly ring: 'inner' | 'outer';
  readonly radius: number;
  readonly startAngle: number;
  readonly durationSec: number;
  readonly clockwise: boolean;
}

export interface TrailArcGeometry {
  readonly x1: number;
  readonly y1: number;
  readonly x2: number;
  readonly y2: number;
  readonly path: string;
}

export const STAGE_SIZE = 292;
export const STAGE_CENTER = STAGE_SIZE / 2;
export const INNER_RADIUS_SINGLE = 72;
export const INNER_RADIUS_DUAL = 68;
export const OUTER_RADIUS_DUAL = 118;

// why: exact 16×16 copies of the sprites in scripts/generate-robot-avatars.mjs; keep the two in step.
const RAW_CREW_SPRITES: Readonly<Record<CrewBotSpriteId, readonly string[]>> = {
  envoy: [
    '................',
    '.......HH.......',
    '.......BB.......',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVVVVVVVVB..',
    '.BBVHHHHHHHHVBB.',
    '.BBVHHHHHHHHVBB.',
    '..BVVVVVVVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBBBVVVVBBBB..',
    '...BBBBBBBBBB...',
    '....MMMMMMMM....',
    '................',
    '................'
  ],
  vanguard: [
    '................',
    '.......BB.......',
    '.....BBMMBB.....',
    '...BBBBMMBBBB...',
    '..BBBBBMMBBBBB..',
    '..BBBBBBBBBBBB..',
    '.BVVVVVVVVVVVVB.',
    '.BVHHHVVVVHHHVB.',
    '.BBVVVVVVVVVVBB.',
    '.BBBBBBBBBBBBBB.',
    '.MBBBBBBBBBBBBM.',
    '.MBBBVVVVVVBBBM.',
    '..MBBBBBBBBBBM..',
    '...MMBBBBBBMM...',
    '................',
    '................'
  ],
  nova: [
    '................',
    '................',
    '................',
    '..BBBB....BBBB..',
    '.BVVVVB..BVVVVB.',
    '.BVHHVBBBBVHHVB.',
    '.BVHHVBBBBVHHVB.',
    '.BVVVVB..BVVVVB.',
    '..BBBBBBBBBBBB..',
    '...BBBBBBBBBB...',
    '...BBVVVVVVBB...',
    '...BBBBBBBBBB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................',
    '................'
  ],
  sentinel: [
    '................',
    '................',
    '.......HH.......',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '.BBBBBBBBBBBBBB.',
    '.BBVVVVBBVVVVBB.',
    '..BVHHVBBVHHVB..',
    '..BBVVBBBBVVBB..',
    '...BBBBBBBBBB...',
    '...BBBBBBBBBB...',
    '....BBVVVVBB....',
    '.....BBBBBB.....',
    '......MMMM......',
    '................',
    '................'
  ],
  orbit: [
    '................',
    '................',
    '................',
    '......BBBB......',
    '....BBBBBBBB....',
    '.B.BBBBBBBBBB.B.',
    '.BBBVVVVVVVVBBB.',
    '.BBBVHHHHHHVBBB.',
    '.BBBVHHHHHHVBBB.',
    '..BBVVVVVVVVBB..',
    '...BBBBBBBBBB...',
    '....BBVVVVBB....',
    '......BBBB......',
    '................',
    '................',
    '................'
  ],
  spark: [
    '................',
    '...HH......HH...',
    '..BBBB....BBBB..',
    '...BB......BB...',
    '..BBBB....BBBB..',
    '..BBBBBBBBBBBB..',
    '..BVVVVBBVVVVB..',
    '..BVHHVBBVHHVB..',
    '..BVVVVBBVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBVBBVVBBVBB..',
    '..BBBVVBBVVBBB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  forge: [
    '................',
    '....MM....MM....',
    '....BB....BB....',
    '..BBBBBBBBBBBB..',
    '..BMBBBBBBBBMB..',
    '..BVVVVBBVVVVB..',
    '..BVHHVBBVHHVB..',
    '..BVHHVBBVHHVB..',
    '..BVVVVBBVVVVB..',
    '..BBBBBBBBBBBB..',
    '.BBBBBBBBBBBBBB.',
    '.BVVBVVBBVVBVVB.',
    '.BVVBVVBBVVBVVB.',
    '..MMMMMMMMMMMM..',
    '................',
    '................'
  ],
  astro: [
    '................',
    '.......HH.......',
    '.......BB.......',
    '.....BBBBBB.....',
    '....BBBBBBBB....',
    '...BBVVVVVVBB...',
    '...BVVVVVVVVB...',
    '...BVHHVVHHVB...',
    '...BVHHVVHHVB...',
    '...BBVVVVVVBB...',
    '...BBBBBBBBBB...',
    '...BBBVVVVBBB...',
    '...BBBBBBBBBB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................'
  ],
  cipher: [
    '................',
    '.......BB.......',
    '......BMMB......',
    '.....BBMMBB.....',
    '....BBBMMBBB....',
    '...BBBBBBBBBB...',
    '..BVVVBBBBVVVB..',
    '.BBVHHVBBVHHVBB.',
    '.BBBBVVBBVVBBBB.',
    '..BBBBBBBBBBBB..',
    '...BBBVVVVBBB...',
    '....BBBBBBBB....',
    '.....BMMMMB.....',
    '......BBBB......',
    '.......BB.......',
    '................'
  ],
  prism: [
    '................',
    '......BBBB......',
    '.....BBBBBB.....',
    '....BBVVVVBB....',
    '....BBVHHVBB....',
    '...BBBVVVVBBB...',
    '...BBBBBBBBBB...',
    '..BVVVVBBVVVVB..',
    '..BVHHVBBVHHVB..',
    '.BBVVVVBBVVVVBB.',
    '.BBBBBBBBBBBBBB.',
    '.BBBBBVVVVBBBBB.',
    '..BBBBBBBBBBBB..',
    '..MMMMMMMMMMMM..',
    '................',
    '................'
  ],
  bolt: [
    '................',
    '......BHHB......',
    '...BBBBBBBBBB...',
    '..BBBBMMMMBBBB..',
    '.BBBBMVVVVMBBBB.',
    '.MBBMVVVVVVMBBM.',
    '.MBBMVVHHVVMBBM.',
    '.MBBMVVHHVVMBBM.',
    '.MBBMVVVVVVMBBM.',
    '.BBBBMVVVVMBBBB.',
    '..BBBBMMMMBBBB..',
    '..BBBBBBBBBBBB..',
    '..BBBVVVVVVBBB..',
    '...BBBBBBBBBB...',
    '................',
    '................'
  ],
  atlas: [
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BBBMMMMMMBBB..',
    '..BBMVVVVVVMBB..',
    '.BBMVVVVVVVVMBB.',
    '.BBMVHHVVHHVMBB.',
    '.BBMVHHVVHHVMBB.',
    '.BBMVVVVVVVVMBB.',
    '..BBMVVVVVVMBB..',
    '..BBBMMMMMMBBB..',
    '..BBBBBBBBBBBB..',
    '..BBVVBVVBVVBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ]
};

const CREW_BOT_NAMES: Readonly<Record<CrewBotSpriteId, string>> = {
  envoy: 'Envoy',
  vanguard: 'Vanguard',
  nova: 'Nova',
  sentinel: 'Sentinel',
  orbit: 'Orbit',
  spark: 'Spark',
  forge: 'Forge',
  astro: 'Astro',
  cipher: 'Cipher',
  prism: 'Prism',
  bolt: 'Bolt',
  atlas: 'Atlas'
};

export const CREW_BOT_ORDER: readonly CrewBotSpriteId[] = [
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
  'atlas'
];

export const CREW_BOT_PALETTES: readonly CrewBotPalette[] = [
  { id: 'emerald', B: '#3fb950', M: '#267a34', H: '#a7f3b5', V: '#151619', accent: '#3fb950' },
  { id: 'indigo', B: '#7f8af2', M: '#515bc4', H: '#cfd4ff', V: '#151619', accent: '#8c95ee' },
  { id: 'cyan', B: '#22d3ee', M: '#0e8ea3', H: '#b4f5ff', V: '#151619', accent: '#22d3ee' },
  { id: 'tangerine', B: '#fb923c', M: '#bc5c15', H: '#fed7aa', V: '#151619', accent: '#fb923c' },
  { id: 'violet', B: '#a78bfa', M: '#6f4ec9', H: '#e4d8ff', V: '#151619', accent: '#a78bfa' },
  { id: 'rose', B: '#f472b6', M: '#b53f7d', H: '#fbcfe8', V: '#151619', accent: '#f472b6' },
  { id: 'teal', B: '#2dd4bf', M: '#0f8c7d', H: '#b5f5ec', V: '#151619', accent: '#2dd4bf' },
  { id: 'sky', B: '#60a5fa', M: '#2c68b8', H: '#cce3ff', V: '#151619', accent: '#60a5fa' },
  { id: 'lime', B: '#a3e635', M: '#629416', H: '#e0f9b5', V: '#151619', accent: '#a3e635' },
  { id: 'coral', B: '#f87171', M: '#b83c3c', H: '#fecaca', V: '#151619', accent: '#f87171' }
];

/** Compress horizontal runs of identical ink pixels into minimal `<rect>` elements. */
export function compressSpriteRows(rows: readonly string[]): SpriteRect[] {
  const rects: SpriteRect[] = [];
  for (let y = 0; y < rows.length; y++) {
    const row = rows[y];
    let x = 0;
    while (x < row.length) {
      const ch = row[x];
      if (ch !== 'B' && ch !== 'M' && ch !== 'H' && ch !== 'V') {
        x++;
        continue;
      }
      let end = x + 1;
      while (end < row.length && row[end] === ch) end++;
      rects.push({ x, y, width: end - x, height: 1, ink: ch });
      x = end;
    }
  }
  return rects;
}

/** Compress horizontal runs of all opaque pixels (for the wireframe/blueprint forge pass). */
export function compressSilhouetteRows(rows: readonly string[]): Omit<SpriteRect, 'ink'>[] {
  const rects: Omit<SpriteRect, 'ink'>[] = [];
  for (let y = 0; y < rows.length; y++) {
    const row = rows[y];
    let x = 0;
    while (x < row.length) {
      if (row[x] === '.') {
        x++;
        continue;
      }
      let end = x + 1;
      while (end < row.length && row[end] !== '.') end++;
      rects.push({ x, y, width: end - x, height: 1 });
      x = end;
    }
  }
  return rects;
}

function buildCrewBotDefs(): Readonly<Record<CrewBotSpriteId, CrewBotDefinition>> {
  const defs = {} as Record<CrewBotSpriteId, CrewBotDefinition>;
  for (const id of CREW_BOT_ORDER) {
    const rows = RAW_CREW_SPRITES[id];
    const silhouetteRects = compressSilhouetteRows(rows);
    const top = silhouetteRects[0].y;
    const bottom = silhouetteRects[silhouetteRects.length - 1].y + 1;
    defs[id] = {
      id,
      name: CREW_BOT_NAMES[id],
      viewBox: `0 ${(top + bottom - rows.length) / 2} 16 16`,
      rects: compressSpriteRows(rows),
      silhouetteRects
    };
  }
  return defs;
}

export const CREW_BOT_DEFS: Readonly<Record<CrewBotSpriteId, CrewBotDefinition>> = buildCrewBotDefs();

function hashString(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** why: identities in `previous` are kept so running bots never reshuffle when siblings spawn or retire. */
export function resolveCrewIdentities(
  taskIds: readonly string[],
  previous: Readonly<Record<string, CrewThreadIdentity>> = {}
): Record<string, CrewThreadIdentity> {
  const result: Record<string, CrewThreadIdentity> = {};
  const usedBots = new Set<CrewBotSpriteId>();
  const usedPalettes = new Set<string>();

  // First pass: preserve already-assigned identities for still-active tasks.
  for (const id of taskIds) {
    const existing = previous[id];
    if (existing) {
      result[id] = existing;
      usedBots.add(existing.botId);
      usedPalettes.add(existing.palette.id);
    }
  }

  // Second pass: assign fresh, non-colliding identities for newly arrived tasks.
  const botCount = CREW_BOT_ORDER.length;
  const paletteCount = CREW_BOT_PALETTES.length;

  for (const id of taskIds) {
    if (result[id]) continue;

    let botIdx = hashString(`crew-bot:${id}`) % botCount;
    if (usedBots.size < botCount) {
      for (let i = 0; i < botCount; i++) {
        const candidate = (botIdx + i) % botCount;
        if (!usedBots.has(CREW_BOT_ORDER[candidate])) {
          botIdx = candidate;
          break;
        }
      }
    }

    let paletteIdx = hashString(`crew-palette:${id}`) % paletteCount;
    if (usedPalettes.size < paletteCount) {
      for (let i = 0; i < paletteCount; i++) {
        const candidate = (paletteIdx + i) % paletteCount;
        if (!usedPalettes.has(CREW_BOT_PALETTES[candidate].id)) {
          paletteIdx = candidate;
          break;
        }
      }
    }

    const botId = CREW_BOT_ORDER[botIdx];
    const palette = CREW_BOT_PALETTES[paletteIdx];
    usedBots.add(botId);
    usedPalettes.add(palette.id);

    result[id] = {
      botId,
      botName: CREW_BOT_NAMES[botId],
      palette,
      accent: palette.accent
    };
  }

  return result;
}

/**
 * Compute balanced, non-overlapping orbital ring placement for active crew robots.
 * 1–3 threads share a single inner ring (r=66); 4+ threads split cleanly across an inner
 * clockwise ring (r=68, 3 slots) and an outer counter-clockwise ring (r=118).
 */
export function computeOrbitLayout(taskIds: readonly string[]): OrbitSlotLayout[] {
  const count = taskIds.length;
  const useTwoRings = count > 3;
  const innerCount = useTwoRings ? 3 : count;
  const outerCount = useTwoRings ? count - 3 : 0;

  return taskIds.map((id, idx) => {
    const isOuter = useTwoRings && idx >= 3;
    if (!isOuter) {
      const radius = useTwoRings ? INNER_RADIUS_DUAL : INNER_RADIUS_SINGLE;
      const step = 360 / Math.max(1, innerCount);
      return {
        id,
        ring: 'inner',
        radius,
        startAngle: -35 + idx * step,
        durationSec: useTwoRings ? 13.5 : 12.5,
        clockwise: true
      };
    }
    const outerIdx = idx - 3;
    const step = 360 / Math.max(1, outerCount);
    return {
      id,
      ring: 'outer',
      radius: OUTER_RADIUS_DUAL,
      startAngle: 25 + outerIdx * step,
      durationSec: 19,
      clockwise: false
    };
  });
}

/** Compute the 32° tapered comet trail SVG arc trailing behind top-center `(center, center - r)`. */
export function computeTrailArc(
  radius: number,
  clockwise: boolean,
  center = STAGE_CENTER
): TrailArcGeometry {
  const dir = clockwise ? -1 : 1;
  const rad = (dir * 32 * Math.PI) / 180;
  const x1 = Number((center + radius * Math.sin(rad)).toFixed(1));
  const y1 = Number((center - radius * Math.cos(rad)).toFixed(1));
  const x2 = center;
  const y2 = center - radius;
  const sweep = clockwise ? 1 : 0;
  return {
    x1,
    y1,
    x2,
    y2,
    path: `M ${x1} ${y1} A ${radius} ${radius} 0 0 ${sweep} ${x2} ${y2}`
  };
}
