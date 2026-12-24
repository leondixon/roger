import type { LinearIssue } from './types';

const HEX_COLOR = /^#[0-9a-f]{6}$/i;
const UNKNOWN_COLOR = '#95a2b3';

const TYPE_COLORS: Record<string, string> = {
  triage: '#fc7840',
  backlog: '#bec2c8',
  unstarted: '#e2e2e2',
  started: '#f2c94c',
  completed: '#5e6ad2',
  canceled: '#95a2b3',
  duplicate: '#95a2b3'
};

export function linearStatusColor(issue: LinearIssue): string {
  const { status_color: color, status_type: type = '' } = issue;
  if (color && HEX_COLOR.test(color)) return color;
  return Object.hasOwn(TYPE_COLORS, type) ? TYPE_COLORS[type] : UNKNOWN_COLOR;
}
