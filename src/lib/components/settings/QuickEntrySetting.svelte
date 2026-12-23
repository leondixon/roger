<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { store } from '../../stores/app.svelte';
  import type { QuickEntryStatus } from '../../types';
  import Banner from '../ui/Banner.svelte';
  import Button from '../ui/Button.svelte';
  import Kbd from '../ui/Kbd.svelte';
  import Switch from '../ui/Switch.svelte';
  import { IS_MAC } from './model';
  import type { SettingsSearch } from './search.svelte';
  import SettingRow from './SettingRow.svelte';

  let { search }: { search: SettingsSearch } = $props();

  const LABEL_ID = 'setting-quick-entry-label';
  const CHANGE_ID = 'quick-entry-change';

  const supported =
    typeof window !== 'undefined' &&
    typeof window.rogerDesktop?.getQuickEntryConfig === 'function' &&
    typeof window.rogerDesktop?.setQuickEntryConfig === 'function';

  let quickEntry = $state<QuickEntryStatus | null>(null);
  let loadError = $state<string | null>(null);
  let busy = $state(false);
  let recording = $state(false);
  let recordHint = $state<string | null>(null);
  let recorderEl = $state<HTMLButtonElement | null>(null);

  const entry = $derived(search.entry('quick-entry'));

  onMount(() => {
    void load();
  });

  async function load() {
    if (!supported) return;
    try {
      quickEntry = (await window.rogerDesktop!.getQuickEntryConfig!()) ?? null;
      loadError = null;
    } catch (err: any) {
      loadError = err?.message || 'Could not read quick-entry settings.';
    }
  }

  async function update(patch: { enabled?: boolean; shortcut?: string }) {
    if (!supported || busy) return;
    busy = true;
    try {
      quickEntry = await window.rogerDesktop!.setQuickEntryConfig!(patch);
      loadError = null;
    } catch (err: any) {
      loadError = err?.message || 'Could not save quick-entry settings.';
    } finally {
      busy = false;
    }
  }

  async function openNow() {
    try {
      await window.rogerDesktop?.toggleQuickEntry?.();
    } catch (err: any) {
      store.showToast(err?.message || 'Could not open the quick-entry window', { variant: 'error' });
    }
  }

  function formatAccelerator(accel: string): string {
    const parts = accel.split('+').map((p) => p.trim()).filter(Boolean);
    const map: Record<string, string> = IS_MAC
      ? {
          commandorcontrol: '⌘',
          cmdorctrl: '⌘',
          command: '⌘',
          cmd: '⌘',
          control: '⌃',
          ctrl: '⌃',
          alt: '⌥',
          option: '⌥',
          shift: '⇧',
          space: 'Space'
        }
      : {
          commandorcontrol: 'Ctrl',
          cmdorctrl: 'Ctrl',
          control: 'Ctrl',
          ctrl: 'Ctrl',
          alt: 'Alt',
          shift: 'Shift',
          super: 'Win',
          space: 'Space'
        };
    const out = parts.map((p) => map[p.toLowerCase()] ?? p);
    return IS_MAC ? out.join('') : out.join('+');
  }

  function acceleratorKey(e: KeyboardEvent): string | null {
    const code = e.code;
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    if (/^Digit\d$/.test(code)) return code.slice(5);
    if (/^F\d{1,2}$/.test(code)) return code;
    const named: Record<string, string> = {
      Space: 'Space',
      ArrowUp: 'Up',
      ArrowDown: 'Down',
      ArrowLeft: 'Left',
      ArrowRight: 'Right',
      Enter: 'Return',
      Backspace: 'Backspace',
      Delete: 'Delete',
      Comma: ',',
      Period: '.',
      Slash: '/',
      Semicolon: ';',
      Quote: "'",
      BracketLeft: '[',
      BracketRight: ']',
      Backslash: '\\',
      Minus: '-',
      Equal: '=',
      Backquote: '`'
    };
    return named[code] ?? null;
  }

  async function startRecording() {
    recordHint = null;
    recording = true;
    await tick();
    recorderEl?.focus();
  }

  async function stopRecording() {
    recording = false;
    recordHint = null;
    await tick();
    document.getElementById(CHANGE_ID)?.focus();
  }

  $effect(() => {
    if (!recording) return;
    return untrack(() =>
      registerEscapeLayer('settings-shortcut-recorder', () => {
        void stopRecording();
        return true;
      })
    );
  });

  async function saveShortcut(shortcut: string) {
    await update({ shortcut });
    await tick();
    document.getElementById(CHANGE_ID)?.focus();
  }

  function handleRecorderKeydown(e: KeyboardEvent) {
    if (e.key === 'Tab' || e.key === 'Escape') return;
    e.preventDefault();
    // App's window keydown ignores defaultPrevented, so a recorded combo would also fire its command.
    e.stopPropagation();
    if (['Meta', 'Control', 'Shift', 'Alt', 'OS'].includes(e.key)) return;
    const key = acceleratorKey(e);
    const mods: string[] = [];
    if (IS_MAC ? e.metaKey : e.ctrlKey) mods.push('CommandOrControl');
    if (IS_MAC && e.ctrlKey) mods.push('Control');
    if (e.altKey) mods.push('Alt');
    if (e.shiftKey) mods.push('Shift');
    if (!key) {
      recordHint = 'That key can’t be used. Try a letter, number, or Space.';
      return;
    }
    if (!mods.some((m) => m !== 'Shift')) {
      recordHint = `Include ${IS_MAC ? '⌘, ⌃, or ⌥' : 'Ctrl or Alt'} so the shortcut doesn’t clash with typing.`;
      return;
    }
    recording = false;
    recordHint = null;
    void saveShortcut([...mods, key].join('+'));
  }
