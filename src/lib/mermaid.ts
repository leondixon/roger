import type { Mermaid } from 'mermaid';
import { reportMermaidError } from './errorReporter';

export type MermaidTheme = 'dark' | 'light';

export interface MermaidRenderResult {
  svg: string;
  width: number | null;
  height: number | null;
  theme: MermaidTheme;
}

const MERMAID_CACHE_MAX = 200;
const MERMAID_FONT_FAMILY =
  'Inter, -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif';

const THEME_CONFIGS: Record<
  MermaidTheme,
  { theme: 'base'; darkMode: boolean; themeVariables: Record<string, string | boolean> }
> = {
  dark: {
    theme: 'base',
    darkMode: true,
    themeVariables: {
      darkMode: true,
      background: 'transparent',
      fontFamily: MERMAID_FONT_FAMILY,
      fontSize: '14px',
      primaryColor: '#20222a',
      primaryTextColor: '#f3f4f6',
      primaryBorderColor: '#6c77e0',
      secondaryColor: '#1b1d23',
      secondaryTextColor: '#eef0f2',
      secondaryBorderColor: '#454b60',
      tertiaryColor: '#252833',
      tertiaryTextColor: '#eef0f2',
      tertiaryBorderColor: '#454b60',
      lineColor: '#949cb0',
      defaultLinkColor: '#949cb0',
      textColor: '#eef0f2',
      nodeTextColor: '#f3f4f6',
      titleColor: '#f7f8f8',
      mainBkg: '#20222a',
      nodeBorder: '#52586e',
      clusterBkg: '#1b1d23',
      nestedBkg: '#16171c',
      clusterBorder: '#383d4e',
      edgeLabelBackground: '#16171b',
      labelBackground: '#16171b',
      noteBkgColor: '#252833',
      noteTextColor: '#eef0f2',
      noteBorderColor: '#4a5066',
      actorBkg: '#20222a',
      actorBorder: '#52586e',
      actorTextColor: '#f3f4f6',
      signalColor: '#a2a9ba',
      signalTextColor: '#f3f4f6'
    }
  },
  light: {
    theme: 'base',
    darkMode: false,
    themeVariables: {
      darkMode: false,
      background: 'transparent',
      fontFamily: MERMAID_FONT_FAMILY,
      fontSize: '14px',
      primaryColor: '#f4f5f8',
      primaryTextColor: '#17181c',
      primaryBorderColor: '#5e6ad2',
      secondaryColor: '#eceef3',
      secondaryTextColor: '#17181c',
      secondaryBorderColor: '#bcc2ce',
      tertiaryColor: '#e5e8ef',
      tertiaryTextColor: '#17181c',
      tertiaryBorderColor: '#bcc2ce',
      lineColor: '#5c6270',
      defaultLinkColor: '#5c6270',
      textColor: '#17181c',
      nodeTextColor: '#17181c',
      titleColor: '#08090a',
      mainBkg: '#f4f5f8',
      nodeBorder: '#aeb5c4',
      clusterBkg: '#f7f8fb',
      nestedBkg: '#eef0f5',
      clusterBorder: '#ccd1dc',
      edgeLabelBackground: '#ffffff',
      labelBackground: '#ffffff',
      noteBkgColor: '#eef0f5',
      noteTextColor: '#17181c',
      noteBorderColor: '#bcc2ce',
      actorBkg: '#f4f5f8',
      actorBorder: '#aeb5c4',
      actorTextColor: '#17181c',
      signalColor: '#4f535a',
      signalTextColor: '#17181c'
    }
  }
};

const svgCache = new Map<string, string>();
let mermaidPromise: Promise<Mermaid> | null = null;
let initializedTheme: MermaidTheme | null = null;
let renderQueue: Promise<void> = Promise.resolve();
let renderSeq = 0;

export function getCurrentMermaidTheme(): MermaidTheme {
  if (typeof document === 'undefined') return 'dark';
  return document.documentElement.getAttribute('data-theme') === 'light' ? 'light' : 'dark';
}

export function onMermaidThemeChange(listener: (theme: MermaidTheme) => void): () => void {
  if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') {
    return () => {};
  }
  let last = getCurrentMermaidTheme();
  const observer = new MutationObserver(() => {
    const next = getCurrentMermaidTheme();
    if (next !== last) {
      last = next;
      listener(next);
    }
  });
  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme']
  });
  return () => observer.disconnect();
}

function getCache(key: string): string | undefined {
  const hit = svgCache.get(key);
  if (hit === undefined) return undefined;
  // Promote on hit for true LRU eviction.
  svgCache.delete(key);
  svgCache.set(key, hit);
  return hit;
}

