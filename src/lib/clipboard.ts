export const COPY_FEEDBACK_MS = 1600;

export type CopyState = 'idle' | 'copied' | 'failed';

export async function writeClipboardText(text: string): Promise<void> {
  if (window.rogerDesktop?.copyText) await window.rogerDesktop.copyText(text);
  else await navigator.clipboard.writeText(text);
}

export function createCopyFeedback(onState: (state: CopyState) => void) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;

  return {
    async copy(text: string) {
      const current = ++generation;
      let state: CopyState = 'copied';
      try {
        await writeClipboardText(text);
      } catch {
        state = 'failed';
      }
      if (current !== generation) return;
      clearTimeout(timer);
      onState(state);
      timer = setTimeout(() => onState('idle'), COPY_FEEDBACK_MS);
    },
    reset() {
      generation++;
      clearTimeout(timer);
      onState('idle');
    }
  };
}
