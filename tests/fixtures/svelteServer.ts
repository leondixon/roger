import { readFileSync } from 'node:fs';
import { plugin, type BunPlugin } from 'bun';
import { compile, compileModule } from 'svelte/compiler';

export const svelteServer: BunPlugin = {
  name: 'svelte-ssr',
  setup(build) {
    build.onLoad({ filter: /\.svelte$/ }, ({ path }) => ({
      contents: compile(readFileSync(path, 'utf8'), { filename: path, generate: 'server' }).js.code,
      loader: 'js'
    }));
    build.onLoad({ filter: /\.svelte\.ts$/ }, ({ path }) => {
      const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(readFileSync(path, 'utf8'));
      return {
        contents: compileModule(js, { filename: path, generate: 'server' }).js.code,
        loader: 'js'
      };
    });
  }
};

let registered = false;

export function registerSvelteServer(): void {
  if (registered) return;
  plugin(svelteServer);
  registered = true;
}