function setCache(key: string, svg: string): void {
  if (svgCache.has(key)) svgCache.delete(key);
  if (svgCache.size >= MERMAID_CACHE_MAX) {
    const oldest = svgCache.keys().next().value;
    if (oldest !== undefined) svgCache.delete(oldest);
  }
  svgCache.set(key, svg);
}

function loadMermaid(): Promise<Mermaid> {
  if (!mermaidPromise) {
    mermaidPromise = import('mermaid')
      .then((mod) => mod.default)
      .catch((err) => {
        mermaidPromise = null;
        throw err;
      });
  }
  return mermaidPromise;
}

function ensureThemeConfig(mermaid: Mermaid, theme: MermaidTheme): void {
  if (initializedTheme === theme) return;
  const preset = THEME_CONFIGS[theme];
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    suppressErrorRendering: true,
    darkMode: preset.darkMode,
    theme: preset.theme,
    themeVariables: preset.themeVariables,
    flowchart: {
      curve: 'basis',
      padding: 14,
      nodeSpacing: 36,
      rankSpacing: 46,
      wrappingWidth: 220
    }
  });
  initializedTheme = theme;
}

function cleanupOrphanMermaidNodes(renderId: string): void {
  if (typeof document === 'undefined') return;
  for (const id of [renderId, `d${renderId}`]) {
    const node = document.getElementById(id);
    if (node && node.parentElement === document.body) {
      node.remove();
    }
  }
}

const MERMAID_PREAMBLE = /^(?:\s+|---[ \t]*\n[\s\S]*?\n---[ \t]*(?=\n|$)|%%\{[\s\S]*?\}%%|%%[^\n]*)+/;
const MERMAID_HEADER =
  /^(?:graph|flowchart(?:-elk)?|sequenceDiagram|classDiagram(?:-v2)?|stateDiagram(?:-v2)?|erDiagram|journey|gantt|pie|quadrantChart|requirement(?:Diagram)?|gitGraph|C4(?:Context|Container|Component|Dynamic|Deployment)|mindmap|timeline|zenuml|kanban|info|(?:sankey|xychart|block|packet|architecture|radar|treemap)(?:-beta)?)(?![\w-])/;
