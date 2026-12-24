import { api } from '../api';
import { isThreadRef } from '../markdownInline';
import type { StatusRefItem } from '../types';

export const STATUS_REFRESH_MS = 15_000;
export const STATUS_RETRY_MS = 60_000;
export const STATUS_RETURN_MS = 5_000;
export const STATUS_EXPIRY_MS = 300_000;
const BATCH_SIZE = 50;

/**
 * Status answers from the backend. Linear issues are polled while something shows them; threads are
 * live in the orchestrator store, so only ones it lacks are looked up here, once.
 */
class StatusRefStore {
  items = $state<Record<string, StatusRefItem>>({});

  private watchers = new Map<string, number>();
  private fetchedAt = new Map<string, number>();
  private answeredAt = new Map<string, number>();
  private linearPausedUntil = 0;
  private askedThreads = new Set<string>();
  private failedThreads = new Map<string, number>();
  private inFlight = new Set<string>();
  private queue = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;

  lookupThread(id: string) {
    const failedAt = this.failedThreads.get(id);
    if (this.askedThreads.has(id)) return;
    if (failedAt !== undefined && Date.now() - failedAt < STATUS_RETRY_MS) return;
    this.askedThreads.add(id);
    this.enqueue(id);
  }

  forgetThread(id: string) {
    this.failedThreads.delete(id);
    if (this.askedThreads.delete(id)) delete this.items[id];
  }

  /** Keeps a Linear issue fresh until the returned release is called. */
  watch(key: string): () => void {
    if (this.watchers.size === 0) {
      document.addEventListener('visibilitychange', this.onVisibilityChange);
      window.addEventListener('focus', this.refreshOnReturn);
      this.startTimer();
    }
    this.watchers.set(key, (this.watchers.get(key) ?? 0) + 1);
    if (this.isStale(key)) this.enqueue(key);

    return () => {
      const left = (this.watchers.get(key) ?? 1) - 1;
      if (left > 0) {
        this.watchers.set(key, left);
        return;
      }
      this.watchers.delete(key);
      if (this.watchers.size > 0) return;
      this.stopTimer();
      document.removeEventListener('visibilitychange', this.onVisibilityChange);
      window.removeEventListener('focus', this.refreshOnReturn);
    };
  }

  private startTimer() {
    if (this.timer !== null || document.hidden) return;
    this.timer = setInterval(() => {
      for (const key of this.watchers.keys()) this.enqueue(key);
    }, STATUS_REFRESH_MS);
  }

  private stopTimer() {
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
  }

  private onVisibilityChange = () => {
    if (document.hidden) {
      this.stopTimer();
      return;
    }
    this.refreshOnReturn();
    this.startTimer();
  };

  private refreshOnReturn = () => {
    for (const key of this.watchers.keys()) {
      if (this.isStale(key, STATUS_RETURN_MS)) this.enqueue(key);
    }
  };

  private isStale(key: string, maxAge = STATUS_REFRESH_MS): boolean {
    const fetchedAt = this.fetchedAt.get(key);
    return fetchedAt === undefined || Date.now() - fetchedAt >= maxAge;
  }

  private enqueue(ref: string) {
    // Everything mounted in the same tick goes out as one request.
    if (this.queue.size === 0) queueMicrotask(() => this.flush());
    this.queue.add(ref);
  }

  private flush() {
    const refs = [...this.queue].filter(
      (ref) => isThreadRef(ref) || this.mayRequestLinear(ref)
    );
    this.queue.clear();
    for (let i = 0; i < refs.length; i += BATCH_SIZE) {
      void this.fetch(refs.slice(i, i + BATCH_SIZE));
    }
  }

  private mayRequestLinear(key: string): boolean {
    return (
      this.watchers.has(key) &&
      !this.inFlight.has(key) &&
      !document.hidden &&
      Date.now() >= this.linearPausedUntil
    );
  }

  private async fetch(refs: string[]) {
    for (const ref of refs) {
      this.inFlight.add(ref);
      if (!isThreadRef(ref)) this.fetchedAt.set(ref, Date.now());
    }
    try {
      const { items } = await api.getStatusRefs(refs);
      for (const item of items) {
        // A thread forgotten while we waited is live again or deleted, so this answer is old.
        if (isThreadRef(item.ref)) {
          if (!this.askedThreads.has(item.ref)) continue;
        } else if (item.found === 'unavailable') {
          this.pauseLinear();
          if (this.hasRecentAnswer(item.ref)) continue;
        } else {
          this.answeredAt.set(item.ref, Date.now());
        }
        this.items[item.ref] = item;
      }
    } catch {
      // why: a status is decoration, so failures stay quiet.
      for (const ref of refs) {
        if (isThreadRef(ref)) {
          this.askedThreads.delete(ref);
          this.failedThreads.set(ref, Date.now());
        } else {
          this.pauseLinear();
          if (!this.hasRecentAnswer(ref)) delete this.items[ref];
        }
      }
    } finally {
      for (const ref of refs) this.inFlight.delete(ref);
    }
  }

  private pauseLinear() {
    this.linearPausedUntil = Date.now() + STATUS_RETRY_MS;
  }

  private hasRecentAnswer(ref: string): boolean {
    const answeredAt = this.answeredAt.get(ref);
    return answeredAt !== undefined && Date.now() - answeredAt < STATUS_EXPIRY_MS;
  }
}

export const statusRefStore = new StatusRefStore();
