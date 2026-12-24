import { api, ApiError } from '../api';
import { createPlanDraft } from '../orchestratorPlanReplies';
import {
  appendSlackNote,
  appendSlackToAnswer,
  formatSlackTranscript,
  isSlackTsAfter,
  maxSlackTs,
  mergeSlackThread,
  pickSlackPoll,
  SLACK_BACKGROUND_GAP_MS,
  SLACK_BACKGROUND_POLL_MS,
  SLACK_OPEN_POLL_MS,
  slackMessagesToAdd,
  slackPollDelay,
  slackThreadName,
  type SlackAddTarget
} from '../slackThreads';
import type { SlackThread, SlackThreadMessage } from '../types';
import { linearPaneStore } from './linearPane.svelte';
import { orchestratorStore } from './orchestrator.svelte';

const PREFS_KEY = 'roger.slackPanel';

export interface SlackConversation {
  messages: SlackThreadMessage[];
  loaded: boolean;
  error: string | null;
}

interface PollHealth {
  dueAt: number;
  failures: number;
}

function loadCollapsed(): boolean {
  try {
    const raw: unknown = JSON.parse(window.localStorage.getItem(PREFS_KEY) ?? 'null');
    return typeof raw === 'object' && raw !== null && 'paneCollapsed' in raw
      ? raw.paneCollapsed === true
      : false;
  } catch {
    // No storage, or a corrupt preference: start expanded.
    return false;
  }
}

function errorText(e: unknown, fallback: string): string {
  return e instanceof Error && e.message ? e.message : fallback;
}

function retryAfterSeconds(e: unknown): number {
  const value = e instanceof ApiError ? e.data?.retry_after : null;
  return typeof value === 'number' && value > 0 ? value : 0;
}

function canReachSlack(): boolean {
  return document.visibilityState !== 'hidden' && navigator.onLine !== false;
}

class SlackThreadsStore {
  threads = $state<SlackThread[]>([]);
  loaded = $state(false);
  loading = $state(false);
  listError = $state<string | null>(null);
  openId = $state<string | null>(null);
  /** `last_read_ts` as it was when the open conversation came on screen. */
  dividerTs = $state<string | null>(null);
  conversations = $state<Record<string, SlackConversation>>({});
  drafts = $state<Record<string, string>>({});
  sending = $state<Record<string, boolean>>({});
  sendErrors = $state<Record<string, string>>({});
  ticked = $state<Record<string, string[]>>({});
  added = $state<Record<string, string>>({});
  adding = $state<Record<string, boolean>>({});
  addErrors = $state<Record<string, string>>({});
  watching = $state(false);
  watchError = $state<string | null>(null);
  stopError = $state<string | null>(null);
  online = $state(true);
  paneCollapsed = $state(loadCollapsed());
  /** Narrow-window overlay; deliberately not persisted. */
  drawerOpen = $state(false);
  /** Mirrors the view's layout so open and close act on the right one of the two flags. */
  inline = $state(false);
  /** Keeps the inline panel as a pill when there was nothing to show, until the user opens it. */
  private held = $state(true);

  private configured = false;
  private configVersion = 0;
  private started = false;
  private onScreen = false;
  /** Bumped when the data is dropped, so late responses are ignored. */
  private epoch = 0;
  private health = new Map<string, PollHealth>();
  private inFlight = new Set<string>();
  private reading = new Set<string>();
  private revisions = new Map<string, number>();
  private arrivedDuringLoad = new Set<string>();
  private openTimer: ReturnType<typeof setTimeout> | null = null;
  private backgroundTimer: ReturnType<typeof setTimeout> | null = null;
  private backgroundBusy = false;
  private lastBackgroundAt = 0;
  private pausedUntil = 0;

  get wantsInlinePanel(): boolean {
    return !this.paneCollapsed && !this.held;
  }

  get isOpen(): boolean {
    return this.inline ? this.wantsInlinePanel : this.drawerOpen;
  }

