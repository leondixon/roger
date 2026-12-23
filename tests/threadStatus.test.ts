import { describe, expect, test } from 'bun:test';
import { describeThreadStatus } from '../src/lib/threadStatus';
import type { OrchTask } from '../src/lib/types';
import cases from './fixtures/threadStatus.json';

describe('describeThreadStatus', () => {
  for (const { name, task, label, tone } of cases) {
    test(name, () => {
      expect(describeThreadStatus(task as unknown as OrchTask)).toEqual({
        label,
        tone: tone as ReturnType<typeof describeThreadStatus>['tone']
      });
    });
  }
});
