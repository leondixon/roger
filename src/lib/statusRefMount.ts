import { mount, unmount, untrack } from 'svelte';
import StatusChip from './components/StatusChip.svelte';

interface MountedChip {
  chip: ReturnType<typeof mount>;
  original: ChildNode[];
}

/** So nested containers that both attach never mount twice into one placeholder. */
const claimed = new WeakSet<Element>();

/**
 * Attachment for a container of rendered Markdown: puts a live StatusChip into every status
 * placeholder, and follows the HTML as it is replaced.
 */
export function statusChips(container: HTMLElement): () => void {
  const chips = new Map<HTMLElement, MountedChip>();

  function release(host: HTMLElement, { chip, original }: MountedChip) {
    void unmount(chip);
    host.replaceChildren(...original);
    claimed.delete(host);
    chips.delete(host);
  }

  function sync() {
    for (const [host, mounted] of chips) {
      if (!container.contains(host)) release(host, mounted);
    }
    for (const host of container.querySelectorAll<HTMLElement>('[data-status-ref]')) {
      if (claimed.has(host)) continue;
      claimed.add(host);
      const label = host.textContent ?? '';
      // The chip replaces the placeholder's text, and with it any change highlight inside.
      if (host.querySelector('mark')) host.classList.add('status-ref-changed');
      const original = [...host.childNodes];
      host.replaceChildren();
      const chip = untrack(() =>
        mount(StatusChip, {
          target: host,
          props: {
            refId: host.dataset.statusRef ?? '',
            label,
            interactive: !host.closest('a, button, label, summary')
          }
        })
      );
      chips.set(host, { chip, original });
    }
  }

  const observer = new MutationObserver(sync);
  observer.observe(container, { childList: true, subtree: true });
  sync();

  return () => {
    observer.disconnect();
    for (const [host, mounted] of chips) release(host, mounted);
  };
}
