import hljs from 'highlight.js/lib/core';
import rust from 'highlight.js/lib/languages/rust';
import typescript from 'highlight.js/lib/languages/typescript';
import javascript from 'highlight.js/lib/languages/javascript';
import xml from 'highlight.js/lib/languages/xml';
import css from 'highlight.js/lib/languages/css';
import scss from 'highlight.js/lib/languages/scss';
import json from 'highlight.js/lib/languages/json';
import python from 'highlight.js/lib/languages/python';
import go from 'highlight.js/lib/languages/go';
import swift from 'highlight.js/lib/languages/swift';
import kotlin from 'highlight.js/lib/languages/kotlin';
import java from 'highlight.js/lib/languages/java';
import ruby from 'highlight.js/lib/languages/ruby';
import sql from 'highlight.js/lib/languages/sql';
import bash from 'highlight.js/lib/languages/bash';
import yaml from 'highlight.js/lib/languages/yaml';
import ini from 'highlight.js/lib/languages/ini';
import markdown from 'highlight.js/lib/languages/markdown';
import c from 'highlight.js/lib/languages/c';
import cpp from 'highlight.js/lib/languages/cpp';
import csharp from 'highlight.js/lib/languages/csharp';
import php from 'highlight.js/lib/languages/php';
import dockerfile from 'highlight.js/lib/languages/dockerfile';
import graphql from 'highlight.js/lib/languages/graphql';
import diff from 'highlight.js/lib/languages/diff';
import makefile from 'highlight.js/lib/languages/makefile';
import lua from 'highlight.js/lib/languages/lua';
import dart from 'highlight.js/lib/languages/dart';
import elixir from 'highlight.js/lib/languages/elixir';
import scala from 'highlight.js/lib/languages/scala';
import r from 'highlight.js/lib/languages/r';
import protobuf from 'highlight.js/lib/languages/protobuf';
import perl from 'highlight.js/lib/languages/perl';
import latex from 'highlight.js/lib/languages/latex';
import less from 'highlight.js/lib/languages/less';
import nix from 'highlight.js/lib/languages/nix';
import properties from 'highlight.js/lib/languages/properties';
import powershell from 'highlight.js/lib/languages/powershell';
import cmake from 'highlight.js/lib/languages/cmake';
import groovy from 'highlight.js/lib/languages/groovy';
import haskell from 'highlight.js/lib/languages/haskell';
import nginx from 'highlight.js/lib/languages/nginx';

hljs.registerLanguage('rust', rust);
hljs.registerLanguage('typescript', typescript);
hljs.registerLanguage('javascript', javascript);
hljs.registerLanguage('xml', xml);
hljs.registerLanguage('css', css);
hljs.registerLanguage('scss', scss);
hljs.registerLanguage('json', json);
hljs.registerLanguage('python', python);
hljs.registerLanguage('go', go);
hljs.registerLanguage('swift', swift);
hljs.registerLanguage('kotlin', kotlin);
hljs.registerLanguage('java', java);
hljs.registerLanguage('ruby', ruby);
hljs.registerLanguage('sql', sql);
hljs.registerLanguage('bash', bash);
hljs.registerLanguage('yaml', yaml);
hljs.registerLanguage('ini', ini);
hljs.registerLanguage('markdown', markdown);
hljs.registerLanguage('c', c);
hljs.registerLanguage('cpp', cpp);
hljs.registerLanguage('csharp', csharp);
hljs.registerLanguage('php', php);
hljs.registerLanguage('dockerfile', dockerfile);
hljs.registerLanguage('graphql', graphql);
hljs.registerLanguage('diff', diff);
hljs.registerLanguage('makefile', makefile);
hljs.registerLanguage('lua', lua);
hljs.registerLanguage('dart', dart);
hljs.registerLanguage('elixir', elixir);
hljs.registerLanguage('scala', scala);
hljs.registerLanguage('r', r);
hljs.registerLanguage('protobuf', protobuf);
hljs.registerLanguage('perl', perl);
hljs.registerLanguage('latex', latex);
hljs.registerLanguage('less', less);
hljs.registerLanguage('nix', nix);
hljs.registerLanguage('properties', properties);
hljs.registerLanguage('powershell', powershell);
hljs.registerLanguage('cmake', cmake);
hljs.registerLanguage('groovy', groovy);
hljs.registerLanguage('haskell', haskell);
hljs.registerLanguage('nginx', nginx);

