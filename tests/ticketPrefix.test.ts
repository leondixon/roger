import { describe, expect, test } from 'bun:test';
import {
  matchingLinearTeamKey,
  normalizeTicketPrefix,
  suggestTicketPrefix,
  TICKET_PREFIX_RE,
  validateTicketPrefix
} from '../src/lib/ticketPrefix';

describe('ticketPrefix', () => {
  test('normalizeTicketPrefix trims and uppercases', () => {
    expect(normalizeTicketPrefix('  aoes ')).toBe('AOES');
    expect(normalizeTicketPrefix('r2d2')).toBe('R2D2');
    expect(normalizeTicketPrefix('')).toBe('');
  });

  test('TICKET_PREFIX_RE matches 2-6 uppercase alphanumerics starting with a letter', () => {
    expect(TICKET_PREFIX_RE.test('AO')).toBe(true);
    expect(TICKET_PREFIX_RE.test('AOES')).toBe(true);
    expect(TICKET_PREFIX_RE.test('A1B2C3')).toBe(true);
    expect(TICKET_PREFIX_RE.test('A')).toBe(false);
    expect(TICKET_PREFIX_RE.test('ABCDEFG')).toBe(false);
    expect(TICKET_PREFIX_RE.test('1AB')).toBe(false);
    expect(TICKET_PREFIX_RE.test('ao')).toBe(false);
    expect(TICKET_PREFIX_RE.test('A-B')).toBe(false);
  });

  test('validateTicketPrefix checks format and uniqueness excluding self', () => {
    const projects = [
      { id: 'p1', name: 'roger', ticket_prefix: 'ROGER' },
      { id: 'p2', name: 'aoe-stats', ticket_prefix: 'AOES' }
    ];
    expect(validateTicketPrefix('', projects)).toBe(
      'Use 2–6 uppercase letters or digits, starting with a letter.'
    );
    expect(validateTicketPrefix('A', projects)).toBe(
      'Use 2–6 uppercase letters or digits, starting with a letter.'
    );
    expect(validateTicketPrefix('12AB', projects)).toBe(
      'Use 2–6 uppercase letters or digits, starting with a letter.'
    );
    expect(validateTicketPrefix('ABCDEFG', projects)).toBe(
      'Use 2–6 uppercase letters or digits, starting with a letter.'
    );
    expect(validateTicketPrefix('roger', projects)).toBe('Already used by roger.');
    expect(validateTicketPrefix('roger', projects, 'p1')).toBeNull();
    expect(validateTicketPrefix('NEW1', projects)).toBeNull();
  });

  test('suggestTicketPrefix generates expected defaults and avoids collisions', () => {
    const empty = new Set<string>();
    expect(suggestTicketPrefix('roger', empty)).toBe('ROGER');
    expect(suggestTicketPrefix('aoe', empty)).toBe('AOE');
    expect(suggestTicketPrefix('aoe', empty, new Set(['AOE']))).toBe('RAOE');
    expect(suggestTicketPrefix('aoe-stats', empty)).toBe('AOES');
    expect(suggestTicketPrefix('aoe-stats', new Set(['AOES']))).toBe('AOS');
    expect(suggestTicketPrefix('aoe-stats', new Set(['AOES', 'AOS']))).toBe('STATS');
    expect(suggestTicketPrefix('video-engine', empty)).toBe('VIDE');
    expect(suggestTicketPrefix('agents', empty)).toBe('AGENT');
    expect(suggestTicketPrefix('pixel-fruit-shop', empty)).toBe('PFS');
    expect(suggestTicketPrefix('pixelFruitShop', empty)).toBe('PFS');
    expect(suggestTicketPrefix('HTTPSServer', empty)).toBe('HTTS');
    expect(suggestTicketPrefix('', empty)).toBe('PRJ');
    expect(suggestTicketPrefix('', new Set(['PRJ']))).toBe('PRJ2');
    expect(
      suggestTicketPrefix(
        'aoe',
        new Set(['AOE', 'RAOE', 'AO']),
        new Set(['AOE2'])
      )
    ).toBe('AOE3');
    expect(
      suggestTicketPrefix('roger', new Set(['ROGER', 'ROGE', 'ROG', 'RO', 'RGR', 'RROGER', 'RROG']))
    ).toBe('ROGER2');
  });

  test('matchingLinearTeamKey detects conflicts across projects, current keys, and workspace keys', () => {
    const projects = [{ linear_team_keys: ['ENG'] }, { linear_team_keys: ['OPS'] }];
    expect(matchingLinearTeamKey('eng', projects, [])).toBe('ENG');
    expect(matchingLinearTeamKey('ops', projects, [])).toBe('OPS');
    expect(matchingLinearTeamKey('aoe', projects, ['aoe'])).toBe('AOE');
    expect(matchingLinearTeamKey('lin', projects, [], ['LIN'])).toBe('LIN');
    expect(matchingLinearTeamKey('roger', projects, ['AOE'], ['ENG'])).toBeNull();
    expect(matchingLinearTeamKey('  ', projects, ['AOE'], ['ENG'])).toBeNull();
  });
});
