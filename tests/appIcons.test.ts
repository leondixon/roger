import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

const ROOT = resolve(import.meta.dir, '..');

function readPngHeader(filePath: string) {
  const buf = readFileSync(filePath);
  const signature = buf.subarray(0, 8);
  expect(signature.equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))).toBe(true);
  const width = buf.readUInt32BE(16);
  const height = buf.readUInt32BE(20);
  const colorType = buf.readUInt8(25);
  return { width, height, colorType };
}

describe('app icons', () => {
  test('ships a macOS RGBA squircle icon alongside the square icon and .icns bundle', () => {
    const macPng = readPngHeader(resolve(ROOT, 'electron', 'icon-mac.png'));
    expect(macPng.width).toBe(512);
    expect(macPng.height).toBe(512);
    expect(macPng.colorType).toBe(6); // Truecolor with alpha for rounded transparent corners

    const defaultPng = readPngHeader(resolve(ROOT, 'electron', 'icon.png'));
    expect(defaultPng.width).toBe(512);
    expect(defaultPng.height).toBe(512);

    const icns = readFileSync(resolve(ROOT, 'build', 'icon.icns'));
    expect(icns.subarray(0, 4).toString('ascii')).toBe('icns');
    expect(icns.length).toBeGreaterThan(10_000);
  });

  test('electron main selects icon-mac.png on macOS and preserves bundle icon when packaged', () => {
    const mainSource = readFileSync(resolve(ROOT, 'electron', 'main.cjs'), 'utf8');
    expect(mainSource).toContain("if (platform === 'darwin')");
    expect(mainSource).toContain("'icon-mac.png'");
    expect(mainSource).toContain('process.platform === \'darwin\' && app.dock && !app.isPackaged');
  });
});
