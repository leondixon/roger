import { blockCandidates, isThreadBlocked, suggestBlock } from '../threadBlocking';
import type { OrchTask } from '../types';
import { store } from './app.svelte';
import { orchestratorStore } from './orchestrator.svelte';

/**
 * Turns a card note such as "wait for the orbit mocks" into an offer to hold that card. Create it
 * while a card component initialises.
 */
export class HoldRequest {
  private readonly getTask: () => OrchTask | null;
  private readonly getNote: () => string;
  private added = $state<string[]>([]);
  private removed = $state<string[]>([]);
  private dismissed = $state(false);
  busy = $state(false);
  pickerOpen = $state(false);

  constructor(getTask: () => OrchTask | null, getNote: () => string) {
    this.getTask = getTask;
    this.getNote = getNote;
    $effect(() => {
      if (!this.hasNote) this.reset();
    });
  }

  private readonly hasNote = $derived.by(() => this.getNote().trim().length > 0);

  readonly candidates = $derived.by((): OrchTask[] => {
    const task = this.hasNote ? this.getTask() : null;
    if (!task || isThreadBlocked(task)) return [];
    return blockCandidates(
      orchestratorStore.tasks,
      task.id,
      orchestratorStore.acknowledgedTaskIds,
      Date.now()
    );
  });

  private readonly suggestion = $derived.by(() => suggestBlock(this.getNote(), this.candidates));

  readonly picks = $derived.by((): OrchTask[] => {
    const matched = new Set(this.suggestion?.matches.map((t) => t.id));
    return this.candidates.filter(
      (t) => this.added.includes(t.id) || (matched.has(t.id) && !this.removed.includes(t.id))
    );
  });

  readonly active = $derived.by(
    () => !this.dismissed && this.candidates.length > 0 && this.suggestion !== null
  );

  toggle(id: string) {
    if (this.picks.some((t) => t.id === id)) {
      this.added = this.added.filter((other) => other !== id);
      this.removed = [...this.removed, id];
    } else {
      this.removed = this.removed.filter((other) => other !== id);
      this.added = [...this.added, id];
    }
  }

  dismiss() {
    this.dismissed = true;
    this.pickerOpen = false;
  }

  reset() {
    this.added = [];
    this.removed = [];
    this.dismissed = false;
    this.pickerOpen = false;
  }

  /** True once the card is on hold. The deck may already show another card by then. */
  async hold(): Promise<boolean> {
    const task = this.getTask();
    if (!task || this.busy) return false;
    if (this.picks.length === 0) {
      this.pickerOpen = true;
      return false;
    }
    const picks = this.picks;
    this.busy = true;
    try {
      await orchestratorStore.blockTask(
        task.id,
        picks.map((t) => t.id),
        this.getNote()
      );
      store.showToast(
        picks.length === 1
          ? `On hold until “${picks[0].title}” is done`
          : `On hold until ${picks.length} threads are done`,
        { variant: 'success' }
      );
      return true;
    } catch (e: unknown) {
      store.showErrorToast(e instanceof Error ? e.message : 'Failed to hold this card', {
        autoFix: false
      });
      return false;
    } finally {
      this.busy = false;
    }
  }
}
