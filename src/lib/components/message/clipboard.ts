import { writeClipboardText } from '../../clipboard';
import { store } from '../../stores/app.svelte';

export async function writeClipboard(text: string): Promise<boolean> {
  try {
    await writeClipboardText(text);
    return true;
  } catch (e: unknown) {
    const reason = e instanceof Error && e.message ? `: ${e.message}` : '';
    store.showToast(`Couldn't copy to clipboard${reason}`, { variant: 'error' });
    return false;
  }
}