  show() {
    this.held = false;
    if (this.inline) {
      this.setCollapsed(false);
      return;
    }
    orchestratorStore.threadsDrawerOpen = false;
    linearPaneStore.drawerOpen = false;
    this.drawerOpen = true;
  }

  close() {
    if (this.inline) {
      this.setCollapsed(true);
      return;
    }
    this.drawerOpen = false;
  }

  /** Drops everything when the Slack key changes: the old data may belong to someone else. */
  configure(configured: boolean, configVersion: number) {
    if (configVersion !== this.configVersion || (!configured && this.configured)) this.reset();
    this.configVersion = configVersion;
    this.configured = configured;
    if (configured && !this.loaded && !this.loading) void this.load();
  }

  /** Listeners and timers live only while the panel's view is mounted. */
  start(): () => void {
    const onVisibility = () => this.wake();
    const onOnline = () => {
      this.online = true;
      this.wake();
    };
    const onOffline = () => {
      this.online = false;
      this.schedule();
    };
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('online', onOnline);
    window.addEventListener('offline', onOffline);
    this.started = true;
    this.online = navigator.onLine !== false;
    if (this.loaded) this.wake();
    else this.schedule();
    return () => {
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('online', onOnline);
      window.removeEventListener('offline', onOffline);
      this.started = false;
      this.onScreen = false;
      this.drawerOpen = false;
      this.clearTimers();
    };
  }

  resyncAfterReconnect() {
    this.wake();
  }

  async load() {
    if (!this.configured || this.loading) return;
    const epoch = this.epoch;
    this.loading = true;
    this.arrivedDuringLoad.clear();
    try {
      const res = await api.listSlackThreads();
      if (epoch !== this.epoch) return;
      const current = new Map(this.threads.map((t) => [t.id, t]));
      const listed = new Set(res.threads.map((t) => t.id));
      for (const id of current.keys()) {
        if (!listed.has(id) && !this.arrivedDuringLoad.has(id) && id !== this.openId) this.drop(id);
      }
      this.threads = [
        ...res.threads.map((t) => {
          const known = current.get(t.id);
          return known ? mergeSlackThread(known, t) : t;
        }),
        ...this.threads.filter((t) => !listed.has(t.id))
      ];
      if (!this.loaded && this.threads.length > 0) this.held = false;
      this.loaded = true;
      this.listError = null;
    } catch (e: unknown) {
      if (epoch !== this.epoch) return;
      this.listError = errorText(e, 'Couldn’t load Slack threads');
    }
    this.loading = false;
    this.schedule();
  }

  /** A message Roger sent created or relinked a conversation. */
  receive(thread: SlackThread) {
    if (this.loading) this.arrivedDuringLoad.add(thread.id);
    this.upsert(thread);
    this.dueNow(thread.id);
    this.schedule();
  }

  open(id: string) {
    const thread = this.find(id);
    if (!thread) return;
    this.openId = id;
    this.dividerTs = thread.last_read_ts;
    this.stopError = null;
    this.dueNow(id);
    void this.markRead(id);
    this.schedule();
  }

  back() {
    if (this.openId) this.dueLater(this.openId);
    this.openId = null;
    this.stopError = null;
    this.schedule();
  }

  /** Whether the panel is actually visible, which decides fast polling and marking read. */
  setOnScreen(onScreen: boolean) {
    if (onScreen === this.onScreen) return;
    this.onScreen = onScreen;
    const id = this.openId;
    if (id && onScreen) {
      const thread = this.find(id);
      if (thread && thread.unread_count > 0) this.dividerTs = thread.last_read_ts;
      this.dueNow(id);
      void this.markRead(id);
    } else if (id) {
      this.dueLater(id);
    }
    this.schedule();
  }

  retry(id: string) {
    this.pausedUntil = 0;
    this.dueNow(id);
    const conversation = this.conversations[id];
    if (conversation) conversation.error = null;
    this.schedule();
  }

