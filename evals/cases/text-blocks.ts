import { hiddenRustTest, rustModuleCheck } from '../lib/checks';
import type { EvalCase } from '../types';
import { CLOSING, hidden, RUST_NOTE } from './shared';

export const textBlocks: EvalCase = {
  id: 'text-blocks',
  title: 'Separate chat text around tool calls',
  kind: 'rust',
  workType: 'Backend bug fix',
  baseRef: '086b1c8^',
  fixRef: '086b1c8',
  prompt: `In chat, the assistant's text before and after a tool call runs together ("Checking servers.Building the check."). They should be separate paragraphs: exactly one blank line between them, however many tool calls happen in between. Text that isn't interrupted by a tool call must not be split, and a reply that starts with a tool call shouldn't start with a blank line. The streamed text goes through \`ClankNarrationRouter\` in backend/src/routes.rs; fix it there and keep its existing method signatures.

${CLOSING} ${RUST_NOTE}`,
  async check(ctx) {
    // First, while the build left by the run is still current; the behaviour tests force a rebuild.
    const project = await rustModuleCheck(ctx, 'clank_narration_router_tests');
    const behaviour = await hiddenRustTest(
      ctx,
      'backend/src/routes.rs',
      hidden('text-blocks.hidden.rs'),
      'reply_paragraph_checks'
    );
    return [project, ...behaviour];
  }
};
