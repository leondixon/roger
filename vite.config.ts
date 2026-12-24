import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'node:url';

const CONFIG_DIR = path.dirname(fileURLToPath(import.meta.url));

// why: a symlinked node_modules in a worktree would otherwise share and wipe the main checkout's live .vite/deps cache.
export function resolveViteCacheDir(rootDir: string): string | undefined {
  try {
    if (!fs.lstatSync(path.join(rootDir, 'node_modules')).isSymbolicLink()) {
      return undefined;
    }
  } catch {
    return undefined;
  }
  const hash = crypto.createHash('sha256').update(rootDir).digest('hex').slice(0, 12);
  return path.join(os.tmpdir(), `roger-vite-cache-${hash}`);
}

export default defineConfig(({ command }) => {
  const isServe = command === 'serve';
  const cacheDir = resolveViteCacheDir(CONFIG_DIR);

  return {
    base: './',
    ...(cacheDir ? { cacheDir } : {}),
    plugins: [
      svelte({
        // In dev mode, inject scoped component CSS directly from compiled `.svelte`
        // JS modules instead of emitting virtual `?svelte&type=style&lang.css` modules.
        // This avoids a `@sveltejs/vite-plugin-svelte` cache-miss bug (e.g. when
        // `git merge` adds or replaces `.svelte` files while Vite is running) where
        // Vite falls back to reading raw `.svelte` source off disk as CSS.
        // Production builds keep `emitCss: true` so Vite extracts `.css` bundles.
        emitCss: !isServe,
        compilerOptions: {
          css: isServe ? 'injected' : 'external'
        }
      })
    ],
    server: {
      host: '127.0.0.1',
      port: 4000,
      strictPort: true,
      proxy: {
        '/api': {
          target: 'http://127.0.0.1:47821',
          changeOrigin: true
        }
      }
    },
    build: {
      outDir: 'dist',
      emptyOutDir: true,
      rollupOptions: {
        input: {
          main: fileURLToPath(new URL('./index.html', import.meta.url)),
          'quick-entry': fileURLToPath(new URL('./quick-entry.html', import.meta.url))
        },
        output: {
          manualChunks(id) {
            if (id.includes('node_modules/highlight.js/')) return 'vendor-hljs';
            if (id.includes('node_modules/lucide-svelte/')) return 'vendor-icons';
          }
        }
      }
    }
  };
});
