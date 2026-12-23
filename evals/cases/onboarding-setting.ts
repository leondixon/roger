import { hiddenRustTest, rustModuleCheck } from '../lib/checks';
import type { EvalCase } from '../types';
import { CLOSING, hidden, RUST_NOTE } from './shared';

export const onboardingSetting: EvalCase = {
  id: 'onboarding-setting',
  title: 'Record when onboarding was completed',
  kind: 'rust',
  workType: 'Small backend feature',
  baseRef: '3a55823^',
  fixRef: '3a55823',
  prompt: `We need to remember when a user finished first-run setup. Add an \`onboarding_completed_at\` field to the app settings in the Rust backend. It is saved with the rest of the app settings and can be set through the settings PATCH, with surrounding whitespace trimmed. It holds an RFC3339 timestamp string and is an empty string until set. Settings saved before this field existed must still load with their values intact, and PATCHing other settings must not clear it. Backend only, no UI needed.

${CLOSING} ${RUST_NOTE}`,
  async check(ctx) {
    // First, while the build left by the run is still current; the behaviour tests force a rebuild.
    const project = await rustModuleCheck(ctx, 'db::tests::');
    const behaviour = await hiddenRustTest(
      ctx,
      'backend/src/db.rs',
      hidden('onboarding-setting.hidden.rs'),
      'onboarding_completion_checks'
    );
    return [project, ...behaviour];
  }
};
