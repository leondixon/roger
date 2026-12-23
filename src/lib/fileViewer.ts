
export interface ParsedCsvTable {
  headers: string[];
  rows: string[][];
  totalRows: number;
  columnCount: number;
  truncatedRows: boolean;
}

const DEFAULT_MAX_CSV_ROWS = 2000;

/**
 * RFC-4180 compliant CSV/TSV parser supporting quoted fields, doubled quotes (`""`),
 * embedded delimiters, and embedded newlines.
 */
export function parseCsvTable(
  content: string,
  delimiter: ',' | '\t' = ',',
  maxRows = DEFAULT_MAX_CSV_ROWS
): ParsedCsvTable {
  const normalized = content.replace(/^\uFEFF/, '');
  if (!normalized.trim()) {
    return { headers: [], rows: [], totalRows: 0, columnCount: 0, truncatedRows: false };
  }

  const allRows: string[][] = [];
  let row: string[] = [];
  let field = '';
  let inQuotes = false;
  let i = 0;

  while (i < normalized.length) {
    const ch = normalized[i];
    if (inQuotes) {
      if (ch === '"') {
        if (normalized[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }

    if (ch === '"' && field.length === 0) {
      inQuotes = true;
      i += 1;
      continue;
    }
    if (ch === delimiter) {
      row.push(field);
      field = '';
      i += 1;
      continue;
    }
    if (ch === '\r' || ch === '\n') {
      row.push(field);
      field = '';
      if (!(row.length === 1 && row[0] === '' && allRows.length > 0)) {
        allRows.push(row);
      }
      row = [];
      if (ch === '\r' && normalized[i + 1] === '\n') i += 2;
      else i += 1;
      continue;
    }

    field += ch;
    i += 1;
  }

  if (field.length > 0 || row.length > 0) {
    row.push(field);
    if (!(row.length === 1 && row[0] === '')) {
      allRows.push(row);
    }
  }

  // Drop trailing empty row if present
  while (allRows.length > 0 && allRows[allRows.length - 1].every((c) => c === '')) {
    allRows.pop();
  }

  if (allRows.length === 0) {
    return { headers: [], rows: [], totalRows: 0, columnCount: 0, truncatedRows: false };
  }

  let columnCount = 0;
  for (const r of allRows) {
    if (r.length > columnCount) columnCount = r.length;
  }

  const rawHeaders = allRows[0];
  const headers = Array.from({ length: columnCount }, (_, idx) => {
    const h = (rawHeaders[idx] ?? '').trim();
    return h || `Column ${idx + 1}`;
  });

  const dataRows = allRows.slice(1);
  const totalRows = dataRows.length;
  const truncatedRows = totalRows > maxRows;
  const rows = (truncatedRows ? dataRows.slice(0, maxRows) : dataRows).map((r) =>
    r.length === columnCount
      ? r
      : Array.from({ length: columnCount }, (_, idx) => r[idx] ?? '')
  );

  return { headers, rows, totalRows, columnCount, truncatedRows };
}

export interface JsonlRecord {
  line: number;
  raw: string;
  formatted: string;
  valid: boolean;
  error?: string;
}

export interface ParsedJsonViewer {
  mode: 'json' | 'jsonl';
  valid: boolean;
  formatted: string;
  summary: string;
  error?: string;
  records?: JsonlRecord[];
  truncatedRecords?: boolean;
}

const MAX_JSONL_RECORDS = 500;

function stripJsonComments(input: string): string {
  // Minimal JSONC comment stripper (respects strings)
  let out = '';
  let inStr = false;
  let escape = false;
  let i = 0;
  while (i < input.length) {
    const ch = input[i];
    const next = input[i + 1];
    if (inStr) {
      out += ch;
      if (escape) escape = false;
      else if (ch === '\\') escape = true;
      else if (ch === '"') inStr = false;
      i += 1;
      continue;
    }
    if (ch === '"') {
      inStr = true;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === '/' && next === '/') {
      while (i < input.length && input[i] !== '\n') i += 1;
      continue;
    }
    if (ch === '/' && next === '*') {
      i += 2;
      while (i < input.length && !(input[i] === '*' && input[i + 1] === '/')) i += 1;
      i += 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out.replace(/,\s*([}\]])/g, '$1');
}

export function parseJsonForViewer(
  content: string,
  ext: string | null | undefined
): ParsedJsonViewer {
  const lowerExt = (ext ?? '').toLowerCase();
  const isJsonl = lowerExt === 'jsonl' || lowerExt === 'ndjson';

  if (isJsonl) {
    const rawLines = content.replace(/\r\n/g, '\n').split('\n');
    const nonEmpty: Array<{ line: number; text: string }> = [];
    for (let idx = 0; idx < rawLines.length; idx++) {
      const trimmed = rawLines[idx].trim();
      if (trimmed) nonEmpty.push({ line: idx + 1, text: trimmed });
    }
    const truncatedRecords = nonEmpty.length > MAX_JSONL_RECORDS;
    const slice = truncatedRecords ? nonEmpty.slice(0, MAX_JSONL_RECORDS) : nonEmpty;
    let invalidCount = 0;
    const records: JsonlRecord[] = slice.map((item) => {
      try {
        const parsed = JSON.parse(item.text);
        return {
          line: item.line,
          raw: item.text,
          formatted: JSON.stringify(parsed, null, 2),
          valid: true
        };
      } catch (e: any) {
        invalidCount += 1;
        return {
          line: item.line,
          raw: item.text,
          formatted: item.text,
          valid: false,
          error: e?.message || 'Invalid JSON'
        };
      }
    });
    const summary = `${nonEmpty.length} ${nonEmpty.length === 1 ? 'record' : 'records'}${
      invalidCount > 0 ? ` · ${invalidCount} invalid` : ''
    }`;
    return {
      mode: 'jsonl',
      valid: invalidCount === 0,
      formatted: '',
      summary,
      records,
      truncatedRecords
    };
  }

  try {
    const source = lowerExt === 'jsonc' ? stripJsonComments(content) : content;
    const parsed = JSON.parse(source);
    const formatted = JSON.stringify(parsed, null, 2);
    let summary: string = typeof parsed;
    if (Array.isArray(parsed)) {
      summary = `Array · ${parsed.length} ${parsed.length === 1 ? 'item' : 'items'}`;
    } else if (parsed !== null && typeof parsed === 'object') {
      const keys = Object.keys(parsed).length;
      summary = `Object · ${keys} ${keys === 1 ? 'key' : 'keys'}`;
    } else if (parsed === null) {
      summary = 'null';
    }
    return {
      mode: 'json',
      valid: true,
      formatted,
      summary
    };
  } catch (e: any) {
    return {
      mode: 'json',
      valid: false,
      formatted: content,
      summary: 'Invalid JSON',
      error: e?.message || 'Could not parse JSON'
    };
  }
}

export function formatFileSize(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return '';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(bytes < 10 * 1024 ? 1 : 0)} KB`;
  if (bytes < 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(bytes < 10 * 1024 * 1024 ? 1 : 0)} MB`;
  }
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatMediaDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '';
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}