  async send(id: string): Promise<boolean> {
    const text = this.drafts[id]?.trim();
    if (!text || this.sending[id]) return false;
    const epoch = this.epoch;
    this.sending[id] = true;
    delete this.sendErrors[id];
    this.bumpRevision(id);
    this.schedule();
    try {
      const res = await api.sendSlackThreadMessage(id, text);
      if (epoch !== this.epoch) return false;
      const conversation = this.conversations[id];
      if (conversation) {
        conversation.messages = [
          ...conversation.messages.filter((m) => m.ts !== res.message.ts),
          res.message
        ];
      }
      this.update(res.thread);
      this.bumpRevision(id);
      delete this.drafts[id];
      return true;
    } catch (e: unknown) {
      if (epoch === this.epoch) this.sendErrors[id] = errorText(e, 'Couldn’t send your reply');
      return false;
    } finally {
      if (epoch === this.epoch) {
        delete this.sending[id];
        this.schedule();
      }
    }
  }

  async watch(url: string): Promise<boolean> {
    const link = url.trim();
    if (!link || this.watching) return false;
    const epoch = this.epoch;
    this.watching = true;
    this.watchError = null;
    try {
      const { thread } = await api.watchSlackThread(link);
      if (epoch !== this.epoch) return false;
      if (this.loading) this.arrivedDuringLoad.add(thread.id);
      this.upsert(thread);
      this.held = false;
      this.open(thread.id);
      return true;
    } catch (e: unknown) {
      if (epoch === this.epoch) this.watchError = errorText(e, 'Couldn’t watch that link');
      return false;
    } finally {
      if (epoch === this.epoch) this.watching = false;
    }
  }

  async stopWatching(id: string) {
    const epoch = this.epoch;
    this.stopError = null;
    try {
      await api.stopWatchingSlackThread(id);
      if (epoch !== this.epoch) return;
      this.drop(id);
      this.schedule();
    } catch (e: unknown) {
      if (epoch === this.epoch) this.stopError = errorText(e, 'Couldn’t stop watching');
    }
  }

  toggleTick(id: string, ts: string) {
    const ticked = this.ticked[id] ?? [];
    this.ticked[id] = ticked.includes(ts) ? ticked.filter((t) => t !== ts) : [...ticked, ts];
  }

  async add(id: string, target: SlackAddTarget) {
    const thread = this.find(id);
    if (!thread || this.adding[id] || !('done' in target)) return;
    const messages = slackMessagesToAdd(
      this.conversations[id]?.messages ?? [],
      thread.last_added_ts,
      this.ticked[id]
    );
    const newest = messages.at(-1)?.ts;
    if (!newest) return;
    const epoch = this.epoch;
    this.adding[id] = true;
    delete this.addErrors[id];
    try {
      await this.deliver(thread, target, formatSlackTranscript(thread, messages));
    } catch (e: unknown) {
      if (epoch === this.epoch) {
        this.addErrors[id] = errorText(e, 'Couldn’t add these messages');
        delete this.adding[id];
      }
      return;
    }
    if (epoch !== this.epoch) return;
    this.added[id] = target.done;
    delete this.ticked[id];
    // Marked here first, so a failed save cannot offer the same messages twice.
    const current = this.find(id);
    if (current) {
      this.update({ ...current, last_added_ts: maxSlackTs(current.last_added_ts, newest) });
    }
    try {
      const res = await api.markSlackThreadAdded(id, newest);
      if (epoch === this.epoch) this.update(res.thread);
    } catch (e: unknown) {
      if (epoch === this.epoch) {
        this.addErrors[id] = errorText(e, 'Added, but couldn’t save that it was');
      }
    }
    if (epoch === this.epoch) delete this.adding[id];
  }

  private async deliver(thread: SlackThread, target: SlackAddTarget, content: string) {
    switch (target.kind) {
      case 'plan_reply':
        await orchestratorStore.addTitledPlanReply(
          target.decision.id,
          `From Slack: ${slackThreadName(thread)}`,
          content
        );
        return;
      case 'question_note': {
        const { decision, questionId } = target;
        const draft = orchestratorStore.planDrafts[decision.id] ?? createPlanDraft(decision);
        orchestratorStore.updatePlanDraft(decision, {
          answers: appendSlackToAnswer(decision, draft.answers, questionId, content)
        });
        return;
      }
      case 'decision_note': {
        const note = orchestratorStore.planDrafts[target.decision.id]?.note ?? '';
        orchestratorStore.updatePlanDraft(target.decision, {
          note: appendSlackNote(note, content)
        });
        return;
      }
      case 'followup':
        await orchestratorStore.sendTaskFollowup(target.taskId, content);
    }
  }

