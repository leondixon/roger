import { expect, test } from 'bun:test';
import { BOT_SWATCHES, getEffectiveSwatch, getSwatch } from '../src/lib/colors';

test('finds every swatch by hex in either case', () => {
  for (const swatch of BOT_SWATCHES) {
    expect(getSwatch(swatch.hex)).toBe(swatch);
    expect(getSwatch(swatch.hex.toUpperCase())).toBe(swatch);
  }
});

test('falls back to red for unknown colours', () => {
  expect(getSwatch('#123456').id).toBe('red');
});

test('lets the Graphite and Blue accents override the bot colour', () => {
  expect(getEffectiveSwatch('#14c370', 'Graphite').id).toBe('gray');
  expect(getEffectiveSwatch('#14c370', 'Blue').id).toBe('blue');
});

test('keeps the bot colour for other accents', () => {
  expect(getEffectiveSwatch('#14c370', 'Default').id).toBe('green');
});
