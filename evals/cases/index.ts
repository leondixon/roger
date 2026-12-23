import type { EvalCase } from '../types';
import { issuePreview } from './issue-preview';
import { markdownTables } from './markdown-tables';
import { modelNames } from './model-names';
import { onboardingSetting } from './onboarding-setting';
import { paneScrollbar } from './pane-scrollbar';
import { planDiff } from './plan-diff';
import { textBlocks } from './text-blocks';
import { writeTests } from './write-tests';

export const CASES: EvalCase[] = [
  markdownTables,
  planDiff,
  modelNames,
  issuePreview,
  paneScrollbar,
  writeTests,
  onboardingSetting,
  textBlocks
];
