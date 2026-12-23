import { describe, expect, test } from 'bun:test';
import {
  formatFileSize,
  formatMediaDuration,
  parseCsvTable,
  parseJsonForViewer
} from '../src/lib/fileViewer';
import { detectLanguageFromPath, getLanguageDisplayName, highlightDiffLine } from '../src/lib/highlight';

describe('parseCsvTable', () => {
  test('parses standard CSV with quoted fields, escaped quotes, and embedded commas/newlines', () => {
    const csv = [
      'Name,Role,Notes',
      'Alice,Engineer,"Works on ""core"", backend"',
      '"Bob, Jr.",Designer,"Line 1',
      'Line 2"'
    ].join('\n');

    const parsed = parseCsvTable(csv, ',');
    expect(parsed.headers).toEqual(['Name', 'Role', 'Notes']);
    expect(parsed.columnCount).toBe(3);
    expect(parsed.totalRows).toBe(2);
    expect(parsed.truncatedRows).toBe(false);
    expect(parsed.rows[0]).toEqual(['Alice', 'Engineer', 'Works on "core", backend']);
    expect(parsed.rows[1]).toEqual(['Bob, Jr.', 'Designer', 'Line 1\nLine 2']);
  });

  test('parses TSV and fills missing cells/headers', () => {
    const tsv = 'id\t\n1\talpha\textra\n2\tbeta';
    const parsed = parseCsvTable(tsv, '\t');
    expect(parsed.headers).toEqual(['id', 'Column 2', 'Column 3']);
    expect(parsed.rows).toEqual([
      ['1', 'alpha', 'extra'],
      ['2', 'beta', '']
    ]);
  });

  test('caps rows when exceeding maxRows', () => {
    const csv = ['k,v', 'a,1', 'b,2', 'c,3', 'd,4'].join('\n');
    const parsed = parseCsvTable(csv, ',', 2);
    expect(parsed.totalRows).toBe(4);
    expect(parsed.rows.length).toBe(2);
    expect(parsed.truncatedRows).toBe(true);
  });
});

describe('parseJsonForViewer', () => {
  test('formats valid JSON objects and arrays with summary', () => {
    const obj = parseJsonForViewer('{"a":1,"b":[true,null]}', 'json');
    expect(obj.valid).toBe(true);
    expect(obj.mode).toBe('json');
    expect(obj.summary).toBe('Object · 2 keys');
    expect(obj.formatted).toContain('\n  "a": 1');

    const arr = parseJsonForViewer('[1, 2, 3]', 'json');
    expect(arr.valid).toBe(true);
    expect(arr.summary).toBe('Array · 3 items');
  });

  test('handles JSONC with comments and trailing commas', () => {
    const jsonc = '{\n  // comment\n  "name": "roger",\n  /* block */\n  "ok": true,\n}';
    const res = parseJsonForViewer(jsonc, 'jsonc');
    expect(res.valid).toBe(true);
    expect(res.summary).toBe('Object · 2 keys');
  });

  test('reports invalid JSON gracefully', () => {
    const bad = parseJsonForViewer('{broken', 'json');
    expect(bad.valid).toBe(false);
    expect(bad.error).toBeTruthy();
  });

  test('parses JSONL records line-by-line and flags malformed lines', () => {
    const jsonl = '{"id":1}\n\n{bad}\n{"id":2}';
    const res = parseJsonForViewer(jsonl, 'jsonl');
    expect(res.mode).toBe('jsonl');
    expect(res.valid).toBe(false);
    expect(res.records?.length).toBe(3);
    expect(res.records?.[0]).toMatchObject({ line: 1, valid: true });
    expect(res.records?.[1]).toMatchObject({ line: 3, valid: false });
    expect(res.records?.[2]).toMatchObject({ line: 4, valid: true });
  });
});

describe('formatting and kind helpers', () => {
  test('formatFileSize and formatMediaDuration', () => {
    expect(formatFileSize(512)).toBe('512 B');
    expect(formatFileSize(2048)).toBe('2.0 KB');
    expect(formatFileSize(2 * 1024 * 1024)).toBe('2.0 MB');
    expect(formatMediaDuration(65)).toBe('1:05');
    expect(formatMediaDuration(3661)).toBe('1:01:01');
  });

  test('language detection', () => {
    expect(detectLanguageFromPath('Makefile')).toBe('makefile');
    expect(detectLanguageFromPath('changes.diff')).toBe('diff');
    expect(detectLanguageFromPath('schema.proto')).toBe('protobuf');
    expect(getLanguageDisplayName('ini', 'toml')).toBe('TOML');
    expect(highlightDiffLine('pub fn main() {}', 'rust')).toContain('hljs-keyword');
  });
});
