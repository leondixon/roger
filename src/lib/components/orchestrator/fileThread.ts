import { getContext, setContext } from 'svelte';

const KEY = Symbol('file-thread');

type ThreadId = () => string | null | undefined;

/** File links rendered below the caller are read from this thread's folder. */
export function provideFileThread(taskId: ThreadId) {
  setContext(KEY, taskId);
}

export function useFileThread(): () => string | null {
  const taskId = getContext<ThreadId | undefined>(KEY);
  return () => taskId?.() ?? null;
}
