import { api, ApiError } from '../api';
import {
  parseLinearAssigneeScope,
  parseLinearErrorCode,
  parseLinearFilters,
  toggleLinearFilter,
  type LinearFacet,
  type LinearPaneFilters
} from '../linearPane';
import type {
  LinearAssignedErrorCode,
  LinearAssignedIssue,
  LinearAssigneeScope,
  LinearIssueRef
} from '../types';
import { store } from './app.svelte';
import { orchestratorStore } from './orchestrator.svelte';

const PREFS_KEY = 'roger.linearPane';
const STALE_MS = 60_000;

interface LinearPanePrefs {
  paneCollapsed: boolean;
  groupOverrides: Record<string, boolean>;
  filters: LinearPaneFilters;
  assignee: LinearAssigneeScope;
}

interface LinearPaneError {
  code: LinearAssignedErrorCode;
  message: string;
}

function getStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null;
  } catch {
    return null;
  }
}

function loadPrefs(): LinearPanePrefs {
  const prefs: LinearPanePrefs = {
    paneCollapsed: false,
    groupOverrides: {},
    filters: parseLinearFilters(null),
    assignee: 'me'
  };
  try {
    const raw: unknown = JSON.parse(getStorage()?.getItem(PREFS_KEY) ?? 'null');
    if (typeof raw !== 'object' || !raw) return prefs;
    if ('paneCollapsed' in raw) prefs.paneCollapsed = raw.paneCollapsed === true;
    if ('filters' in raw) prefs.filters = parseLinearFilters(raw.filters);
    if ('assignee' in raw) prefs.assignee = parseLinearAssigneeScope(raw.assignee);
    if ('groupOverrides' in raw && typeof raw.groupOverrides === 'object' && raw.groupOverrides) {
      for (const [key, value] of Object.entries(raw.groupOverrides)) {
        if (typeof value === 'boolean') prefs.groupOverrides[key] = value;
      }
    }
  } catch {
    // A corrupt preference falls back to the defaults.
  }
  return prefs;
}

class LinearPaneStore {
  private static readonly initialPrefs = loadPrefs();

  issues = $state<LinearAssignedIssue[]>([]);
  truncated = $state(false);
  loadedAt = $state(0);
  loading = $state(false);
  error = $state<LinearPaneError | null>(null);
  groupOverrides = $state<Record<string, boolean>>(LinearPaneStore.initialPrefs.groupOverrides);
  paneCollapsed = $state(LinearPaneStore.initialPrefs.paneCollapsed);
  filters = $state<LinearPaneFilters>(LinearPaneStore.initialPrefs.filters);
  assignee = $state<LinearAssigneeScope>(LinearPaneStore.initialPrefs.assignee);
  /** Narrow-window overlay; deliberately not persisted. */
  drawerOpen = $state(false);
  /** Mirrors the view's layout so the keyboard toggle acts on the right one of the two flags. */
  inline = $state(false);
  private fetchSeq = 0;
  private configVersion = 0;

  get isOpen(): boolean {
    return this.inline ? !this.paneCollapsed : this.drawerOpen;
  }

  show() {
    if (this.inline) {
      this.setCollapsed(false);
      return;
    }
    orchestratorStore.threadsDrawerOpen = false;
    this.drawerOpen = true;
  }

  close() {
    if (this.inline) {
      this.setCollapsed(true);
      return;
    }
    this.drawerOpen = false;
  }

  toggle() {
    if (this.isOpen) this.close();
    else this.show();
  }

  setGroupExpanded(key: string, expanded: boolean) {
    this.groupOverrides = { ...this.groupOverrides, [key]: expanded };
    this.persist();
  }

  toggleFilter(facet: LinearFacet, ref: LinearIssueRef) {
    this.filters = toggleLinearFilter(this.filters, facet, ref);
    this.persist();
  }

  clearFilters() {
    this.filters = parseLinearFilters(null);
    this.persist();
  }

  setAssignee(assignee: LinearAssigneeScope) {
    if (assignee === this.assignee) return;
    this.assignee = assignee;
    this.persist();
    // The other scope's list must not show under this one while it loads.
    this.clear();
    this.error = null;
    void this.refresh({ force: true });
  }

  async refresh(opts?: { force?: boolean }) {
    let force = Boolean(opts?.force);
    if (store.externalConfigVersion !== this.configVersion) {
      // A changed key may belong to someone else, so the old list must not survive.
      this.configVersion = store.externalConfigVersion;
      this.clear();
      this.error = null;
      force = true;
    }
    if (!force && (this.loading || (this.loadedAt > 0 && Date.now() - this.loadedAt < STALE_MS))) {
      return;
    }
    const seq = ++this.fetchSeq;
    this.loading = true;
    try {
      const res = await api.listAssignedLinearIssues(this.assignee);
      if (seq !== this.fetchSeq) return;
      this.issues = res.issues;
      this.truncated = res.truncated;
      this.loadedAt = Date.now();
      this.error = null;
    } catch (e: unknown) {
      if (seq !== this.fetchSeq) return;
      const code = parseLinearErrorCode(e instanceof ApiError ? e.data : null);
      if (code === 'not_configured' || code === 'auth') this.clear();
      this.error = { code, message: e instanceof Error ? e.message : 'Failed to load issues' };
    }
    this.loading = false;
  }

  private clear() {
    this.issues = [];
    this.truncated = false;
    this.loadedAt = 0;
  }

  private setCollapsed(collapsed: boolean) {
    this.paneCollapsed = collapsed;
    this.persist();
  }

  private persist() {
    const prefs: LinearPanePrefs = {
      paneCollapsed: this.paneCollapsed,
      groupOverrides: this.groupOverrides,
      filters: this.filters,
      assignee: this.assignee
    };
    try {
      getStorage()?.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch {
      // Storage full or blocked: the preference lasts for this session only.
    }
  }
}

export const linearPaneStore = new LinearPaneStore();
