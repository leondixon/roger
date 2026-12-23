'use strict';

const QUICK_ENTRY_IDLE_MS = 5 * 60 * 1000;
const COMPOSER_IS_EMPTY_SCRIPT = "document.getElementById('quick-entry-input')?.value.trim() === ''";

function createIdleWindowCloser({
  getWindow,
  isBusy,
  idleMs = QUICK_ENTRY_IDLE_MS,
  setTimer = setTimeout,
  clearTimer = clearTimeout
}) {
  let timer = null;
  let generation = 0;

  const isClosable = (win) => Boolean(win) && !win.isDestroyed() && !win.isVisible() && !isBusy();

  function cancel() {
    generation += 1;
    if (timer !== null) clearTimer(timer);
    timer = null;
  }

  async function closeIfIdle() {
    timer = null;
    const scheduled = generation;
    const win = getWindow();
    if (!isClosable(win)) return;
    let isEmpty;
    try {
      isEmpty = await win.webContents.executeJavaScript(COMPOSER_IS_EMPTY_SCRIPT);
    } catch (err) {
      console.warn('[quick-entry] keeping the hidden window, its text could not be checked:', err);
      return;
    }
    // why: the window may have been shown, or shown and hidden again, while the page was answering.
    if (isEmpty !== true || scheduled !== generation || !isClosable(win)) return;
    win.destroy();
  }

  function schedule() {
    cancel();
    timer = setTimer(closeIfIdle, idleMs);
    timer?.unref?.();
  }

  return { schedule, cancel };
}

module.exports = { createIdleWindowCloser, QUICK_ENTRY_IDLE_MS };
