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

// why: capsule sprites have intentional detached parts (stands, halos, pips, ear pods, eye pods).
const EXPECTED_PARTS = {
  roger: 2,
  envoy: 4,
  vanguard: 4,
  nova: 3,
  sentinel: 2,
  orbit: 1,
  spark: 3,
  forge: 3,
  astro: 3,
  cipher: 2,
  prism: 2,
  bolt: 4,
  atlas: 4,
  spectre: 3,
  echo: 4,
  pixel: 3,
  titan: 3,
  gizmo: 2,
  flux: 3,
  zenith: 2
};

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
