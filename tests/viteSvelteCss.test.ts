import { describe, expect, test } from 'bun:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createServer, resolveConfig } from 'vite';
import { resolveViteCacheDir } from '../vite.config';

const REPO_ROOT = path.resolve(import.meta.dir, '..');
const CONFIG_FILE = path.join(REPO_ROOT, 'vite.config.ts');

describe('vite.config.ts Svelte CSS handling', () => {
  test('isolates Vite cacheDir when node_modules is a symlink and keeps default otherwise', () => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'roger-vite-cache-dir-'));
    try {
      const mainCheckout = path.join(tmpRoot, 'main');
      const mainNodeModules = path.join(mainCheckout, 'node_modules');
      const worktreeA = path.join(tmpRoot, 'wt-a');
      const worktreeB = path.join(tmpRoot, 'wt-b');
      const emptyDir = path.join(tmpRoot, 'empty');

      fs.mkdirSync(mainNodeModules, { recursive: true });
      fs.mkdirSync(worktreeA, { recursive: true });
      fs.mkdirSync(worktreeB, { recursive: true });
      fs.mkdirSync(emptyDir, { recursive: true });
      fs.symlinkSync(mainNodeModules, path.join(worktreeA, 'node_modules'), 'dir');
      fs.symlinkSync(mainNodeModules, path.join(worktreeB, 'node_modules'), 'dir');

      expect(resolveViteCacheDir(mainCheckout)).toBeUndefined();
      expect(resolveViteCacheDir(emptyDir)).toBeUndefined();

      const cacheA = resolveViteCacheDir(worktreeA);
      const cacheB = resolveViteCacheDir(worktreeB);
      expect(cacheA).toBeDefined();
      expect(cacheB).toBeDefined();
      expect(cacheA).not.toBe(cacheB);
      expect(cacheA!.startsWith(os.tmpdir())).toBe(true);
      expect(cacheA!.includes('node_modules')).toBe(false);
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  test('injects scoped Svelte CSS in dev (serve) mode and extracts external CSS in production builds', async () => {
    const serveConfig = await resolveConfig({ configFile: CONFIG_FILE, root: REPO_ROOT }, 'serve', 'development');
    const serveSveltePlugin = serveConfig.plugins.find((p) => p.name === 'vite-plugin-svelte');
    expect(serveSveltePlugin).toBeDefined();
    expect(serveSveltePlugin?.api?.options?.emitCss).toBe(false);
    expect(serveSveltePlugin?.api?.options?.compilerOptions?.css).toBe('injected');
    expect(serveSveltePlugin?.api?.options?.compilerOptions?.hmr).toBe(true);

    const buildConfig = await resolveConfig({ configFile: CONFIG_FILE, root: REPO_ROOT }, 'build', 'production');
    const buildSveltePlugin = buildConfig.plugins.find((p) => p.name === 'vite-plugin-svelte');
    expect(buildSveltePlugin).toBeDefined();
    expect(buildSveltePlugin?.api?.options?.emitCss).toBe(true);
    expect(buildSveltePlugin?.api?.options?.compilerOptions?.css).toBe('external');
    expect(buildSveltePlugin?.api?.options?.compilerOptions?.hmr).toBe(false);
  });

  test('dev server compiles Svelte components with inline scoped CSS without touching node_modules/.vite', async () => {
    const cacheDir = fs.mkdtempSync(path.join(os.tmpdir(), 'roger-vite-svelte-css-'));
    const sharedViteCache = path.join(REPO_ROOT, 'node_modules', '.vite');
    const hadSharedCacheBefore = fs.existsSync(sharedViteCache);
    const sharedMetaBefore = fs.existsSync(path.join(sharedViteCache, 'deps', '_metadata.json'))
      ? fs.readFileSync(path.join(sharedViteCache, 'deps', '_metadata.json'), 'utf8')
      : null;

    // why: tests must use an isolated cacheDir so running bun test never wipes a live dev server's node_modules/.vite/deps.
    const server = await createServer({
      configFile: CONFIG_FILE,
      root: REPO_ROOT,
      cacheDir,
      logLevel: 'silent',
      optimizeDeps: {
        noDiscovery: true
      },
      server: {
        middlewareMode: true,
        hmr: false,
        watch: null
      }
    });

    try {
      expect(fs.realpathSync(server.config.cacheDir)).toBe(fs.realpathSync(cacheDir));

      const result = await server.transformRequest(
        '/src/lib/components/orchestrator/OrchestratorPlanDocument.svelte'
      );
      expect(result).not.toBeNull();
      const code = result?.code ?? '';

      // Must never emit a virtual `?svelte&type=style` import in dev mode
      // (which could cache-miss on git merge and serve raw `.svelte` source as CSS).
      expect(code).not.toContain('?svelte&type=style');
      expect(code).not.toContain('<script lang="ts">');
      expect(code).not.toContain('</style>');

      // Compiled scoped CSS must be embedded directly and injected via Svelte 5's append_styles.
      expect(code).toContain('append_styles');
      const hashMatch = code.match(/hash:\s*['"](svelte-[a-z0-9]+)['"]/);
      expect(hashMatch).not.toBeNull();
      const scopedHash = hashMatch![1];
      expect(code).toMatch(new RegExp(`\\.[a-zA-Z0-9_-]+\\.${scopedHash}\\b`));

      expect(fs.existsSync(sharedViteCache)).toBe(hadSharedCacheBefore);
      if (sharedMetaBefore !== null) {
        expect(fs.readFileSync(path.join(sharedViteCache, 'deps', '_metadata.json'), 'utf8')).toBe(
          sharedMetaBefore
        );
      }
    } finally {
      await server.close();
      fs.rmSync(cacheDir, { recursive: true, force: true });
    }
  });
});
