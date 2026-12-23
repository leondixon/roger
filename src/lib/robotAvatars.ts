export const ROBOT_AVATAR_IDS = [
  'roger',
  'envoy',
  'vanguard',
  'sentinel',
  'astro',
  'spectre',
  'forge',
  'nova',
  'bolt',
  'echo',
  'pixel',
  'titan',
  'spark',
  'orbit',
  'gizmo',
  'cipher',
  'atlas',
  'prism',
  'flux',
  'zenith'
] as const;

export type RobotAvatarId = (typeof ROBOT_AVATAR_IDS)[number];

export interface RobotAvatarDef {
  readonly id: RobotAvatarId;
  readonly name: string;
  readonly archetype: string;
  readonly tagline: string;
  readonly src: string;
  readonly defaultAccent: string;
}

// Relative paths because vite.config.ts uses `base: './'` (Electron loads from file://).
export const ROBOT_AVATARS: readonly RobotAvatarDef[] = [
  { id: 'roger', name: 'Roger', archetype: 'Flagship', tagline: 'V-antennae box mascot', src: './avatars/roger.png', defaultAccent: '#d49a24' },
  { id: 'envoy', name: 'Envoy', archetype: 'Protocol', tagline: 'Dome-top spring comms unit', src: './avatars/envoy.png', defaultAccent: '#5e6ad2' },
  { id: 'vanguard', name: 'Vanguard', archetype: 'Tactical', tagline: 'Wide-visor armored helmet', src: './avatars/vanguard.png', defaultAccent: '#3fb950' },
  { id: 'sentinel', name: 'Sentinel', archetype: 'Inspector', tagline: 'Tapered angular recon droid', src: './avatars/sentinel.png', defaultAccent: '#f59e0b' },
  { id: 'astro', name: 'Astro', archetype: 'Utility', tagline: 'Tall cylindrical systems unit', src: './avatars/astro.png', defaultAccent: '#3b82f6' },
  { id: 'spectre', name: 'Spectre', archetype: 'Retro', tagline: 'CRT monitor terminal bot', src: './avatars/spectre.png', defaultAccent: '#ef4444' },
  { id: 'forge', name: 'Forge', archetype: 'Engineer', tagline: 'Heavy industrial jaw frame', src: './avatars/forge.png', defaultAccent: '#84a98c' },
  { id: 'nova', name: 'Nova', archetype: 'Scout', tagline: 'Twin binocular optic unit', src: './avatars/nova.png', defaultAccent: '#06b6d4' },
  { id: 'bolt', name: 'Bolt', archetype: 'Camera', tagline: 'Cyclops mono-lens observer', src: './avatars/bolt.png', defaultAccent: '#eab308' },
  { id: 'echo', name: 'Echo', archetype: 'Radar', tagline: 'Satellite dish relay head', src: './avatars/echo.png', defaultAccent: '#8b5cf6' },
  { id: 'pixel', name: 'Pixel', archetype: 'Arcade', tagline: 'Classic 8-bit grille bot', src: './avatars/pixel.png', defaultAccent: '#ec4899' },
  { id: 'titan', name: 'Titan', archetype: 'Heavy', tagline: 'Horned crown battle mech', src: './avatars/titan.png', defaultAccent: '#f97316' },
  { id: 'spark', name: 'Spark', archetype: 'Energy', tagline: 'Twin-prong tesla coil bot', src: './avatars/spark.png', defaultAccent: '#14b8a6' },
  { id: 'orbit', name: 'Orbit', archetype: 'Orbital', tagline: 'Winged spherical space droid', src: './avatars/orbit.png', defaultAccent: '#6366f1' },
  { id: 'gizmo', name: 'Gizmo', archetype: 'Audio', tagline: 'Stereo boombox chassis', src: './avatars/gizmo.png', defaultAccent: '#a855f7' },
  { id: 'cipher', name: 'Cipher', archetype: 'Stealth', tagline: 'Diamond faceted cyber drone', src: './avatars/cipher.png', defaultAccent: '#10b981' },
  { id: 'atlas', name: 'Atlas', archetype: 'Deep', tagline: 'Bolted diver helmet mech', src: './avatars/atlas.png', defaultAccent: '#0ea5e9' },
  { id: 'prism', name: 'Prism', archetype: 'Sensor', tagline: 'Tri-optic recon array', src: './avatars/prism.png', defaultAccent: '#d946ef' },
  { id: 'flux', name: 'Flux', archetype: 'Periscope', tagline: 'Dual eye-stalk explorer', src: './avatars/flux.png', defaultAccent: '#22c55e' },
  { id: 'zenith', name: 'Zenith', archetype: 'Oracle', tagline: 'Floating halo minimalist droid', src: './avatars/zenith.png', defaultAccent: '#facc15' }
];

