<script lang="ts">
  import { onMount, tick } from 'svelte';

  const bridge = window.rogerDesktop;
  const isMac = bridge?.platform === 'darwin';

  let text = $state('');
  let sending = $state(false);
  let error = $state('');
  let iconFailed = $state(false);
  let textarea: HTMLTextAreaElement | undefined = $state();

  const canSend = $derived(text.trim().length > 0 && !sending);

  async function focusComposer() {
    await tick();
    textarea?.focus();
    textarea?.select();
  }

  async function close() {
    error = '';
    if (!bridge?.closeQuickEntry) return;
    await bridge.closeQuickEntry();
  }

  async function submit() {
    const trimmed = text.trim();
    if (!trimmed || sending) return;
    if (!bridge?.submitQuickEntry) {
      error = 'Quick entry is only available in the Roger desktop app.';
      return;
    }
    sending = true;
    error = '';
    try {
      await bridge.submitQuickEntry({ text: trimmed });
      text = '';
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      sending = false;
    }
    if (error) {
      await tick();
      textarea?.focus();
    }
  }

  function handleComposerKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      void submit();
    }
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && !event.isComposing) {
      event.preventDefault();
      void close();
    }
  }

  onMount(() => {
    void focusComposer();
    return bridge?.onQuickEntryShown?.(() => {
      error = '';
      void focusComposer();
    });
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<main class="shell">
  <form
    class="card"
    aria-label="Roger quick entry"
    onsubmit={(event) => {
      event.preventDefault();
      void submit();
    }}
  >
    <label class="visually-hidden" for="quick-entry-input">Message Roger</label>
    <textarea
      id="quick-entry-input"
      bind:this={textarea}
      bind:value={text}
      onkeydown={handleComposerKeydown}
      placeholder="Ask Roger anything…"
      rows="2"
      spellcheck="true"
      aria-describedby="quick-entry-hint quick-entry-error"
      disabled={sending}
    ></textarea>

    <p id="quick-entry-error" class="error" role="alert" aria-live="assertive" data-no-autofix>{error}</p>

    <div class="footer">
      {#if !iconFailed}
        <img
          class="roger-icon"
          src="./icon.png"
          alt=""
          aria-hidden="true"
          width="18"
          height="18"
          draggable="false"
          onerror={() => (iconFailed = true)}
        />
      {/if}
      <span id="quick-entry-hint" class="hint">
        <kbd>↵</kbd> send · <kbd>{isMac ? '⇧↵' : 'Shift+↵'}</kbd> newline · <kbd>Esc</kbd> close
      </span>

      <button type="submit" class="send" disabled={!canSend} aria-label={sending ? 'Sending…' : 'Send message'}>
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
          <path d="M8 13V3M3.5 7.5 8 3l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>
    </div>
  </form>
</main>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    padding: 0;
    height: 100%;
    background: transparent;
    overflow: hidden;
    -webkit-font-smoothing: antialiased;
  }

  .shell {
    --qe-surface: #ffffff;
    --qe-hairline: rgba(20, 20, 24, 0.1);
    --qe-text: #17181c;
    --qe-muted: #5f636b;
    /* Roger's brass-amber, matching the Amber accent tokens in app.css (white on fill 5.1:1) */
    --qe-accent: #9c6118;
    --qe-accent-hover: #84510f;
    --qe-on-accent: #ffffff;
    --qe-focus: #9c6118;
    --qe-rim: #d99b52;
    --qe-error: #b42318;
    --qe-shadow: 0 1px 2px rgba(0, 0, 0, 0.06), 0 4px 14px rgba(0, 0, 0, 0.12);

    box-sizing: border-box;
    height: 100vh;
    /* Must match the gutter baked into QUICK_ENTRY_WIDTH/HEIGHT in electron/main.cjs; holds the 0 4px 14px shadow. */
    padding: 20px;
    font-family: 'Inter', -apple-system, BlinkMacSystemFont, 'SF Pro Text', system-ui, sans-serif;
    color: var(--qe-text);
  }

  @media (prefers-color-scheme: dark) {
    .shell {
      --qe-surface: #1c1d22;
      --qe-hairline: rgba(255, 255, 255, 0.1);
      --qe-text: #eef0f2;
      --qe-muted: #9aa0a9;
      /* Dark ink on the bright visor amber: 7.8:1 */
      --qe-accent: #d99b52;
      --qe-accent-hover: #c98a42;
      --qe-on-accent: #141210;
      --qe-focus: #d99b52;
      --qe-error: #ff8a80;
      --qe-shadow: 0 1px 2px rgba(0, 0, 0, 0.3), 0 4px 14px rgba(0, 0, 0, 0.45);
    }
  }

  .card {
    box-sizing: border-box;
    height: 100%;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 14px 10px;
    background: var(--qe-surface);
    border: none;
    border-radius: 18px;
    box-shadow: var(--qe-shadow);
    -webkit-app-region: drag;
  }

  textarea,
  button {
    -webkit-app-region: no-drag;
  }

  textarea {
    flex: 1;
    min-height: 0;
    resize: none;
    border: none;
    outline: none;
    background: transparent;
    color: inherit;
    font: inherit;
    font-size: 15px;
    line-height: 1.45;
    padding: 0 2px;
  }

  textarea::placeholder {
    color: var(--qe-muted);
  }

  .footer {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .roger-icon {
    flex-shrink: 0;
    width: 18px;
    height: 18px;
    border-radius: 5px;
    object-fit: cover;
    image-rendering: pixelated;
    user-select: none;
    -webkit-user-drag: none;
  }

  .hint {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    color: var(--qe-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  kbd {
    font: inherit;
  }

  .send {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border: none;
    border-radius: 999px;
    background: var(--qe-accent);
    color: var(--qe-on-accent);
    cursor: pointer;
    transition: background-color 120ms ease, opacity 120ms ease;
  }

  .send:hover:not(:disabled) {
    background: var(--qe-accent-hover);
  }

  .send:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .send:focus-visible {
    outline: 2px solid var(--qe-focus);
    outline-offset: 2px;
  }

  .error {
    flex-shrink: 0;
    margin: 0;
    padding: 0 2px;
    font-size: 11px;
    line-height: 1.3;
    color: var(--qe-error);
  }

  .error:empty {
    display: none;
  }

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
    border: 0;
  }

  @media (prefers-reduced-motion: reduce) {
    .send {
      transition: none;
    }
  }
</style>
