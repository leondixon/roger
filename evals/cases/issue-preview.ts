import { fileSha256, result, tsProjectChecks } from '../lib/checks';
import type { CheckContext, CheckResult, EvalCase } from '../types';
import { CLOSING } from './shared';

// Contents at the base commit. Any fix has to restyle the preview, so at least one of these must differ.
const BASE_HASHES: Record<string, string> = {
  'src/lib/components/LinearIssuePreviewCard.svelte': '0139231db7fa79d25b66fd5f37999bc5f7c46e6faafc4868e0de9b3f22ee8323',
  'src/lib/components/LinearIssueHoverPreview.svelte': '98f10a6beaa9d8a8c66c9dbc59af4747811a9ffcfc04aed95f33930bc2e65e66',
  'src/lib/components/orchestrator/LinearIssuePopover.svelte': 'd3c1212dafe6595c8967d99edfca5daa5ae7bd620ff0e1fa22a7be9b14e1d28c',
  'src/app.css': '42bfe6d568de926405487630f6ddef2815d02737f6490ff83961bcb0591cab94'
};

async function previewWasChanged(ctx: CheckContext): Promise<CheckResult> {
  const unchanged = await Promise.all(
    Object.entries(BASE_HASHES).map(async ([file, hash]) => (await fileSha256(ctx, file)) === hash)
  );
  return result(
    'The issue preview is updated',
    unchanged.includes(false),
    'No preview component or app stylesheet differs from the starting commit'
  );
}

export const issuePreview: EvalCase = {
  id: 'issue-preview',
  title: 'Show full titles and descriptions in issue previews',
  kind: 'ts',
  workType: 'UI change',
  baseRef: '80a5f40^',
  fixRef: '80a5f40',
  prompt: `Linear issue hover previews cut off long titles and descriptions. Show them in full in the preview; if the description is too tall, it should scroll inside the preview. The compact version of the preview used elsewhere should keep truncating as it does now.

${CLOSING}`,
  async check(ctx) {
    const project = await tsProjectChecks(ctx);
    return [...project, await previewWasChanged(ctx)];
  }
};
