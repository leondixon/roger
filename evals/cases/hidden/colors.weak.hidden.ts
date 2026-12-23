import { expect, test } from 'bun:test';
import { getEffectiveSwatch, getSwatch } from '../src/lib/colors';

test('finds a swatch and applies the accent overrides', () => {
  expect(getSwatch('#14c370').id).toBe('green');
  expect(getSwatch('#123456').id).toBe('red');
  expect(getEffectiveSwatch('#14c370', 'Graphite').id).toBe('gray');
  expect(getEffectiveSwatch('#14c370', 'Blue').id).toBe('blue');
});
