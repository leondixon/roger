#!/usr/bin/env node
/**
 * Deterministic, zero-dependency generator for `public/avatars/*.png`.
 *
 * Each robot is a 16×16 logical sprite exported edge-to-edge as a 256×256 RGBA PNG
 * (16 device px per cell) so 16/24/32/40px CSS sizes at @1x/@2x scale by exact integers.
 *
 *   node scripts/generate-robot-avatars.mjs          # (re)write all PNGs
 *   node scripts/generate-robot-avatars.mjs --check  # fail if any PNG differs from source
 */
import { readFileSync, writeFileSync, existsSync } from 'node:fs';
import { deflateSync } from 'node:zlib';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const GRID = 16;
const CELL = 16;
const SIZE = GRID * CELL;
const OUT_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..', 'public', 'avatars');

// Background stays transparent so the CSS hue-rotate theme filter can never tint the plate.
const PALETTE = {
  '.': [0x00, 0x00, 0x00, 0x00],
  B: [0xd4, 0x9a, 0x24, 0xff],
  M: [0xa8, 0x72, 0x1c, 0xff],
  H: [0xea, 0xd2, 0x92, 0xff],
  V: [0x15, 0x16, 0x19, 0xff]
};

/* prettier-ignore */
const SPRITES = {
  roger: [
    '................',
    '...H........H...',
    '....B......B....',
    '.....B....B.....',
    '......B..B......',
    '..BBBBBBBBBBBB..',
    '..BVVVVVVVVVVB..',
    '.MBVHHVVVVHHVBM.',
    '.MBVHHVVVVHHVBM.',
    '..BVVVVVVVVVVB..',
    '..BBBBBBBBBBBB..',
    '..BBVBBBBBBVBB..',
    '..BBBVVVVVVBBB..',
    '..MMMMMMMMMMMM..',
    '................',
    '................'
  ],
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
  spectre: [
    '................',
    '................',
    '..BBBBBBBBBBBB..',
    '.BBBBBBBBBBBBBB.',
    '.BBVVVVVVVVVVBB.',
    '.BVVVVVVVVVVVVB.',
    '.BVVVHHVVHHVVVB.',
    '.BVVVHHVVHHVVVB.',
    '.BVVVVVVVVVVVVB.',
    '.BVVHVVVVVVHVVB.',
    '.BVVVHHHHHHVVVB.',
    '.BBVVVVVVVVVVBB.',
    '.BBBBBBBBBBBBBB.',
    '......BBBB......',
    '....MMMMMMMM....',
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
  echo: [
    '................',
    '...B...HH...B...',
    '...BB..BB..BB...',
    '....BBBBBBBB....',
    '.......BB.......',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '.MBBVVBBBBVVBBM.',
    '.MBBVVBBBBVVBBM.',
    '..BBBBBBBBBBBB..',
    '..BBVBBBBBBVBB..',
    '..BBBVVVVVVBBB..',
    '...BBBBBBBBBB...',
    '....MMMMMMMM....',
    '................',
    '................'
  ],
  pixel: [
    '................',
    '................',
    '....H......H....',
    '....B......B....',
    '..BBBBBBBBBBBB..',
    '..BBBBBBBBBBBB..',
    '.MBVVVVBBVVVVBM.',
    '.MBVHHVBBVHHVBM.',
    '.MBVVVVBBVVVVBM.',
    '..BBBBBBBBBBBB..',
    '..BBVVBVVBVVBB..',
    '..BBVVBVVBVVBB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  titan: [
    '................',
    '...B...HH...B...',
    '..BB...BB...BB..',
    '..BB..BBBB..BB..',
    '..BBBBBBBBBBBB..',
    '.BBBBBBBBBBBBBB.',
    '.BBMMMMBBMMMMBB.',
    '.BBVHHVBBVHHVBB.',
    '.BBVVVVBBVVVVBB.',
    '.BBBBBBBBBBBBBB.',
    '.MBBBBBBBBBBBBM.',
    '..BBVVBVVBVVBB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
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
  gizmo: [
    '................',
    '................',
    '....BBBBBBBB....',
    '....B......B....',
    '....B......B....',
    '.BBBBBBBBBBBBBB.',
    '.BBVVBBBBBBVVBB.',
    '.BVHHVBBBBVHHVB.',
    '.BVHHVBBBBVHHVB.',
    '.BBVVBBBBBBVVBB.',
    '.BBBBBBBBBBBBBB.',
    '.BBBBVVVVVVBBBB.',
    '.BBBBBBBBBBBBBB.',
    '..MM........MM..',
    '................',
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
  flux: [
    '................',
    '................',
    '..BBBB....BBBB..',
    '.BVHHVB..BVHHVB.',
    '.BVVVVB..BVVVVB.',
    '..BBBB....BBBB..',
    '...BB......BB...',
    '...BB......BB...',
    '..BBBBBBBBBBBB..',
    '..BBBBBBBBBBBB..',
    '..BBVBBBBBBVBB..',
    '..BBBVVVVVVBBB..',
    '..BBBBBBBBBBBB..',
    '...MMMMMMMMMM...',
    '................',
    '................'
  ],
  zenith: [
    '................',
    '.....HHHHHH.....',
    '....H......H....',
    '.....HHHHHH.....',
    '................',
    '.....BBBBBB.....',
    '...BBBBBBBBBB...',
    '..BBBBBBBBBBBB..',
    '..BBVVBBBBVVBB..',
    '..BBVVBBBBVVBB..',
    '..BBBBBBBBBBBB..',
    '..BBBBBVVBBBBB..',
    '...BBBBBBBBBB...',
    '.....MMMMMM.....',
    '................',
    '................'
  ]
};

// Zenith's halo is deliberately detached; every other part of every robot must touch its body.
const EXPECTED_PARTS = { zenith: 2 };

const CORNERS = [
  [1, 1],
  [1, GRID - 2],
  [GRID - 2, 1],
  [GRID - 2, GRID - 2]
];

function validate(id, rows) {
  const fail = (msg) => {
    throw new Error(`[${id}] ${msg}`);
  };
  if (rows.length !== GRID) fail(`expected ${GRID} rows, got ${rows.length}`);
  rows.forEach((row, r) => {
    if (row.length !== GRID) fail(`row ${r} has ${row.length} cells, expected ${GRID}`);
    for (let c = 0; c < GRID; c++) {
      const ch = row[c];
      if (!(ch in PALETTE)) fail(`row ${r} col ${c}: unknown ink "${ch}"`);
      if (ch !== row[GRID - 1 - c]) fail(`row ${r} col ${c}: breaks mirror symmetry`);
      const opaque = ch !== '.';
      const onRing = r === 0 || c === 0 || r === GRID - 1 || c === GRID - 1;
      if (opaque && onRing) fail(`row ${r} col ${c}: opaque cell on the transparent outer ring`);
      if (opaque && CORNERS.some(([cr, cc]) => cr === r && cc === c)) {
        fail(`row ${r} col ${c}: opaque cell in a rounded-mask corner`);
      }
      // Circle mode (50% radius) clips cells whose centre falls outside the inscribed circle.
      const dx = c + 0.5 - GRID / 2;
      const dy = r + 0.5 - GRID / 2;
      if (opaque && dx * dx + dy * dy > (GRID / 2) ** 2) fail(`row ${r} col ${c}: outside circle mask`);
      // VOID on the silhouette edge vanishes into the #151619 avatar plate.
      if (ch === 'V') {
        for (const [nr, nc] of [[r - 1, c], [r + 1, c], [r, c - 1], [r, c + 1]]) {
          if (rows[nr][nc] === '.') fail(`row ${r} col ${c}: VOID touches the transparent exterior`);
        }
      }
    }
  });

  const seen = rows.map((row) => [...row].map(() => false));
  let parts = 0;
  for (let r = 0; r < GRID; r++) {
    for (let c = 0; c < GRID; c++) {
      if (rows[r][c] === '.' || seen[r][c]) continue;
      parts++;
      const stack = [[r, c]];
      seen[r][c] = true;
      while (stack.length) {
        const [cr, cc] = stack.pop();
        for (let dr = -1; dr <= 1; dr++) {
          for (let dc = -1; dc <= 1; dc++) {
            const nr = cr + dr;
            const nc = cc + dc;
            if (nr < 0 || nc < 0 || nr >= GRID || nc >= GRID) continue;
            if (rows[nr][nc] === '.' || seen[nr][nc]) continue;
            seen[nr][nc] = true;
            stack.push([nr, nc]);
          }
        }
      }
    }
  }
  const expected = EXPECTED_PARTS[id] ?? 1;
  if (parts !== expected) fail(`has ${parts} disconnected parts, expected ${expected}`);
}

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(buf) {
  let c = 0xffffffff;
  for (const byte of buf) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}

function encodePng(rows) {
  const stride = SIZE * 4 + 1;
  const raw = Buffer.alloc(stride * SIZE);
  for (let y = 0; y < SIZE; y++) {
    const line = rows[Math.floor(y / CELL)];
    raw[y * stride] = 0;
    for (let x = 0; x < SIZE; x++) {
      const rgba = PALETTE[line[Math.floor(x / CELL)]];
      raw.set(rgba, y * stride + 1 + x * 4);
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(SIZE, 0);
  ihdr.writeUInt32BE(SIZE, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0))
  ]);
}

const checkOnly = process.argv.includes('--check');
const stale = [];
for (const [id, rows] of Object.entries(SPRITES)) {
  validate(id, rows);
  const png = encodePng(rows);
  const file = resolve(OUT_DIR, `${id}.png`);
  if (checkOnly) {
    if (!existsSync(file) || !readFileSync(file).equals(png)) stale.push(id);
  } else {
    writeFileSync(file, png);
  }
}

if (checkOnly && stale.length) {
  console.error(`Stale avatars (run without --check to regenerate): ${stale.join(', ')}`);
  process.exit(1);
}
console.log(`${checkOnly ? 'Verified' : 'Wrote'} ${Object.keys(SPRITES).length} avatars in ${OUT_DIR}`);
