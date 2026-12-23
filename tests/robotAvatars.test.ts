import { describe, expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { inflateSync } from 'node:zlib';
import {
  AVATAR_COLOR_THEMES,
  ROBOT_AVATARS,
  avatarImageFilter,
  getRobotAvatar,
  isRobotAvatarId,
  resolvePersonaAvatar
} from '../src/lib/robotAvatars';

describe('ROBOT_AVATARS', () => {
  test('has 20 unique avatars with relative png paths and existing assets', () => {
    expect(ROBOT_AVATARS).toHaveLength(20);
    expect(ROBOT_AVATARS[0].id).toBe('roger');
    expect(new Set(ROBOT_AVATARS.map((a) => a.id)).size).toBe(20);
    for (const a of ROBOT_AVATARS) {
      expect(a.src).toBe(`./avatars/${a.id}.png`);
      expect(existsSync(resolve(import.meta.dir, '..', 'public', 'avatars', `${a.id}.png`))).toBe(true);
      expect(a.defaultAccent).toMatch(/^#[0-9a-f]{6}$/i);
      expect(a.name.length).toBeGreaterThan(0);
      expect(a.archetype.length).toBeGreaterThan(0);
    }
  });

  test('getRobotAvatar / isRobotAvatarId', () => {
    expect(getRobotAvatar('roger')?.name).toBe('Roger');
    expect(getRobotAvatar('zenith')?.name).toBe('Zenith');
    expect(getRobotAvatar('nope')).toBeUndefined();
    expect(getRobotAvatar(null)).toBeUndefined();
    expect(isRobotAvatarId('nova')).toBe(true);
    expect(isRobotAvatarId('bolt')).toBe(true);
    expect(isRobotAvatarId('Nova')).toBe(false);
    expect(isRobotAvatarId(undefined)).toBe(false);
  });
});

describe('resolvePersonaAvatar', () => {
  test('maps builtins to their defaults', () => {
    expect(resolvePersonaAvatar({ id: 'pm', name: 'Maya' })).toBe('envoy');
    expect(resolvePersonaAvatar({ id: 'eng', name: 'Devon' })).toBe('vanguard');
    expect(resolvePersonaAvatar({ id: 'qa', name: 'Sora' })).toBe('sentinel');
  });

  test('explicit valid avatar overrides builtin default', () => {
    expect(resolvePersonaAvatar({ id: 'pm', avatar: 'spectre' })).toBe('spectre');
    expect(resolvePersonaAvatar({ id: 'custom-1', avatar: 'forge' })).toBe('forge');
  });

  test('hashes custom personas deterministically to a valid avatar', () => {
    const ids = new Set(ROBOT_AVATARS.map((a) => a.id));
    const a = resolvePersonaAvatar({ id: 'persona-abc' });
    expect(resolvePersonaAvatar({ id: 'persona-abc' })).toBe(a);
    expect(ids.has(a)).toBe(true);
    const spread = new Set(
      Array.from({ length: 64 }, (_, i) => resolvePersonaAvatar({ id: `p-${i}` }))
    );
    expect(spread.size).toBeGreaterThan(1);
  });

  test('falls back gracefully on unknown or empty avatar values', () => {
    const ids = new Set(ROBOT_AVATARS.map((a) => a.id));
    expect(resolvePersonaAvatar({ id: 'qa', avatar: 'bogus' })).toBe('sentinel');
    expect(resolvePersonaAvatar({ id: 'eng', avatar: '' })).toBe('vanguard');
    expect(resolvePersonaAvatar({ id: 'x', avatar: null })).toBe(resolvePersonaAvatar({ id: 'x' }));
    expect(resolvePersonaAvatar({ name: 'Zed' })).toBe(resolvePersonaAvatar({ id: 'Zed' }));
    expect(ids.has(resolvePersonaAvatar({}))).toBe(true);
    expect(resolvePersonaAvatar({})).toBe(resolvePersonaAvatar({ name: 'roger' }));
  });
});

describe('AVATAR_COLOR_THEMES & swarm member avatars', () => {
  test('exposes distinct hex color themes and CSS filter helper', () => {
    expect(AVATAR_COLOR_THEMES.length).toBeGreaterThanOrEqual(12);
    expect(new Set(AVATAR_COLOR_THEMES.map((t) => t.id)).size).toBe(AVATAR_COLOR_THEMES.length);
    for (const t of AVATAR_COLOR_THEMES) {
      expect(t.accent).toMatch(/^#[0-9a-f]{6}$/i);
    }
    expect(avatarImageFilter(0, 1)).toBeUndefined();
    expect(avatarImageFilter(145, 1.15)).toBe('hue-rotate(145deg) saturate(1.15)');
  });
});

interface DecodedPng {
  width: number;
  height: number;
  colorType: number;
  bitDepth: number;
  px: Uint8Array;
}

function decodePng(file: string): DecodedPng {
  const buf = readFileSync(file);
  expect(buf.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))).toBe(true);
  let pos = 8;
  let width = 0;
  let height = 0;
  let colorType = 0;
  let bitDepth = 0;
  const idat: Buffer[] = [];
  while (pos < buf.length) {
    const len = buf.readUInt32BE(pos);
    const type = buf.toString('ascii', pos + 4, pos + 8);
    const data = buf.subarray(pos + 8, pos + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
    }
    if (type === 'IDAT') idat.push(data);
    pos += 12 + len;
  }
  const bpp = 4;
  const stride = width * bpp;
  const raw = inflateSync(Buffer.concat(idat));
  const px = new Uint8Array(width * height * bpp);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    for (let i = 0; i < stride; i++) {
      const cur = raw[y * (stride + 1) + 1 + i];
      const a = i >= bpp ? px[y * stride + i - bpp] : 0;
      const b = y > 0 ? px[(y - 1) * stride + i] : 0;
      const c = i >= bpp && y > 0 ? px[(y - 1) * stride + i - bpp] : 0;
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
      px[y * stride + i] = (cur + pred) & 0xff;
    }
  }
  return { width, height, colorType, bitDepth, px };
}