const MAX_CACHE_ENTRIES = 8000;
const MAX_LINE_LEN = 1200;
const highlightCache = new Map<string, string>();

const EXT_TO_LANG: Record<string, string> = {
  rs: 'rust',
  ts: 'typescript',
  mts: 'typescript',
  cts: 'typescript',
  tsx: 'typescript',
  js: 'javascript',
  mjs: 'javascript',
  cjs: 'javascript',
  jsx: 'javascript',
  svelte: 'svelte',
  html: 'xml',
  htm: 'xml',
  xml: 'xml',
  xhtml: 'xml',
  plist: 'xml',
  svg: 'xml',
  vue: 'xml',
  astro: 'xml',
  css: 'css',
  scss: 'scss',
  sass: 'scss',
  less: 'less',
  json: 'json',
  jsonc: 'json',
  jsonl: 'json',
  ndjson: 'json',
  geojson: 'json',
  webmanifest: 'json',
  py: 'python',
  pyi: 'python',
  go: 'go',
  swift: 'swift',
  kt: 'kotlin',
  kts: 'kotlin',
  java: 'java',
  rb: 'ruby',
  rake: 'ruby',
  sql: 'sql',
  sh: 'bash',
  bash: 'bash',
  zsh: 'bash',
  fish: 'bash',
  ps1: 'powershell',
  yml: 'yaml',
  yaml: 'yaml',
  toml: 'ini',
  ini: 'ini',
  cfg: 'ini',
  conf: 'ini',
  properties: 'properties',
  env: 'bash',
  md: 'markdown',
  mdx: 'markdown',
  markdown: 'markdown',
  c: 'c',
  h: 'c',
  cpp: 'cpp',
  cc: 'cpp',
  cxx: 'cpp',
  hpp: 'cpp',
  hh: 'cpp',
  cs: 'csharp',
  php: 'php',
  graphql: 'graphql',
  gql: 'graphql',
  diff: 'diff',
  patch: 'diff',
  lua: 'lua',
  dart: 'dart',
  ex: 'elixir',
  exs: 'elixir',
  scala: 'scala',
  r: 'r',
  proto: 'protobuf',
  pl: 'perl',
  pm: 'perl',
  tex: 'latex',
  nix: 'nix',
  cmake: 'cmake',
  gradle: 'groovy',
  groovy: 'groovy',
  hs: 'haskell',
  nginx: 'nginx',
  mk: 'makefile',
  make: 'makefile'
};

const LANG_DISPLAY_NAMES: Record<string, string> = {
  rust: 'Rust',
  typescript: 'TypeScript',
  javascript: 'JavaScript',
  svelte: 'Svelte',
  xml: 'HTML / XML',
  css: 'CSS',
  scss: 'SCSS',
  less: 'Less',
  json: 'JSON',
  python: 'Python',
  go: 'Go',
  swift: 'Swift',
  kotlin: 'Kotlin',
  java: 'Java',
  ruby: 'Ruby',
  sql: 'SQL',
  bash: 'Shell',
  powershell: 'PowerShell',
  yaml: 'YAML',
  ini: 'TOML / INI',
  properties: 'Properties',
  markdown: 'Markdown',
  c: 'C',
  cpp: 'C++',
  csharp: 'C#',
  php: 'PHP',
  dockerfile: 'Dockerfile',
  graphql: 'GraphQL',
  diff: 'Diff',
  makefile: 'Makefile',
  lua: 'Lua',
  dart: 'Dart',
  elixir: 'Elixir',
  scala: 'Scala',
  r: 'R',
  protobuf: 'Protobuf',
  perl: 'Perl',
  latex: 'LaTeX',
  nix: 'Nix',
  cmake: 'CMake',
  groovy: 'Groovy',
  haskell: 'Haskell',
  nginx: 'Nginx'
};