  private find(id: string): SlackThread | undefined {
    return this.threads.find((t) => t.id === id);
  }

  /** Applies a response to a conversation that is still watched. */
  private update(thread: SlackThread) {
    this.threads = this.threads.map((t) => (t.id === thread.id ? mergeSlackThread(t, thread) : t));
  }

  private upsert(thread: SlackThread) {
    if (this.find(thread.id)) this.update(thread);
    else this.threads = [thread, ...this.threads];
  }

  private drop(id: string) {
    this.threads = this.threads.filter((t) => t.id !== id);
    for (const record of [
      this.conversations,
      this.drafts,
      this.sendErrors,
      this.ticked,
      this.added,
      this.addErrors
    ]) {
      delete record[id];
    }
    this.health.delete(id);
    if (this.openId === id) this.openId = null;
  }

  private reset() {
    this.epoch += 1;
    this.clearTimers();
    this.threads = [];
    this.loaded = false;
    this.loading = false;
    this.listError = null;
    this.openId = null;
    this.dividerTs = null;
    this.conversations = {};
    this.drafts = {};
    this.sending = {};
    this.sendErrors = {};
    this.ticked = {};
    this.added = {};
    this.adding = {};
    this.addErrors = {};
    this.watching = false;
    this.watchError = null;
    this.stopError = null;
    this.drawerOpen = false;
    this.held = true;
    this.health.clear();
    this.inFlight.clear();
    this.reading.clear();
    this.revisions.clear();
    this.backgroundBusy = false;
    this.pausedUntil = 0;
  }

  /** The conversation that is on screen, and so polled quickly. */
  private visibleId(): string | null {
    return this.onScreen && this.openId && this.find(this.openId) ? this.openId : null;
  }

  private dueAt(id: string): number {
    return this.health.get(id)?.dueAt ?? 0;
  }

  private dueNow(id: string) {
    this.health.set(id, { failures: this.health.get(id)?.failures ?? 0, dueAt: Date.now() });
  }

  private dueLater(id: string) {
    const failures = this.health.get(id)?.failures ?? 0;
    this.health.set(id, {
      failures,
      dueAt: Date.now() + slackPollDelay(SLACK_BACKGROUND_POLL_MS, failures)
    });
  }

  private succeeded(id: string) {
    const base = id === this.visibleId() ? SLACK_OPEN_POLL_MS : SLACK_BACKGROUND_POLL_MS;
    this.health.set(id, { failures: 0, dueAt: Date.now() + base });
  }

  private failed(id: string, e: unknown) {
    if (e instanceof ApiError && e.status === 404) {
      this.drop(id);
      return;
    }
    const base = id === this.visibleId() ? SLACK_OPEN_POLL_MS : SLACK_BACKGROUND_POLL_MS;
    const failures = (this.health.get(id)?.failures ?? 0) + 1;
    const retryAfter = retryAfterSeconds(e);
    this.health.set(id, {
      failures,
      dueAt: Date.now() + slackPollDelay(base, failures, retryAfter)
    });
    // Slack limits the whole workspace, so every conversation waits.
    if (retryAfter) this.pausedUntil = Math.max(this.pausedUntil, Date.now() + retryAfter * 1000);
  }

  private bumpRevision(id: string) {
    this.revisions.set(id, (this.revisions.get(id) ?? 0) + 1);
  }

  private wake() {
    if (this.started && this.configured && canReachSlack()) {
      for (const thread of this.threads) this.dueNow(thread.id);
      // Database only; picks up anything whose event was missed while away.
      void this.load();
    }
    this.schedule();
  }

  private clearTimers() {
    if (this.openTimer) clearTimeout(this.openTimer);
    if (this.backgroundTimer) clearTimeout(this.backgroundTimer);
    this.openTimer = null;
    this.backgroundTimer = null;
  }

