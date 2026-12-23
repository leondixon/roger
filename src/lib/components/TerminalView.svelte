<script lang="ts">
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import '@xterm/xterm/css/xterm.css';
  import { api } from '../api';
  import { terminalStore } from '../stores/terminal.svelte';

  interface Props {
    sessionId: string;
    autofocus?: boolean;
    compact?: boolean;
    visible?: boolean;
  }

  let { sessionId, autofocus = false, compact = false, visible = true }: Props = $props();

  let hostEl = $state<HTMLDivElement | null>(null);
  let activeTerm: Terminal | null = null;
  let activeFit: (() => void) | null = null;

  export function focus() {
    activeTerm?.focus();
  }

  export function fit() {
    activeFit?.();
  }

  function decodeBase64(b64: string): Uint8Array {
    if (!b64) return new Uint8Array(0);
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      out[i] = bin.charCodeAt(i);
    }
    return out;
  }

  function resolveTheme() {
    const cs = getComputedStyle(document.documentElement);
    const read = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
    const isLight = document.documentElement.dataset.theme === 'light';
    if (isLight) {
      return {
        background: read('--bg-1', '#f7f7f8'),
        foreground: read('--text-0', '#18181b'),
        cursor: read('--text-0', '#18181b'),
        selectionBackground: 'rgba(59, 130, 246, 0.24)',
        black: '#18181b',
        red: '#dc2626',
        green: '#16a34a',
        yellow: '#ca8a04',
        blue: '#2563eb',
        magenta: '#9333ea',
        cyan: '#0891b2',
        white: '#e4e4e7',
        brightBlack: '#71717a',
        brightRed: '#ef4444',
        brightGreen: '#22c55e',
        brightYellow: '#eab308',
        brightBlue: '#3b82f6',
        brightMagenta: '#a855f7',
        brightCyan: '#06b6d4',
        brightWhite: '#fafafa'
      };
    }
    return {
      background: read('--bg-0', '#0c0c0f'),
      foreground: read('--text-0', '#ececf0'),
      cursor: read('--accent', '#60a5fa'),
      selectionBackground: 'rgba(96, 165, 250, 0.28)',
      black: '#18181b',
      red: '#f87171',
      green: '#4ade80',
      yellow: '#facc15',
      blue: '#60a5fa',
      magenta: '#c084fc',
      cyan: '#22d3ee',
      white: '#e4e4e7',
      brightBlack: '#71717a',
      brightRed: '#fca5a5',
      brightGreen: '#86efac',
      brightYellow: '#fde047',
      brightBlue: '#93c5fd',
      brightMagenta: '#d8b4fe',
      brightCyan: '#67e8f9',
      brightWhite: '#ffffff'
    };
  }

  $effect(() => {
    const el = hostEl;
    const id = sessionId;
    if (!el || !id) return;

    let disposed = false;
    let unsub: (() => void) | null = null;
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;

    const term = new Terminal({
      cursorBlink: true,
      fontSize: compact ? 12 : 12.5,
      lineHeight: 1.35,
      fontFamily:
        "ui-monospace, 'SFMono-Regular', 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace",
      scrollback: 5000,
      convertEol: false,
      theme: resolveTheme()
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(el);

    const fitAndNotify = () => {
      if (disposed || !el.isConnected || el.clientWidth < 40 || el.clientHeight < 20) return;
      try {
        fitAddon.fit();
        terminalStore.resize(id, term.cols, term.rows);
      } catch {
        // ignore transient layout measurements
      }
    };

    activeTerm = term;
    activeFit = fitAndNotify;

    const scheduleFit = () => {
      if (resizeTimer) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => {
        resizeTimer = null;
        fitAndNotify();
      }, 40);
    };

    const dataDisp = term.onData((data) => {
      terminalStore.sendInput(id, data);
    });

    const ro = new ResizeObserver(() => scheduleFit());
    ro.observe(el);

    requestAnimationFrame(() => {
      fitAndNotify();
      if (autofocus && !disposed) term.focus();
    });

    // Load buffered scrollback first, then attach live stream.
    void api
      .getTerminalBuffer(id)
      .then((buf) => {
        if (disposed) return;
        const bytes = decodeBase64(buf.data_b64);
        if (bytes.length > 0) {
          term.write(bytes);
        }
        unsub = terminalStore.subscribeOutput(id, (chunk) => {
          if (!disposed) term.write(chunk);
        });
        scheduleFit();
      })
      .catch(() => {
        if (disposed) return;
        unsub = terminalStore.subscribeOutput(id, (chunk) => {
          if (!disposed) term.write(chunk);
        });
      });

    // React to theme attribute changes on <html>
    const mo = new MutationObserver(() => {
      if (!disposed) {
        term.options.theme = resolveTheme();
      }
    });
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });

    return () => {
      disposed = true;
      if (activeTerm === term) activeTerm = null;
      if (activeFit === fitAndNotify) activeFit = null;
      if (resizeTimer) clearTimeout(resizeTimer);
      ro.disconnect();
      mo.disconnect();
      unsub?.();
      dataDisp.dispose();
      term.dispose();
    };
  });

  // Re-fit and re-focus when a kept-alive terminal tab becomes visible again.
  $effect(() => {
    if (!visible) return;
    requestAnimationFrame(() => {
      activeFit?.();
      if (autofocus) activeTerm?.focus();
    });
  });
</script>

<div
  class="term-host"
  class:compact
  bind:this={hostEl}
  role="region"
  aria-label="Interactive terminal"
></div>

<style>
  .term-host {
    width: 100%;
    height: 100%;
    min-height: 0;
    overflow: hidden;
    padding: 8px 10px;
    background: var(--bg-0);
  }

  .term-host.compact {
    padding: 6px 8px;
  }

  .term-host :global(.xterm) {
    height: 100%;
  }

  .term-host :global(.xterm-viewport) {
    scrollbar-width: thin;
  }
</style>