const GRID = 16;
const CELL = 16;
const INKS: Record<string, string> = {
  '00000000': '.',
  d49a24ff: 'B',
  a8721cff: 'M',
  ead292ff: 'H',
  '151619ff': 'V'
};

function rgbaHex(px: Uint8Array, i: number): string {
  return Array.from(px.subarray(i, i + 4), (v) => v.toString(16).padStart(2, '0')).join('');
}

/** Collapses a 256×256 sprite to its 16×16 logical grid, failing on any non-uniform cell. */
function logicalGrid(png: DecodedPng): string[][] {
  const grid: string[][] = [];
  for (let r = 0; r < GRID; r++) {
    const row: string[] = [];
    for (let c = 0; c < GRID; c++) {
      const first = rgbaHex(png.px, ((r * CELL) * png.width + c * CELL) * 4);
      for (let y = 0; y < CELL; y++) {
        for (let x = 0; x < CELL; x++) {
          const at = rgbaHex(png.px, ((r * CELL + y) * png.width + c * CELL + x) * 4);
          if (at !== first) throw new Error(`cell (${r},${c}) is not uniform: ${first} vs ${at}`);
        }
      }
      row.push(first);
    }
    grid.push(row);
  }
  return grid;
}

describe('robot avatar PNG assets', () => {
  const sprites = ROBOT_AVATARS.map((a) => {
    const png = decodePng(resolve(import.meta.dir, '..', 'public', 'avatars', `${a.id}.png`));
    return { id: a.id, png, grid: logicalGrid(png) };
  });

  test('are 256×256 8-bit RGBA PNGs on an exact 16×16 logical grid', () => {
    for (const { png, grid } of sprites) {
      expect(png.width).toBe(256);
      expect(png.height).toBe(256);
      expect(png.colorType).toBe(6);
      expect(png.bitDepth).toBe(8);
      expect(grid).toHaveLength(GRID);
    }
  });

  test('use only the transparent + 4-ink palette (no dead #45220d brown)', () => {
    for (const { id, grid } of sprites) {
      for (const cell of grid.flat()) {
        expect(cell.startsWith('45220d')).toBe(false);
        if (!(cell in INKS)) throw new Error(`${id}: unexpected colour #${cell}`);
      }
    }
  });

  test('keep the outer ring and rounded-mask corners fully transparent', () => {
    for (const { id, grid } of sprites) {
      for (let i = 0; i < GRID; i++) {
        for (const [r, c] of [[0, i], [GRID - 1, i], [i, 0], [i, GRID - 1]]) {
          if (grid[r][c] !== '00000000') throw new Error(`${id}: opaque ring cell (${r},${c})`);
        }
      }
      for (const [r, c] of [[1, 1], [1, 14], [14, 1], [14, 14]]) {
        if (grid[r][c] !== '00000000') throw new Error(`${id}: opaque corner cell (${r},${c})`);
      }
      expect(grid.flat().filter((cell) => cell !== '00000000').length).toBeGreaterThan(40);
    }
  });

  test('are perfectly mirror-symmetric across the vertical midline', () => {
    for (const { id, grid } of sprites) {
      grid.forEach((row, r) => {
        for (let c = 0; c < GRID / 2; c++) {
          if (row[c] !== row[GRID - 1 - c]) throw new Error(`${id}: row ${r} col ${c} breaks symmetry`);
        }
      });
    }
  });

  test('never place VOID on the silhouette edge where it vanishes into the plate', () => {
    for (const { id, grid } of sprites) {
      for (let r = 1; r < GRID - 1; r++) {
        for (let c = 1; c < GRID - 1; c++) {
          if (INKS[grid[r][c]] !== 'V') continue;
          for (const [nr, nc] of [[r - 1, c], [r + 1, c], [r, c - 1], [r, c + 1]]) {
            if (grid[nr][nc] === '00000000') throw new Error(`${id}: VOID at (${r},${c}) touches exterior`);
          }
        }
      }
    }
  });

  test('every sprite has a BASE body and VOID face cavities', () => {
    for (const { id, grid } of sprites) {
      const inks = new Set(grid.flat().map((cell) => INKS[cell]));
      if (!inks.has('V')) throw new Error(`${id}: no VOID cavities (eyes/mouth)`);
      if (!inks.has('B')) throw new Error(`${id}: no BASE body`);
    }
  });
});