</script>

<SettingRow labelId={LABEL_ID} label={entry.label} description={entry.description} {search} wrap>
  {#if supported && quickEntry}
    <Switch
      id="setting-quick-entry"
      labelledBy={LABEL_ID}
      describedBy={`${LABEL_ID}-desc`}
      checked={quickEntry.enabled}
      disabled={busy}
      onChange={(enabled) => void update({ enabled })}
    />
  {/if}

  {#snippet extra()}
    {#if !supported}
      <p class="muted-note">Available in the Roger desktop app.</p>
    {:else if quickEntry}
      <div class="qe-controls">
        <span class="qe-key-label" id="quick-entry-shortcut-label">Shortcut</span>
        {#if recording}
          <button
            bind:this={recorderEl}
            type="button"
            class="shortcut-recorder"
            aria-labelledby="quick-entry-shortcut-label"
            aria-describedby="quick-entry-note"
            onkeydown={handleRecorderKeydown}
            onblur={() => {
              recording = false;
              recordHint = null;
            }}
          >
            Press new shortcut… <span class="qe-esc"><Kbd size="xs">Esc</Kbd> to cancel</span>
          </button>
        {:else}
          <Kbd aria-labelledby="quick-entry-shortcut-label">{formatAccelerator(quickEntry.shortcut)}</Kbd>
          <Button
            id={CHANGE_ID}
            variant="ghost"
            size="sm"
            disabled={busy}
            aria-label="Change quick-entry shortcut"
            onclick={() => void startRecording()}
          >
            Change
          </Button>
        {/if}
        <Button
          class="qe-open"
          variant="secondary"
          size="sm"
          disabled={typeof window.rogerDesktop?.toggleQuickEntry !== 'function'}
          onclick={() => void openNow()}
        >
          Open now
        </Button>
      </div>
      <p
        id="quick-entry-note"
        class="muted-note"
        class:warn-note={Boolean(recordHint || quickEntry.error)}
        role="status"
        aria-live="polite"
      >
        {#if recordHint}
          {recordHint}
        {:else if quickEntry.error}
          {quickEntry.error} Try a different shortcut.
        {:else if quickEntry.enabled && quickEntry.registered}
          Press {formatAccelerator(quickEntry.shortcut)} from any app to open it.
        {:else if !quickEntry.enabled}
          The global shortcut is off. Open now still works.
        {/if}
      </p>
    {:else if loadError}
      <Banner tone="warning" compact>{loadError}</Banner>
    {:else}
      <p class="muted-note">Loading…</p>
    {/if}
  {/snippet}
</SettingRow>

<style>
  .muted-note {
    margin: 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-muted);
  }

  .muted-note:empty {
    display: none;
  }

  .warn-note {
    color: var(--warning);
  }

  .qe-controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .qe-controls :global(.qe-open) {
    margin-left: auto;
  }

  .qe-key-label {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .shortcut-recorder {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    border: 1px dashed var(--accent-border);
    background: var(--accent-soft);
    color: var(--text-strong);
    font-size: 12px;
    cursor: text;
  }

  .shortcut-recorder:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .qe-esc {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-size: 11px;
  }
</style>