const MARKDOWN_STRUCTURE = /^```|^#{1,6}[ \t]+\S|^\|?[ \t]*:?-{3,}:?[ \t]*\|/m;

/** True for Markdown prose stored as a Mermaid diagram; broken diagrams stay false so they show errors. */
export function isMarkdownDocument(source: string): boolean {
  const body = source.replace(/\r\n?/g, '\n').replace(MERMAID_PREAMBLE, '');
  return !MERMAID_HEADER.test(body) && MARKDOWN_STRUCTURE.test(body);
}

export function formatMermaidError(err: unknown): string {
  const raw = err instanceof Error ? err.message : String(err ?? 'Unknown render error');
  const firstLine = raw
    .split('\n')
    .map((line) => line.trim())
    .find(Boolean);
  if (!firstLine) return 'Unable to render Mermaid diagram.';
  const trimmed = firstLine.length > 180 ? `${firstLine.slice(0, 179)}…` : firstLine;
  return `Diagram syntax error: ${trimmed}`;
}

export function extractSvgDimensions(svg: string): { width: number | null; height: number | null } {
  const openTag = svg.match(/<svg\b[^>]*>/i)?.[0] ?? '';
  const vbMatch = openTag.match(/\bviewBox=["']\s*([^"']+)\s*["']/i);
  if (vbMatch) {
    const parts = vbMatch[1].trim().split(/[\s,]+/).map((n) => Number.parseFloat(n));
    if (parts.length === 4 && Number.isFinite(parts[2]) && Number.isFinite(parts[3]) && parts[2] > 0 && parts[3] > 0) {
      return { width: parts[2], height: parts[3] };
    }
  }
  const wMatch = openTag.match(/\bwidth=["']\s*([0-9.]+)(?:px)?\s*["']/i);
  const hMatch = openTag.match(/\bheight=["']\s*([0-9.]+)(?:px)?\s*["']/i);
  const w = wMatch ? Number.parseFloat(wMatch[1]) : NaN;
  const h = hMatch ? Number.parseFloat(hMatch[1]) : NaN;
  return {
    width: Number.isFinite(w) && w > 0 ? w : null,
    height: Number.isFinite(h) && h > 0 ? h : null
  };
}

export async function renderMermaidSvg(
  source: string,
  requestedTheme?: MermaidTheme
): Promise<MermaidRenderResult> {
  const theme = requestedTheme ?? getCurrentMermaidTheme();
  const trimmed = source.trim();
  if (!trimmed) {
    throw new Error('Empty diagram definition.');
  }

  const cacheKey = `${theme}\0${source}`;
  const cached = getCache(cacheKey);
  if (cached !== undefined) {
    const dims = extractSvgDimensions(cached);
    return { svg: cached, width: dims.width, height: dims.height, theme };
  }

  let renderedSvg = '';
  let renderError: unknown = null;

  await enqueueRender(async () => {
    const again = getCache(cacheKey);
    if (again !== undefined) {
      renderedSvg = again;
      return;
    }
    const renderId = `md-mermaid-${++renderSeq}`;
    try {
      const mermaid = await loadMermaid();
      ensureThemeConfig(mermaid, theme);
      const result = await mermaid.render(renderId, source);
      cleanupOrphanMermaidNodes(renderId);
      setCache(cacheKey, result.svg);
      renderedSvg = result.svg;
    } catch (err) {
      cleanupOrphanMermaidNodes(renderId);
      renderError = err;
    }
  });

  if (renderError !== null) {
    throw renderError;
  }

  const dims = extractSvgDimensions(renderedSvg);
  return { svg: renderedSvg, width: dims.width, height: dims.height, theme };
}

function applySvg(
  container: HTMLElement,
  theme: MermaidTheme,
  source: string,
  svg: string,
  bindFunctions?: (element: Element) => void
): void {
  const stage = container.querySelector<HTMLElement>('[data-mermaid-stage="true"]');
  const errorEl = container.querySelector<HTMLElement>('[data-mermaid-error="true"]');
  const codeEl = container.querySelector<HTMLElement>('[data-mermaid-code="true"]');
  const toggleBtn = container.querySelector<HTMLButtonElement>('button[data-mermaid-toggle="true"]');
  if (!stage) return;

  stage.innerHTML = svg;
  const svgEl = stage.querySelector('svg');
  if (svgEl) {
    const rawMaxWidth = svgEl.style.maxWidth.trim();
    const maxWidthMatch = rawMaxWidth.match(/^([0-9.]+)px$/i);
    const viewBoxParts = (svgEl.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/);
    const viewBoxWidth = viewBoxParts.length === 4 ? Number.parseFloat(viewBoxParts[2]) : NaN;
    const natural = maxWidthMatch
      ? Number.parseFloat(maxWidthMatch[1])
      : Number.isFinite(viewBoxWidth) && viewBoxWidth > 0
        ? viewBoxWidth
        : NaN;

    if (Number.isFinite(natural) && natural > 0) {
      svgEl.style.maxWidth = `min(100%, ${natural}px)`;
      // Floor scaling at 0.8x so wide diagrams scroll horizontally instead of shrinking into unreadable text.
      svgEl.style.minWidth = `${Math.round(natural * 0.8)}px`;
    } else {
      svgEl.style.maxWidth = '100%';
      svgEl.style.minWidth = '';
    }
    svgEl.style.height = 'auto';
  }
  bindFunctions?.(stage);

  container.classList.remove('is-error');
  container.dataset.mermaidRenderedTheme = theme;
  container.dataset.mermaidRenderedSource = source;

  if (errorEl) {
    errorEl.textContent = '';
    errorEl.hidden = true;
  }

  const showSource = container.classList.contains('is-source');
  stage.hidden = showSource;
  if (codeEl) codeEl.hidden = !showSource;
  if (toggleBtn) {
    toggleBtn.hidden = false;
    toggleBtn.setAttribute('aria-pressed', showSource ? 'true' : 'false');
    toggleBtn.setAttribute(
      'aria-label',
      showSource ? 'Show mermaid diagram' : 'Show mermaid source'
    );
    toggleBtn.textContent = showSource ? 'Diagram' : 'Code';
  }
}

function applyError(
  container: HTMLElement,
  theme: MermaidTheme,
  source: string,
  err: unknown
): void {
  const stage = container.querySelector<HTMLElement>('[data-mermaid-stage="true"]');
  const errorEl = container.querySelector<HTMLElement>('[data-mermaid-error="true"]');
  const codeEl = container.querySelector<HTMLElement>('[data-mermaid-code="true"]');
  const toggleBtn = container.querySelector<HTMLButtonElement>('button[data-mermaid-toggle="true"]');

  container.classList.add('is-error');
  container.dataset.mermaidRenderedTheme = theme;
  container.dataset.mermaidRenderedSource = source;

  if (stage) {
    stage.innerHTML = '';
    stage.hidden = true;
  }
  if (errorEl) {
    errorEl.textContent = formatMermaidError(err);
    errorEl.hidden = false;
  }
  reportMermaidError(container, err);
  if (codeEl) {
    codeEl.hidden = false;
  }
  if (toggleBtn) {
    toggleBtn.hidden = true;
  }
}

function enqueueRender(task: () => Promise<void>): Promise<void> {
  const run = renderQueue.then(task, task);
  renderQueue = run.catch(() => {});
  return run;
}

function needsHydration(el: HTMLElement, theme: MermaidTheme, source: string): boolean {
  return (
    el.dataset.mermaidRenderedTheme !== theme || el.dataset.mermaidRenderedSource !== source
  );
}

export async function hydrateMermaidDiagrams(root?: ParentNode): Promise<void> {
  if (typeof document === 'undefined') return;
  const scope = root ?? document;
  const candidates = Array.from(scope.querySelectorAll<HTMLElement>('[data-md-mermaid="true"]'));
  if (candidates.length === 0) return;

  const currentTheme = getCurrentMermaidTheme();
  const pending: HTMLElement[] = [];

  for (const el of candidates) {
    if (!el.isConnected) continue;
    const source = el.getAttribute('data-mermaid-source') ?? '';
    if (!needsHydration(el, currentTheme, source)) continue;

    const cached = getCache(`${currentTheme}\0${source}`);
    if (cached !== undefined) {
      applySvg(el, currentTheme, source, cached);
    } else {
      pending.push(el);
    }
  }

  if (pending.length === 0) return;

  await enqueueRender(async () => {
    let mermaid: Mermaid;
    try {
      mermaid = await loadMermaid();
    } catch (err) {
      const theme = getCurrentMermaidTheme();
      for (const el of pending) {
        if (!el.isConnected) continue;
        const source = el.getAttribute('data-mermaid-source') ?? '';
        applyError(el, theme, source, err);
      }
      return;
    }

    for (const el of pending) {
      if (!el.isConnected) continue;
      const theme = getCurrentMermaidTheme();
      const source = el.getAttribute('data-mermaid-source') ?? '';
      if (!needsHydration(el, theme, source)) continue;

      const cacheKey = `${theme}\0${source}`;
      const cached = getCache(cacheKey);
      if (cached !== undefined) {
        applySvg(el, theme, source, cached);
        continue;
      }

      if (!source.trim()) {
        applyError(el, theme, source, new Error('Empty diagram definition.'));
        continue;
      }

      const renderId = `md-mermaid-${++renderSeq}`;
      try {
        ensureThemeConfig(mermaid, theme);
        const result = await mermaid.render(renderId, source);
        cleanupOrphanMermaidNodes(renderId);
        setCache(cacheKey, result.svg);

        // Skip applying if the element was removed or the theme switched while rendering.
        if (!el.isConnected || getCurrentMermaidTheme() !== theme) continue;
        const latestSource = el.getAttribute('data-mermaid-source') ?? '';
        if (latestSource !== source) continue;

        applySvg(el, theme, source, result.svg, result.bindFunctions);
      } catch (err) {
        cleanupOrphanMermaidNodes(renderId);
        if (!el.isConnected || getCurrentMermaidTheme() !== theme) continue;
        applyError(el, theme, source, err);
      }
    }
  });
}

function nodeHasMermaid(node: Node): boolean {
  if (node.nodeType !== 1) return false;
  const el = node as Element;
  return el.matches('[data-md-mermaid="true"]') || el.querySelector('[data-md-mermaid="true"]') !== null;
}

export function initMermaidObserver(root?: HTMLElement): () => void {
  if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') {
    return () => {};
  }

  const target = root ?? document.body;
  let scheduled = false;
  let disposed = false;

  const scheduleHydrate = () => {
    if (scheduled || disposed) return;
    scheduled = true;
    const flush = () => {
      scheduled = false;
      if (disposed) return;
      void hydrateMermaidDiagrams(target);
    };
    if (typeof requestAnimationFrame === 'function') {
      requestAnimationFrame(flush);
    } else {
      queueMicrotask(flush);
    }
  };

  const domObserver = new MutationObserver((mutations) => {
    for (const mutation of mutations) {
      if (mutation.type !== 'childList' || mutation.addedNodes.length === 0) continue;
      for (const added of mutation.addedNodes) {
        if (nodeHasMermaid(added)) {
          scheduleHydrate();
          return;
        }
      }
    }
  });

  const themeObserver = new MutationObserver((mutations) => {
    for (const mutation of mutations) {
      if (mutation.type === 'attributes' && mutation.attributeName === 'data-theme') {
        scheduleHydrate();
        return;
      }
    }
  });

  domObserver.observe(target, { childList: true, subtree: true });
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['data-theme']
  });

  // Hydrate any diagrams already mounted before the observer attached.
  scheduleHydrate();

  return () => {
    disposed = true;
    domObserver.disconnect();
    themeObserver.disconnect();
  };
}