  private schedule() {
    this.clearTimers();
    if (!this.started || !this.configured || !canReachSlack()) return;
    const now = Date.now();
    const visible = this.visibleId();
    const idle = (id: string) => !this.inFlight.has(id) && !this.sending[id];

    if (visible && idle(visible)) {
      const delay = Math.max(0, this.dueAt(visible) - now, this.pausedUntil - now);
      this.openTimer = setTimeout(() => void this.fetchMessages(visible), delay);
    }

    if (this.backgroundBusy) return;
    const next = pickSlackPoll(
      this.threads.map((t) => t.id).filter((id) => id !== visible && idle(id)),
      (id) => this.dueAt(id),
      now,
      Math.max(this.pausedUntil, this.lastBackgroundAt + SLACK_BACKGROUND_GAP_MS)
    );
    if (next) this.backgroundTimer = setTimeout(() => void this.check(next.id), next.delay);
  }

  private async fetchMessages(id: string) {
    if (this.inFlight.has(id) || !canReachSlack()) return;
    const epoch = this.epoch;
    const revision = this.revisions.get(id);
    this.inFlight.add(id);
    this.conversations[id] ??= { messages: [], loaded: false, error: null };
    try {
      const res = await api.getSlackThreadMessages(id);
      const conversation = this.conversations[id];
      if (epoch !== this.epoch || !conversation) return;
      this.succeeded(id);
      if (revision === this.revisions.get(id)) {
        conversation.messages = res.messages;
        conversation.loaded = true;
        conversation.error = null;
        this.update(res.thread);
      } else {
        // A reply was sent meanwhile, so this list may be missing it.
        this.dueNow(id);
      }
    } catch (e: unknown) {
      if (epoch !== this.epoch) return;
      const conversation = this.conversations[id];
      if (conversation) conversation.error = errorText(e, 'Couldn’t load messages');
      this.failed(id, e);
    } finally {
      if (epoch === this.epoch) {
        this.inFlight.delete(id);
        void this.markRead(id);
        this.schedule();
      }
    }
  }

  private async check(id: string) {
    if (this.inFlight.has(id) || this.backgroundBusy || !canReachSlack()) return;
    const epoch = this.epoch;
    this.inFlight.add(id);
    this.backgroundBusy = true;
    this.lastBackgroundAt = Date.now();
    try {
      const res = await api.refreshSlackThread(id);
      if (epoch !== this.epoch) return;
      this.succeeded(id);
      this.update(res.thread);
    } catch (e: unknown) {
      // Silent: the row keeps what it had and is tried again later.
      if (epoch === this.epoch) this.failed(id, e);
    } finally {
      if (epoch === this.epoch) {
        this.inFlight.delete(id);
        this.backgroundBusy = false;
        // Opened while this check ran: its messages are still to be fetched.
        if (id === this.visibleId()) this.dueNow(id);
        this.schedule();
      }
    }
  }

  private async markRead(id: string) {
    if (id !== this.visibleId() || document.visibilityState === 'hidden') return;
    const newest = this.conversations[id]?.messages.at(-1)?.ts;
    const thread = this.find(id);
    if (!newest || !thread || !isSlackTsAfter(newest, thread.last_read_ts)) return;
    if (this.reading.has(id)) return;
    const epoch = this.epoch;
    this.reading.add(id);
    try {
      const res = await api.markSlackThreadRead(id, newest);
      if (epoch === this.epoch) this.update(res.thread);
    } catch {
      // The next poll finds it still unread and marks it again.
    } finally {
      if (epoch === this.epoch) this.reading.delete(id);
    }
  }

  private setCollapsed(collapsed: boolean) {
    this.paneCollapsed = collapsed;
    try {
      window.localStorage.setItem(PREFS_KEY, JSON.stringify({ paneCollapsed: collapsed }));
    } catch {
      // Storage full or blocked: the preference lasts for this session only.
    }
  }
}

export const slackThreadsStore = new SlackThreadsStore();
