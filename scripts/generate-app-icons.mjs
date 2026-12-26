#!/usr/bin/env node
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';

const GRID = 16;
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

const PALETTE = {
  '.': [0x15, 0x16, 0x19, 0xff],
  B: [0xd4, 0x9a, 0x24, 0xff],
  M: [0xa8, 0x72, 0x1c, 0xff],
  H: [0xea, 0xd2, 0x92, 0xff],
  V: [0x15, 0x16, 0x19, 0xff]
};

const ROGER_ICON_ROWS = [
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

const OUTPUTS = [
  { path: resolve(ROOT, 'electron', 'icon.png'), cell: 32 },
  { path: resolve(ROOT, 'public', 'icon.png'), cell: 16 },
  { path: resolve(ROOT, 'public', 'favicon.png'), cell: 4 }
];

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

function encodePng(rows, cell) {
  const size = GRID * cell;
  const stride = size * 4 + 1;
  const raw = Buffer.alloc(stride * size);
  for (let y = 0; y < size; y++) {
    const line = rows[Math.floor(y / cell)];
    raw[y * stride] = 0;
    for (let x = 0; x < size; x++) {
      const rgba = PALETTE[line[Math.floor(x / cell)]];
      raw.set(rgba, y * stride + 1 + x * 4);
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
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
for (const { path: file, cell } of OUTPUTS) {
  const png = encodePng(ROGER_ICON_ROWS, cell);
  if (checkOnly) {
    if (!existsSync(file) || !readFileSync(file).equals(png)) stale.push(file);
  } else {
    writeFileSync(file, png);
  }
}

if (checkOnly && stale.length) {
  console.error(`Stale app icons (run without --check to regenerate): ${stale.join(', ')}`);
  process.exit(1);
}
console.log(`${checkOnly ? 'Verified' : 'Wrote'} ${OUTPUTS.length} app icons`);
