export function trackFileDrag(
  node: HTMLElement,
  onChange: (over: boolean) => void
): { destroy: () => void } {
  const over = (e: DragEvent) => {
    if (e.dataTransfer?.types.includes('Files')) onChange(true);
  };
  const leave = (e: DragEvent) => {
    let next = e.relatedTarget instanceof Node ? e.relatedTarget : undefined;
    // why: Chromium reports a textarea's internal shadow node here, which contains() rejects
    const root = next?.getRootNode();
    if (root instanceof ShadowRoot) next = root.host;
    if (!next || !node.contains(next)) onChange(false);
  };
  const end = () => onChange(false);

  node.addEventListener('dragover', over);
  node.addEventListener('dragleave', leave);
  // why: capture, because nested drop targets stop propagation
  node.addEventListener('drop', end, true);
  window.addEventListener('dragend', end, true);
  // why: no pointer events fire during a drag, so a move means a leave or cancel was never reported
  window.addEventListener('pointermove', end, true);

  return {
    destroy() {
      node.removeEventListener('dragover', over);
      node.removeEventListener('dragleave', leave);
      node.removeEventListener('drop', end, true);
      window.removeEventListener('dragend', end, true);
      window.removeEventListener('pointermove', end, true);
    }
  };
}

export function listenDismissClick(target: EventTarget, onDismiss: () => void): () => void {
  const swallow = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.type === 'click') onDismiss();
  };

  target.addEventListener('pointerdown', swallow, true);
  target.addEventListener('click', swallow, true);

  return () => {
    target.removeEventListener('pointerdown', swallow, true);
    target.removeEventListener('click', swallow, true);
  };
}
