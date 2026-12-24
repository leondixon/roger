import { describe, expect, test } from 'bun:test';
import path from 'node:path';
import { createServer, resolveConfig } from 'vite';

const REPO_ROOT = path.resolve(import.meta.dir, '..');
const CONFIG_FILE = path.join(REPO_ROOT, 'vite.config.ts');

describe('vite.config.ts Svelte CSS handling', () => {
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

  test('dev server compiles Svelte components with inline scoped CSS and no virtual style request', async () => {
    const server = await createServer({
      configFile: CONFIG_FILE,
      root: REPO_ROOT,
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
    } finally {
      await server.close();
    }
  });
});
