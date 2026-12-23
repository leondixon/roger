import { readFileSync } from 'node:fs';
import type { BunPlugin } from 'bun';
import { compile, compileModule } from 'svelte/compiler';

// Bundled with its own plugin so the DOM build of Svelte can't leak into the server-rendering tests.
export const svelteClient: BunPlugin = {
  name: 'svelte-client',
  setup(build) {
    build.onLoad({ filter: /\.svelte$/ }, ({ path }) => ({
      contents: compile(readFileSync(path, 'utf8'), {
        filename: path,
        generate: 'client',
        css: 'injected'
      }).js.code,
      loader: 'js'
    }));
    build.onLoad({ filter: /\.svelte\.ts$/ }, ({ path }) => {
      const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(readFileSync(path, 'utf8'));
      return {
        contents: compileModule(js, { filename: path, generate: 'client' }).js.code,
        loader: 'js'
      };
    });
  }
};