const BUILTIN_DEFAULTS: Readonly<Record<string, RobotAvatarId>> = {
  pm: 'envoy',
  eng: 'vanguard',
  qa: 'sentinel'
};

export function isRobotAvatarId(id: unknown): id is RobotAvatarId {
  return typeof id === 'string' && (ROBOT_AVATAR_IDS as readonly string[]).includes(id);
}

export function getRobotAvatar(id: string | null | undefined): RobotAvatarDef | undefined {
  return ROBOT_AVATARS.find((a) => a.id === id);
}

function hashString(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

export interface AvatarColorTheme {
  readonly id: string;
  readonly name: string;
  readonly accent: string;
  /** CSS hue-rotate degrees applied to the amber base robot sprites. */
  readonly hueRotate: number;
  /** CSS saturate multiplier to keep shifted hues crisp on dark backgrounds. */
  readonly saturate: number;
}

export const AVATAR_COLOR_THEMES: readonly AvatarColorTheme[] = [
  { id: 'amber', name: 'Amber', accent: '#e5a928', hueRotate: 0, saturate: 1 },
  { id: 'cyan', name: 'Cyan', accent: '#22d3ee', hueRotate: 145, saturate: 1.15 },
  { id: 'emerald', name: 'Emerald', accent: '#4ade80', hueRotate: 75, saturate: 1.1 },
  { id: 'coral', name: 'Coral', accent: '#f87171', hueRotate: 325, saturate: 1.15 },
  { id: 'rose', name: 'Rose', accent: '#f472b6', hueRotate: 290, saturate: 1.15 },
  { id: 'magenta', name: 'Magenta', accent: '#e879f9', hueRotate: 255, saturate: 1.15 },
  { id: 'violet', name: 'Violet', accent: '#a78bfa', hueRotate: 220, saturate: 1.15 },
  { id: 'sky', name: 'Sky', accent: '#60a5fa', hueRotate: 180, saturate: 1.15 },
  { id: 'teal', name: 'Teal', accent: '#2dd4bf', hueRotate: 115, saturate: 1.1 },
  { id: 'tangerine', name: 'Tangerine', accent: '#fb923c', hueRotate: 348, saturate: 1.15 },
  { id: 'lime', name: 'Lime', accent: '#a3e635', hueRotate: 42, saturate: 1.15 },
  { id: 'crimson', name: 'Crimson', accent: '#fb7185', hueRotate: 308, saturate: 1.2 }
];

export function avatarImageFilter(hueRotate?: number, saturate?: number): string | undefined {
  const h = hueRotate ?? 0;
  const s = saturate ?? 1;
  if (h === 0 && s === 1) return undefined;
  const parts: string[] = [];
  if (h !== 0) parts.push(`hue-rotate(${h}deg)`);
  if (s !== 1) parts.push(`saturate(${s})`);
  return parts.join(' ');
}

export function resolvePersonaAvatar(persona: {
  id?: string;
  name?: string;
  avatar?: string | null;
}): RobotAvatarId {
  if (isRobotAvatarId(persona.avatar)) return persona.avatar;
  if (persona.id && BUILTIN_DEFAULTS[persona.id]) return BUILTIN_DEFAULTS[persona.id];
  const seed = persona.id || persona.name || 'roger';
  return ROBOT_AVATARS[hashString(seed) % ROBOT_AVATARS.length].id;
}
