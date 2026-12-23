import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { result, tsProjectChecks } from '../lib/checks';
import type { CheckContext, CheckResult, EvalCase } from '../types';
import { CLOSING } from './shared';

// Chromium drops ::-webkit-scrollbar rules on an element that sets either property.
const SETTING =
  /(?<![-\w])scrollbar(?:-width|-color|Width|Color)\s*[:=]\s*(?!\s*["'{]*\s*(?:auto|initial|unset|revert))["'{]*[^;"'}\n]+/g;
const GLOBAL_OR_PANE = /^(?:\*|html|body|:root)(?![\w-])[^\s>+~]*$|\.(?:lin-|linear-pane)/;

const applicable = (source: string) =>
  source
    .replace(/<script\b[\s\S]*?<\/script>|<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '')
    // Never applies in Chromium, which supports the selector.
    .replace(/@supports\s+not\s*\(?\s*selector\(\s*::-webkit-scrollbar[^{]*\{(?:[^{}]|\{[^{}]*\})*\}/g, '');

function scrollbarOverrides(appCss: string, component: string): string[] {
  const inPane = applicable(component).match(SETTING) ?? [];
  const inApp = [...applicable(appCss).matchAll(/([^{};]+)\{([^{}]*)\}/g)].flatMap(([, selectors, body]) => {
    const reaches = selectors.split(',').some((selector) => GLOBAL_OR_PANE.test(selector.trim()));
    return reaches ? (body.match(SETTING) ?? []).map((setting) => `${selectors.trim()} { ${setting} }`) : [];
  });
  return [...inPane, ...inApp];
}

async function scrollbarCheck(ctx: CheckContext): Promise<CheckResult> {
  const read = (file: string) => readFile(path.join(ctx.dir, file), 'utf8');
  const overrides = scrollbarOverrides(
    await read('src/app.css'),
    await read('src/lib/components/orchestrator/LinearIssuesPane.svelte')
  );
  return result(
    'The Linear issue list takes the same scrollbar style as other panes',
    overrides.length === 0,
    overrides.join('\n')
  );
}

export const paneScrollbar: EvalCase = {
  id: 'pane-scrollbar',
  title: 'Restore the dark scrollbar in the Linear pane',
  kind: 'ts',
  workType: 'UI bug diagnosis',
  baseRef: '4a89cf8^',
  fixRef: '4a89cf8',
  prompt: `The Linear issues pane shows the native white scrollbar instead of the app's thin dark one. Find out why and fix it so it matches the other panes.

${CLOSING}`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, await scrollbarCheck(ctx)];
  }
};
