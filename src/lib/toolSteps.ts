import type { ToolCallRecord } from './types';

const INTERNAL_SCHEDULER_TOOL_RE =
  /^(?:run\s+)?(?:schedule|manage_task|schedule_?wakeup|cron_?(?:create|list|delete)|task_?output)(?:\s*[:(].*)?$/i;

/** Internal agent scheduling / background-task polling tools that clutter work status. */
export function isInternalSchedulerToolCall(tc: ToolCallRecord): boolean {
  const kind = (tc.kind ?? '').toLowerCase().trim();
  if (kind && kind !== 'other') return false;
  const title = (tc.title ?? '').trim();
  return INTERNAL_SCHEDULER_TOOL_RE.test(title);
}
