export type SpriteInk = 'B' | 'M' | 'H' | 'V';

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
  | 'atlas'
  | 'spectre'
  | 'echo'
  | 'pixel'
  | 'titan'
  | 'gizmo'
  | 'flux'
  | 'zenith';

export type RobotSpriteId = 'roger' | CrewBotSpriteId;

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
  readonly rows: readonly string[];
  readonly joy: readonly (readonly [number, number])[];
  readonly viewBox: string;
  readonly rects: readonly SpriteRect[];
  readonly silhouetteRects: readonly Omit<SpriteRect, 'ink'>[];
}

export interface RobotSpriteDefinition {
  readonly id: RobotSpriteId;
  readonly name: string;
  readonly rows: readonly string[];
  readonly joy: readonly (readonly [number, number])[];
  readonly viewBox: string;
  readonly rects: readonly SpriteRect[];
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

export const ROGER_APP_AVATAR_PALETTE: CrewBotPalette = {
  id: 'gold',
  B: '#d49a24',
  M: '#a8721c',
  H: '#ead292',
  V: '#151619',
  accent: '#d49a24'
};

export const ROGER_APP_AVATAR_ROWS: readonly string[] = [
  '................',
  '.......HH.......',
  '.......HH.......',
  '................',
  '.....BBBBBB.....',
  '....BBBBBBBB....',
  '...BBBBBBBBBB...',
  '...BVVVVVVVVB...',
  '.B.BVHHVVHHVB.B.',
  '.B.BVHHVVHHVB.B.',
  '.M.BVVVVVVVVB.M.',
  '...BBBBBBBBBB...',
  '...BBBBBBBBBB...',
  '....BBBBBBBB....',
  '.....MMMMMM.....',
  '................'
];

export const ROGER_APP_AVATAR_JOY: readonly (readonly [number, number])[] = [
  [5, 8],
  [4, 9],
  [6, 9],
  [10, 8],
  [11, 9],
  [9, 9]
];

// why: exact 16×16 copies of the sprites in scripts/generate-robot-avatars.mjs; keep the two in step.
const RAW_CREW_SPRITES: Readonly<Record<CrewBotSpriteId, readonly string[]>> = {
  envoy: [
    '................',
    '.......HH.......',
    '.......BB.......',
    '................',
    '....BBBBBBBB....',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVVVVVVVVB..',
    '..BVHHHHHHHHVB..',
    '..BVVVVVVVVVVB..',
    '..BBBBBBBBBBBB..',
    '...BBBBBBBBBB...',
    '................',
    '....MM....MM....',
    '................',
    '................'
  ],
  vanguard: [
    '................',
    '......MMMM......',
    '.....MMMMMM.....',
    '................',
    '....BBBBBBBB....',
    '...BBBBBBBBBB...',
    '...BBBBBBBBBB...',
    '...BVVVVVVVVB...',
    '.B.BVHHVVHHVB.B.',
    '.B.BVVVVVVVVB.B.',
    '.B.BBBBBBBBBB.B.',
    '.M.BBBBBBBBBB.M.',
    '...BBBVVVVBBB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................'
  ],
  nova: [
    '................',
    '................',
    '................',
    '..BBBB....BBBB..',
    '.BVVVVB..BVVVVB.',
    '.BVHHVB..BVHHVB.',
    '.BVHHVB..BVHHVB.',
    '.BVVVVB..BVVVVB.',
    '..BBBB....BBBB..',
    '................',
    '...BBBBBBBBBB...',
    '...BVVVVVVVVB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................',
    '................'
  ],
  sentinel: [
    '................',
    '................',
    '......BBBB......',
    '................',
    '....BBBBBBBB....',
    '..BBBBBBBBBBBB..',
    '.BBBBBBBBBBBBBB.',
    '.BVVVVBBBBVVVVB.',
    '.BVHHVBBBBVHHVB.',
    '.BVVVVBBBBVVVVB.',
    '.BBBBBBBBBBBBBB.',
    '..BBBBBBBBBBBB..',
    '....MMMMMMMM....',
    '................',
    '................',
    '................'
  ],
  orbit: [
    '................',
    '................',
    '................',
    '.....BBBBBB.....',
    '....BBBBBBBB....',
    '...BBBBBBBBBB...',
    '...BVVVVVVVVB...',
    '...BVHHHHHHVB...',
    '...BVVVVVVVVB...',
    '.M.BBBBBBBBBB.M.',
    '.MM.BBBBBBBB.MM.',
    '..MMMMMMMMMMMM..',
    '....BBBBBBBB....',
    '.....BBBBBB.....',
    '................',
    '................'
  ],
  spark: [
    '................',
    '...B........B...',
    '..BHB......BHB..',
    '...B........B...',
    '................',
    '....BBBBBBBB....',
    '...BBBBBBBBBB...',
    '...BVVVVVVVVB...',
    '...BVHHVVHHVB...',
    '...BVVVVVVVVB...',
    '...BBBBBBBBBB...',
    '...BBBBBBBBBB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................',
    '................'
  ],
  forge: [
    '................',
    '....HH....HH....',
    '....MM....MM....',
    '................',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVVBBVVVVB..',
    '..BVHHVBBVHHVB..',
    '..BVHHVBBVHHVB..',
    '..BVVVVBBVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BVBVBVVBVBVB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  astro: [
    '................',
    '.......BB.......',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '...BVVVVVVVVB...',
    '..BVVVVVVVVVVB..',
    '..BVHHVVVVHHVB..',
    '..BVHHVVVVHHVB..',
    '..BVVVVVVVVVVB..',
    '...BVVVVVVVVB...',
    '...BBBBBBBBBB...',
    '................',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................'
  ],
  cipher: [
    '................',
    '.......BB.......',
    '................',
    '......BBBB......',
    '.....BBBBBB.....',
    '....BBBBBBBB....',
    '...BBBBBBBBBB...',
    '..BVVVBBBBVVVB..',
    '..BVHHVBBVHHVB..',
    '..BBVVBBBBVVBB..',
    '...BBBBBBBBBB...',
    '....BBBBBBBB....',
    '.....BBBBBB.....',
    '......MMMM......',
    '................',
    '................'
  ],
  prism: [
    '................',
    '......BBBB......',
    '.....BVVVVB.....',
    '.....BVHHVB.....',
    '.....BVVVVB.....',
    '......BBBB......',
    '................',
    '....BBBBBBBB....',
    '..BBBBBBBBBBBB..',
    '..BVVVVBBVVVVB..',
    '..BVHHVBBVHHVB..',
    '..BVVVVBBVVVVB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  bolt: [
    '................',
    '......BBBB......',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '...BBMMMMMMBB...',
    '...BMVVVVVVMB...',
    '.B.BMVHHHHVMB.B.',
    '.B.BMVHHHHVMB.B.',
    '.M.BMVVVVVVMB.M.',
    '...BBMMMMMMBB...',
    '...BBBBBBBBBB...',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................',
    '................'
  ],
  atlas: [
    '................',
    '................',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BBMMMMMMMMBB..',
    '..BMVVVVVVVVMB..',
    '..BMVHHVVHHVMB..',
    '..BMVHHVVHHVMB..',
    '..BMVVVVVVVVMB..',
    '..BBMMMMMMMMBB..',
    '...BBBBBBBBBB...',
    '.....BBBBBB.....',
    '................',
    '....MMMMMMMM....',
    '................'
  ],
  spectre: [
    '................',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVVVVVVVVB..',
    '..BVHHVVVVHHVB..',
    '..BVHHVVVVHHVB..',
    '..BVVVVVVVVVVB..',
    '..BVVVHHHHVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBBBBBBBBBBB..',
    '..BB.BB..BB.BB..',
    '................',
    '.....MM..MM.....',
    '................'
  ],
  echo: [
    '................',
    '.......BB.......',
    '................',
    '.....BBBBBB.....',
    '....BBBBBBBB....',
    '..B.BBBBBBBB.B..',
    '.B..BVVVVVVB..B.',
    '.B..BVHVVHVB..B.',
    '.B..BVHVVHVB..B.',
    '.B..BVVVVVVB..B.',
    '..B.BBBBBBBB.B..',
    '....BBBBBBBB....',
    '....BBBBBBBB....',
    '.....MMMMMM.....',
    '................',
    '................'
  ],
  pixel: [
    '................',
    '................',
    '....B......B....',
    '................',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVVVVVVVVB..',
    '..BVHHVVVVHHVB..',
    '..BVVVVVVVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBHBBHHBBHBB..',
    '..BBBBBBBBBBBB..',
    '...BBBBBBBBBB...',
    '....MMMMMMMM....',
    '................',
    '................'
  ],
  titan: [
    '................',
    '...BB......BB...',
    '..BB........BB..',
    '................',
    '...BBBBBBBBBB...',
    '.BBBBBBBBBBBBBB.',
    '.BMMMMBBBBMMMMB.',
    '.BVHHVBBBBVHHVB.',
    '.BVVVVBBBBVVVVB.',
    '.BBBBBBBBBBBBBB.',
    '.BBBBBBBBBBBBBB.',
    '..BBBVVVVVVBBB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  gizmo: [
    '................',
    '....BBBBBBBB....',
    '...B........B...',
    '................',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BVVVBBBBVVVB..',
    '..BVHVBBBBVHVB..',
    '..BVVVBBBBVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBBVVVVVVBBB..',
    '..BBBBBBBBBBBB..',
    '...BBBBBBBBBB...',
    '...MM......MM...',
    '................',
    '................'
  ],
  flux: [
    '................',
    '................',
    '..BBBB....BBBB..',
    '.BVHHVB..BVHHVB.',
    '.BVVVVB..BVVVVB.',
    '..BBBB....BBBB..',
    '................',
    '....BBBBBBBB....',
    '..BBBBBBBBBBBB..',
    '..BBBBBBBBBBBB..',
    '..BBVBBBBBBVBB..',
    '..BBBVVVVVVBBB..',
    '...BBBBBBBBBB...',
    '....MMMMMMMM....',
    '................',
    '................'
  ],
  zenith: [
    '................',
    '.....BBBBBB.....',
    '....B......B....',
    '.....BBBBBB.....',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BVVVVVVVVVVB..',
    '..BVHHVVVVHHVB..',
    '..BVVVVVVVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBBBBBBBBBBB..',
    '...BBBBBBBBBB...',
    '.....MMMMMM.....',
    '................',
    '................'
  ]
};

const CREW_BOT_JOY: Readonly<Record<CrewBotSpriteId, readonly (readonly [number, number])[]>> = {
  envoy: [[5, 7], [4, 8], [6, 8], [10, 7], [11, 8], [9, 8]],
  vanguard: [[5, 7], [4, 8], [6, 8], [10, 7], [11, 8], [9, 8]],
  nova: [[3, 5], [4, 5], [2, 6], [5, 6], [12, 5], [11, 5], [13, 6], [10, 6]],
  sentinel: [[3, 7], [4, 7], [2, 8], [5, 8], [12, 7], [11, 7], [13, 8], [10, 8]],
  orbit: [[5, 7], [4, 8], [6, 8], [10, 7], [11, 8], [9, 8]],
  spark: [[5, 8], [4, 9], [6, 9], [10, 8], [11, 9], [9, 9]],
  forge: [[4, 7], [5, 7], [3, 8], [6, 8], [11, 7], [10, 7], [12, 8], [9, 8]],
  astro: [[4, 7], [3, 8], [5, 8], [11, 7], [12, 8], [10, 8]],
  cipher: [[4, 7], [3, 8], [5, 8], [11, 7], [12, 8], [10, 8]],
  prism: [[4, 10], [5, 10], [3, 11], [6, 11], [11, 10], [10, 10], [12, 11], [9, 11]],
  bolt: [[6, 7], [7, 7], [5, 8], [9, 7], [8, 7], [10, 8]],
  atlas: [[5, 7], [4, 8], [6, 8], [10, 7], [11, 8], [9, 8]],
  spectre: [[4, 6], [3, 7], [5, 7], [11, 6], [12, 7], [10, 7]],
  echo: [[6, 7], [5, 8], [7, 8], [9, 7], [10, 8], [8, 8]],
  pixel: [[4, 7], [3, 8], [5, 8], [11, 7], [12, 8], [10, 8]],
  titan: [[3, 7], [4, 7], [2, 8], [5, 8], [12, 7], [11, 7], [13, 8], [10, 8]],
  gizmo: [[4, 7], [3, 8], [5, 8], [11, 7], [12, 8], [10, 8]],
  flux: [[3, 3], [4, 3], [2, 4], [5, 4], [12, 3], [11, 3], [13, 4], [10, 4]],
  zenith: [[4, 8], [3, 9], [5, 9], [11, 8], [12, 9], [10, 9]]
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
  atlas: 'Atlas',
  spectre: 'Spectre',
  echo: 'Echo',
  pixel: 'Pixel',
  titan: 'Titan',
  gizmo: 'Gizmo',
  flux: 'Flux',
  zenith: 'Zenith'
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
  'atlas',
  'spectre',
  'echo',
  'pixel',
  'titan',
  'gizmo',
  'flux',
  'zenith'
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

function buildSpriteDef<T extends RobotSpriteId>(
  id: T,
  name: string,
  rows: readonly string[],
  joy: readonly (readonly [number, number])[]
) {
  const silhouetteRects = compressSilhouetteRows(rows);
  const top = silhouetteRects[0].y;
  const bottom = silhouetteRects[silhouetteRects.length - 1].y + 1;
  return {
    id,
    name,
    rows,
    joy,
    viewBox: `0 ${(top + bottom - rows.length) / 2} 16 16`,
    rects: compressSpriteRows(rows),
    silhouetteRects
  };
}

export const ROGER_BOT_DEF: RobotSpriteDefinition = buildSpriteDef(
  'roger',
  'Roger',
  ROGER_APP_AVATAR_ROWS,
  ROGER_APP_AVATAR_JOY
);

function buildCrewBotDefs(): Readonly<Record<CrewBotSpriteId, CrewBotDefinition>> {
  const defs = {} as Record<CrewBotSpriteId, CrewBotDefinition>;
  for (const id of CREW_BOT_ORDER) {
    defs[id] = buildSpriteDef(id, CREW_BOT_NAMES[id], RAW_CREW_SPRITES[id], CREW_BOT_JOY[id]);
  }
  return defs;
}

export const CREW_BOT_DEFS: Readonly<Record<CrewBotSpriteId, CrewBotDefinition>> = buildCrewBotDefs();

export const ROBOT_SPRITE_DEFS: Readonly<Record<RobotSpriteId, RobotSpriteDefinition>> = {
  roger: ROGER_BOT_DEF,
  ...CREW_BOT_DEFS
};

export const ROBOT_SPRITE_ORDER: readonly RobotSpriteId[] = ['roger', ...CREW_BOT_ORDER];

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

  for (const id of taskIds) {
    const existing = previous[id];
    if (existing) {
      result[id] = existing;
      usedBots.add(existing.botId);
      usedPalettes.add(existing.palette.id);
    }
  }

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
        durationSec: useTwoRings ? 108 : 100,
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
      durationSec: 152,
      clockwise: false
    };
  });
}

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
