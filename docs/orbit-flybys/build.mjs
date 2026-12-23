import path from 'node:path';

const here = import.meta.dir;
const result = await Bun.build({ entrypoints: [path.join(here, 'preview.ts')], minify: true, target: 'browser' });
if (!result.success) throw new AggregateError(result.logs, 'Flyby preview failed to bundle');
const script = (await result.outputs[0].text()).replaceAll('</script', '<\\/script').trim();
const template = await Bun.file(path.join(here, 'template.html')).text();
await Bun.write(path.join(here, 'preview.html'), template.replace('/*PREVIEW*/', () => script));
