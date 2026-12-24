import { describe, expect, test } from 'bun:test';
import {
  linearTicketStatus,
  originalStatusName,
  ticketStatusLabel
} from '../src/lib/ticketStatus';

describe('linearTicketStatus', () => {
  const cases: [string | undefined, string, ReturnType<typeof linearTicketStatus>][] = [
    ['triage', 'Triage', 'triage'],
    ['backlog', 'Icebox', 'backlog'],
    ['unstarted', 'Todo', 'todo'],
    ['unstarted', 'Ready for review', 'todo'],
    ['started', 'In Progress', 'in_progress'],
    ['started', 'In Review', 'in_review'],
    ['started', 'Ready for QA', 'in_review'],
    ['started', 'Aquaplaning', 'in_progress'],
    ['completed', 'Reviewed', 'done'],
    ['canceled', 'Canceled', 'cancelled'],
    ['duplicate', 'Duplicate', 'cancelled'],
    [undefined, 'in-progress', 'in_progress'],
    [undefined, 'Cancelled', 'cancelled'],
    [undefined, 'Duplicate', 'cancelled'],
    ['mystery', 'Done', 'done'],
    ['constructor', 'Parked', null],
    [undefined, '', null]
  ];
  for (const [type, name, expected] of cases) {
    test(`${type ?? 'no type'} "${name}" is ${expected}`, () => {
      expect(linearTicketStatus({ type, name })).toBe(expected);
    });
  }
});

test('an unmapped status keeps the tracker wording', () => {
  expect(ticketStatusLabel(null, 'Parked')).toBe('Parked');
  expect(ticketStatusLabel('in_review', 'Ready for QA')).toBe('In review');
});

test('the original name is given only when it says something different', () => {
  expect(originalStatusName('in_progress', 'In Progress')).toBeNull();
  expect(originalStatusName('cancelled', 'Canceled')).toBeNull();
  expect(originalStatusName('cancelled', 'Duplicate')).toBe('Duplicate');
  expect(originalStatusName('in_review', 'Ready for QA')).toBe('Ready for QA');
  expect(originalStatusName(null, 'Parked')).toBeNull();
});
