import { api } from '../api';
import { isThreadRef } from '../markdownInline';
import type { StatusRefItem } from '../types';

export const STATUS_REFRESH_MS = 60_000;
const BATCH_SIZE = 50;

/**
 * Status answers from the backend. Linear issues are polled while something shows them; threads are
 * live in the orchestrator store, so only ones it lacks are looked up here, once.
 */
class StatusRefStore {
  items = $state<Record<string, StatusRefItem>>({});

  private watchers = new Map<string, number>();
  private fetchedAt = new Map<string, number>();
  private askedThreads = new Set<string>();
  private failedThreads = new Map<string, number>();
  private inFlight = new Set<string>();
  private queue = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;

  lookupThread(id: string) {
    const failedAt = this.failedThreads.get(id);
    if (this.askedThreads.has(id)) return;
    if (failedAt !== undefined && Date.now() - failedAt < STATUS_REFRESH_MS) return;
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
    for (const key of this.watchers.keys()) {
      if (this.isStale(key)) this.enqueue(key);
    }
    this.startTimer();
  };

  private isStale(key: string): boolean {
    const fetchedAt = this.fetchedAt.get(key);
    return fetchedAt === undefined || Date.now() - fetchedAt >= STATUS_REFRESH_MS;
  }

  private enqueue(ref: string) {
    // Everything mounted in the same tick goes out as one request.
    if (this.queue.size === 0) queueMicrotask(() => this.flush());
    this.queue.add(ref);
  }

  private flush() {
    const refs = [...this.queue].filter(
      (ref) =>
        isThreadRef(ref) || (this.watchers.has(ref) && !this.inFlight.has(ref) && !document.hidden)
    );
    this.queue.clear();
    for (let i = 0; i < refs.length; i += BATCH_SIZE) {
      void this.fetch(refs.slice(i, i + BATCH_SIZE));
    }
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
        if (isThreadRef(item.ref) && !this.askedThreads.has(item.ref)) continue;
        this.items[item.ref] = item;
      }
    } catch {
      // A status is decoration: keep the last answer and stay quiet. Linear retries on the next
      // refresh, a thread when something next shows it.
      for (const ref of refs.filter(isThreadRef)) {
        this.askedThreads.delete(ref);
        this.failedThreads.set(ref, Date.now());
      }
    } finally {
      for (const ref of refs) this.inFlight.delete(ref);
    }
  }
}

export const statusRefStore = new StatusRefStore();