export function getLanguageDisplayName(lang: string | null, ext?: string | null): string | null {
  const lowerExt = ext?.toLowerCase();
  if (lowerExt === 'toml') return 'TOML';
  if (lowerExt === 'html' || lowerExt === 'htm') return 'HTML';
  if (lowerExt === 'svg') return 'SVG';
  if (lowerExt === 'xml' || lowerExt === 'plist') return 'XML';
  if (lowerExt === 'tsx') return 'TSX';
  if (lowerExt === 'jsx') return 'JSX';
  if (lowerExt === 'jsonl' || lowerExt === 'ndjson') return 'JSONL';
  if (lowerExt === 'vue') return 'Vue';
  if (!lang) return null;
  return LANG_DISPLAY_NAMES[lang] ?? lang.toUpperCase();
}

function escapeDiffHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export function detectLanguageFromPath(filePath: string): string | null {
  const base = filePath.split('/').pop() ?? filePath;
  const lowerBase = base.toLowerCase();
  if (lowerBase === 'dockerfile' || lowerBase.startsWith('dockerfile.')) {
    return 'dockerfile';
  }
  if (lowerBase === 'makefile' || lowerBase === 'gnumakefile') {
    return 'makefile';
  }
  if (lowerBase === 'cmakelists.txt') {
    return 'cmake';
  }
  const dotIdx = lowerBase.lastIndexOf('.');
  if (dotIdx < 0 || dotIdx === lowerBase.length - 1) return null;
  const ext = lowerBase.slice(dotIdx + 1);
  return EXT_TO_LANG[ext] ?? null;
}

function pickSvelteLineLang(trimmed: string): 'xml' | 'css' | 'typescript' {
  if (
    trimmed.startsWith('<') ||
    trimmed.startsWith('{#') ||
    trimmed.startsWith('{/') ||
    trimmed.startsWith('{:') ||
    trimmed.startsWith('{@') ||
    trimmed.startsWith('<!--') ||
    trimmed.startsWith('-->') ||
    trimmed.endsWith('/>')
  ) {
    return 'xml';
  }
  if (
    /^\s*[.#@:][\w-]*.*\{?\s*$/.test(trimmed) ||
    /^[a-z-]+\s*:\s*[^=][^;]*;?\s*$/.test(trimmed) ||
    /^--[\w-]+\s*:/.test(trimmed)
  ) {
    return 'css';
  }
  return 'typescript';
}

export function highlightDiffLine(text: string, lang: string | null): string {
  if (!text) return '';
  if (!lang || text.length > MAX_LINE_LEN) {
    return escapeDiffHtml(text);
  }

  const cacheKey = `${lang}\0${text}`;
  const cached = highlightCache.get(cacheKey);
  if (cached !== undefined) return cached;

  const trimmed = text.trimStart();
  let html: string;

  // Preserve C/JS/Rust multi-line block comment continuation lines cleanly
  if (
    trimmed.startsWith('/*') ||
    trimmed.startsWith('*/') ||
    /^\*(?:\s|$|\/)/.test(trimmed)
  ) {
    html = `<span class="hljs-comment">${escapeDiffHtml(text)}</span>`;
  } else {
    const targetLang = lang === 'svelte' ? pickSvelteLineLang(trimmed) : lang;
    try {
      html = hljs.highlight(text, { language: targetLang, ignoreIllegals: true }).value;
    } catch {
      html = escapeDiffHtml(text);
    }
  }

  if (highlightCache.size >= MAX_CACHE_ENTRIES) {
    highlightCache.clear();
  }
  highlightCache.set(cacheKey, html);
  return html;
}
