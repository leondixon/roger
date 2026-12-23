const PAUSED_ATTRIBUTE = 'data-idle-paused';
const ANIMATION_EVENTS = ['animationstart', 'animationend', 'animationcancel'];

function endlessBoxes(element: Element): string[] {
  const boxes = new Map<string, boolean>();
  for (const animation of element.getAnimations({ subtree: true })) {
    const effect = animation.effect as KeyframeEffect | null;
    if (!('animationName' in animation) || effect?.target !== element) continue;
    const { iterations, endTime } = effect.getComputedTiming();
    if (Number(animation.currentTime) >= Number(endTime)) continue;
    const box = effect.pseudoElement?.replace('::', '') ?? 'self';
    boxes.set(box, iterations === Infinity && boxes.get(box) !== false);
  }
  return [...boxes].filter(([, endless]) => endless).map(([box]) => box);
}

/**
 * why: finite animations keep running, as freezing an entrance half way would leave the UI stuck.
 * Pausing goes through CSS because Chromium keeps a WAAPI-paused CSS animation alive after its
 * class is removed, so play() would restart spinners that should be gone.
 */
export function pauseAnimationsWhileIdle(
  doc: Document = document,
  win: Window = window,
  onWindowFocusChange = win.rogerDesktop?.onWindowFocusChange
): () => void {
  const marked = new Set<Element>();
  let idle = false;
  let windowFocused = onWindowFocusChange ? true : doc.hasFocus();

  function unmark(element: Element) {
    element.removeAttribute(PAUSED_ATTRIBUTE);
    marked.delete(element);
  }

  function mark(element: Element) {
    const boxes = endlessBoxes(element);
    if (boxes.length === 0) return unmark(element);
    element.setAttribute(PAUSED_ATTRIBUTE, boxes.join(' '));
    marked.add(element);
  }

  function resume() {
    for (const element of marked) unmark(element);
  }

  function update() {
    const next = doc.visibilityState === 'hidden' || !windowFocused;
    if (next === idle) return;
    idle = next;
    if (!idle) return resume();
    const targets = doc.getAnimations().map((animation) => (animation.effect as KeyframeEffect | null)?.target);
    for (const target of new Set(targets)) if (target) mark(target);
  }

  function onAnimationChange(event: Event) {
    if (!idle) return;
    for (const element of marked) if (!element.isConnected) unmark(element);
    mark(event.target as Element);
  }

  // why: blur also fires when focus moves into one of the page's own
  // iframes, and hasFocus() only reflects that once the event has been handled.
  const readDomFocus = () =>
    setTimeout(() => {
      windowFocused = doc.hasFocus();
      update();
    });

  doc.addEventListener('visibilitychange', update);
  for (const type of ANIMATION_EVENTS) doc.addEventListener(type, onAnimationChange, true);
  let stopWatchingFocus: () => void;
  if (onWindowFocusChange) {
    stopWatchingFocus = onWindowFocusChange((focused) => {
      windowFocused = focused;
      update();
    });
  } else {
    win.addEventListener('focus', readDomFocus);
    win.addEventListener('blur', readDomFocus);
    stopWatchingFocus = () => {
      win.removeEventListener('focus', readDomFocus);
      win.removeEventListener('blur', readDomFocus);
    };
  }
  update();

  return () => {
    stopWatchingFocus();
    doc.removeEventListener('visibilitychange', update);
    for (const type of ANIMATION_EVENTS) doc.removeEventListener(type, onAnimationChange, true);
    resume();
  };
}
