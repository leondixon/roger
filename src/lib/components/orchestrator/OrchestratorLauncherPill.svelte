<script lang="ts">
  import { tick, untrack } from 'svelte';
  import {
    Folder,
    MessageSquare,
    Paperclip,
    Pencil,
    Plus,
    Repeat,
    Server,
    Square,
    Zap
  } from 'lucide-svelte';
  import { api } from '../../api';
  import { deriveLiveStatusLabel } from '../../chatStreams';
  import {
    createLargePasteFile,
    extractClipboardFiles,
    LARGE_PASTE_CHARS
  } from '../../clipboardPaste';
  import { registerEscapeLayer } from '../../escapeStack';
  import { trackFileDrag } from '../../fileDrag';
  import {
    applyLinearMentionSelection,
    buildLinearContextItem,
    buildPendingLinearContextItem,
    filterLinearIssues,
    issueCode,
    matchAtTrigger,
    mergeAndRankLinearIssues,
    replaceLinearIssueUrlsInText,
    tokenizeComposerRichText
  } from '../../linearMentions';
  import { isMcpSecretMessage } from '../../mcpSetup';
  import { type CrewThreadIdentity } from '../../orchestratorCrew';
  import {
    addOrchestratorFiles,
    pickOrchestratorFiles,
    retryOrchestratorAttachment
  } from '../../orchestratorAttachments';
  import { listenOutsideClick } from '../../outsideClick';
  import { LAUNCHER_DRAFT_KEY } from '../../composerAttachments';
  import { deleteInlineQuoteOnBackspace, insertInlineQuote } from '../../inlineQuote';
  import {
    applySlashSkillSelection,
    filterSlashSkills,
    matchSlashTrigger
  } from '../../slashSkills';
  import { buildThreadContextItem, firstEchoLine } from '../../threadContext';
  import { store } from '../../stores/app.svelte';
  import {
    STANDALONE_CHAT_CARD_KEY,
    orchestratorStore
  } from '../../stores/orchestrator.svelte';
  import type { Attachment, LinearIssue, OrchLoopConfig, OrchTask, SkillInfo } from '../../types';
  import ContextAttachmentStrip from '../composer/ContextAttachmentStrip.svelte';
  import LinearMentionMenu from '../composer/LinearMentionMenu.svelte';
  import SendButton from '../composer/SendButton.svelte';
  import SlashCommandMenu from '../composer/SlashCommandMenu.svelte';
  import ToastStack from '../shell/ToastStack.svelte';
  import WorkspaceTrustBanner from '../WorkspaceTrustBanner.svelte';
  import { Banner, IconButton, Spinner } from '../ui';
  import { isMac } from '../shell/platform';
  import { stripStatusRefs } from '../../markdownInline';
  import LoopConfigPopover from './LoopConfigPopover.svelte';

  let {
    showToasts = false,
    height = $bindable(0),
    onOpenThread
  }: {
    /** Render Orchestrator toasts anchored directly above the launcher pill. */
    showToasts?: boolean;
    /** Measured, so panels above the launcher can clear it. */
    height?: number;
    /** Open a thread in the Thread Inspector when its attached chip is clicked. */
    onOpenThread?: (taskId: string) => void;
  } = $props();

  const MAX_TEXTAREA_HEIGHT = 180;
  const EMPTY_LINEAR_MAP = new Map<string, never>();

  let draft = $state('');
  let autonomous = $state(false);
  let loopConfig = $state<OrchLoopConfig | null>(null);
  let loopPopoverOpen = $state(false);
  let submitting = $state(false);
  let secretBlocked = $state(false);
  let picking = $state(false);
  let dragOver = $state(false);
  let repoMenuOpen = $state(false);
  let nodeMenuOpen = $state(false);
  let pillEl = $state<HTMLFormElement | null>(null);
  let pillWidth = $state(0);
  let inputEl = $state<HTMLTextAreaElement | null>(null);
  let highlightBackdropEl = $state<HTMLDivElement | null>(null);
  let composerSelection = $state<{ start: number; end: number } | null>(null);
  let fileInputEl = $state<HTMLInputElement | null>(null);
  let repoPopoverEl = $state<HTMLDivElement | null>(null);
  let repoChipEl = $state<HTMLButtonElement | null>(null);
  let nodePopoverEl = $state<HTMLDivElement | null>(null);
  let nodeChipEl = $state<HTMLButtonElement | null>(null);
  let loopPopoverWrapEl = $state<HTMLDivElement | null>(null);
  let loopChipEl = $state<HTMLButtonElement | null>(null);
  let loopPopoverRef = $state<ReturnType<typeof LoopConfigPopover> | undefined>();

  const loopActive = $derived(Boolean(loopConfig && loopConfig.mode !== 'off'));
  const openStandaloneCount = $derived(orchestratorStore.openStandaloneChats.length);
  const isStandaloneChatActive = $derived(
    orchestratorStore.standaloneChatOpen &&
      orchestratorStore.activeCardKey === STANDALONE_CHAT_CARD_KEY
  );

  let slashCursorPos = $state(0);
  let slashSelectedIndex = $state(0);
  let slashDismissedKey = $state<string | null>(null);
  let wasSlashMenuOpen = false;
  let atSelectedIndex = $state(0);
  let atDismissedKey = $state<string | null>(null);
  let wasAtMenuOpen = false;
  let linearSearchQuery = $state('');
  let linearSearchIssues = $state<LinearIssue[]>([]);
  let linearSearchPool = $state<LinearIssue[]>([]);
  let linearSearchPending = $state(false);
  let linearSearchLoading = $state(false);
  let linearSearchError = $state<string | null>(null);
  let linearSearchSeq = 0;
  let wasStreaming = false;

  const LINEAR_SEARCH_DEBOUNCE_MS = 220;
  const uid = $props.id();
  const slashListboxId = `orch-slash-listbox-${uid}`;
  const slashOptionId = (idx: number) => `orch-slash-opt-${uid}-${idx}`;
  const slashMenuKey = `orch-slash-${uid}`;
  const atListboxId = `orch-linear-mentions-listbox-${uid}`;
  const atOptionId = (idx: number) => `orch-linear-mention-opt-${uid}-${idx}`;
  const atMenuKey = `orch-linear-mentions-${uid}`;
  const attachShortcutLabel = isMac ? '⌘U' : 'Ctrl+U';
  const attachKeyShortcuts = isMac ? 'Meta+U' : 'Control+U';

  const orchChatId = $derived(orchestratorStore.chat?.id ?? null);
  const stream = $derived(orchChatId ? store.getChatStream(orchChatId) : null);
  const isDispatching = $derived(Boolean(stream));

  const pendingItems = $derived(store.getPendingAttachments(LAUNCHER_DRAFT_KEY));
  const uploading = $derived(pendingItems.some((item) => item.uploading));
  const readyAttachments = $derived(
    pendingItems
      .map((item) => item.attachment)
      .filter((a): a is Attachment => a !== null)
  );
  const contextItems = $derived(store.getPendingContextItems(LAUNCHER_DRAFT_KEY));
  const draftSegments = $derived(tokenizeComposerRichText(draft, [], EMPTY_LINEAR_MAP));
  const hasQuoteHighlights = $derived(draftSegments.some((seg) => Boolean(seg.quote)));
  const hasTray = $derived(pendingItems.length > 0 || contextItems.length > 0);
  const hasContent = $derived(
    draft.trim().length > 0 || readyAttachments.length > 0 || contextItems.length > 0
  );
  const canSend = $derived(hasContent && !submitting && !uploading);
  // Drops the notice once the key has been taken out of the draft.
  const showSecretNotice = $derived(secretBlocked && isMcpSecretMessage(draft));

  const linearConfigured = $derived(
    Boolean(!store.externalStatus || store.externalStatus.linear.configured)
  );

  const slashMatch = $derived(matchSlashTrigger(draft, slashCursorPos));
  const slashMatchKey = $derived(slashMatch ? `${slashMatch.start}:${slashMatch.query}` : null);
  const slashMenuOpen = $derived(slashMatch !== null && slashMatchKey !== slashDismissedKey);
  const filteredSlashSkills = $derived(
    slashMatch ? filterSlashSkills(store.skills, slashMatch.query) : []
  );
  const activeSlashSkill = $derived(
    filteredSlashSkills[slashSelectedIndex] ?? filteredSlashSkills[0] ?? null
  );

  const atMatch = $derived(matchAtTrigger(draft, slashCursorPos));
  const atMatchKey = $derived(atMatch ? `${atMatch.start}:${atMatch.query}` : null);
  const atMenuOpen = $derived(!slashMenuOpen && atMatch !== null && atMatchKey !== atDismissedKey);
  const linearNeedsSetup = $derived(
    Boolean(
      (store.externalStatus && !store.externalStatus.linear.configured) ||
        (store.linearIssuesError && /not configured|LINEAR_API_KEY/i.test(store.linearIssuesError)) ||
        (linearSearchError && /not configured|LINEAR_API_KEY/i.test(linearSearchError))
    )
  );
  const atQueryTrimmed = $derived(atMatch?.query.trim() ?? '');
  const filteredLinearIssues = $derived.by(() => {
    if (!atMatch) return [];
    if (!atQueryTrimmed) return store.linearIssues;
    if (linearSearchQuery === atQueryTrimmed.toLowerCase()) {
      return mergeAndRankLinearIssues(store.linearIssues, linearSearchIssues, atQueryTrimmed);
    }
    if (linearSearchPool.length > 0) {
      return filterLinearIssues([...linearSearchPool, ...store.linearIssues], atQueryTrimmed);
    }
    return filterLinearIssues(store.linearIssues, atQueryTrimmed);
  });
  const linearMentionLoading = $derived(
    store.linearIssuesLoading ||
      (atMenuOpen &&
        !linearNeedsSetup &&
        !store.linearIssuesError &&
        store.linearIssuesLoadedAt === 0 &&
        store.linearIssues.length === 0)
  );
  const linearMentionSearching = $derived(
    Boolean(atQueryTrimmed && (linearSearchPending || linearSearchLoading))
  );
  const linearMentionError = $derived(
    atQueryTrimmed ? (linearSearchError ?? store.linearIssuesError) : store.linearIssuesError
  );
  const activeLinearIssue = $derived(
    filteredLinearIssues[atSelectedIndex] ?? filteredLinearIssues[0] ?? null
  );

  $effect(() => {
    if (slashMenuOpen && !wasSlashMenuOpen && store.skills.length === 0 && !store.skillsLoading) {
      void store.refreshSkills();
    }
    wasSlashMenuOpen = slashMenuOpen;
  });

  $effect(() => {
    void slashMatch?.query;
    slashSelectedIndex = 0;
  });

  $effect(() => {
    if (slashSelectedIndex >= filteredSlashSkills.length && filteredSlashSkills.length > 0) {
      slashSelectedIndex = filteredSlashSkills.length - 1;
    }
  });

  let lastLinearConfigVersion = untrack(() => store.externalConfigVersion);
  $effect(() => {
    const configVersion = store.externalConfigVersion;
    const configChanged = configVersion !== lastLinearConfigVersion;
    lastLinearConfigVersion = configVersion;
    if (atMenuOpen && (!wasAtMenuOpen || configChanged)) {
      void store.refreshLinearIssues();
    }
    wasAtMenuOpen = atMenuOpen;
  });

  $effect(() => {
    void store.externalConfigVersion;
    const active = atMenuOpen && !linearNeedsSetup;
    const query = atQueryTrimmed;
    const key = query.toLowerCase();

    if (!active || !key) {
      linearSearchSeq += 1;
      linearSearchPending = false;
      linearSearchLoading = false;
      linearSearchError = null;
      linearSearchQuery = '';
      linearSearchIssues = [];
      if (!active) {
        linearSearchPool = [];
      }
      return;
    }

    const cached = store.getCachedLinearSearch(key);
    if (cached) {
      linearSearchSeq += 1;
      linearSearchPending = false;
      linearSearchLoading = false;
      linearSearchError = null;
      linearSearchQuery = key;
      linearSearchIssues = cached;
      linearSearchPool = cached;
      return;
    }

    const seq = ++linearSearchSeq;
    linearSearchPending = true;
    linearSearchLoading = false;
    linearSearchError = null;

    const timer = setTimeout(() => {
      if (seq !== linearSearchSeq) return;
      linearSearchPending = false;
      linearSearchLoading = true;
      void store.searchLinearIssues(query).then((res) => {
        if (seq !== linearSearchSeq) return;
        linearSearchLoading = false;
        linearSearchError = res.error;
        if (!res.error) {
          linearSearchQuery = key;
          linearSearchIssues = res.issues;
          linearSearchPool = res.issues;
        }
      });
    }, LINEAR_SEARCH_DEBOUNCE_MS);

    return () => {
      clearTimeout(timer);
    };
  });

  $effect(() => {
    void atMatch?.query;
    atSelectedIndex = 0;
  });

  $effect(() => {
    if (atSelectedIndex >= filteredLinearIssues.length && filteredLinearIssues.length > 0) {
      atSelectedIndex = filteredLinearIssues.length - 1;
    }
  });

  $effect(() => {
    if (!repoMenuOpen) return;
    const offEsc = untrack(() =>
      registerEscapeLayer(`orch-repo-menu-${uid}`, () => {
        repoMenuOpen = false;
        repoChipEl?.focus();
      })
    );
    void tick().then(() =>
      repoPopoverEl?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus()
    );
    const offOut = listenOutsideClick(
      () => [repoPopoverEl, repoChipEl],
      () => {
        repoMenuOpen = false;
      }
    );
    return () => {
      offEsc();
      offOut();
    };
  });

  $effect(() => {
    if (!nodeMenuOpen) return;
    const offEsc = untrack(() =>
      registerEscapeLayer(`orch-node-menu-${uid}`, () => {
        nodeMenuOpen = false;
        nodeChipEl?.focus();
      })
    );
    void tick().then(() =>
      nodePopoverEl?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus()
    );
    const offOut = listenOutsideClick(
      () => [nodePopoverEl, nodeChipEl],
      () => {
        nodeMenuOpen = false;
      }
    );
    return () => {
      offEsc();
      offOut();
    };
  });

  $effect(() => {
    if (!loopPopoverOpen) return;
    const offOut = listenOutsideClick(
      () => [loopPopoverWrapEl, loopChipEl],
      () => {
        loopPopoverOpen = false;
      }
    );
    return () => {
      offOut();
    };
  });

  function handleLoopConfigChange(next: OrchLoopConfig | null) {
    const wasOff = !loopConfig || loopConfig.mode === 'off';
    const isNowOn = Boolean(next && next.mode !== 'off');
    loopConfig = isNowOn ? next : null;
    if (wasOff && isNowOn) {
      autonomous = true;
    }
  }

  const selectedProject = $derived(
    store.projects.find((p) => p.id === store.launcherProjectId) ?? null
  );
  const selectedProjectId = $derived(selectedProject?.id ?? null);
  const selectedNodeId = $derived(store.launcherNodeId);
  const selectedWorker = $derived(
    selectedNodeId && selectedNodeId !== 'local'
      ? (store.workers.find((w) => w.id === selectedNodeId) ?? null)
      : null
  );
  const selectedNodeLabel = $derived(
    selectedNodeId === 'local'
      ? 'This Mac'
      : selectedWorker
        ? selectedWorker.name
        : 'Auto'
  );

  const orchMessages = $derived(orchChatId ? store.getChatMessages(orchChatId) : []);

  const latestAssistantEcho = $derived.by((): string | null => {
    for (let i = orchMessages.length - 1; i >= 0; i--) {
      const m = orchMessages[i];
      if (m.role === 'assistant' && !m.hidden && m.content.trim()) return firstEchoLine(m.content);
    }
    return null;
  });

  const statusEcho = $derived.by((): { live: boolean; text: string } | null => {
    if (stream) {
      const label = deriveLiveStatusLabel(stream);
      return { live: true, text: label || 'Roger is working…' };
    }
    if (orchestratorStore.lastLaunchEcho) {
      // The store builds some echoes from titles as they arrive on events.
      return { live: false, text: stripStatusRefs(orchestratorStore.lastLaunchEcho) };
    }
    if (latestAssistantEcho) {
      return { live: false, text: latestAssistantEcho };
    }
    return null;
  });

  // Clear transient "Dispatching:" / "Checking:" / "Replying:" echo when a turn finishes without spawning a task.
  $effect(() => {
    const active = Boolean(stream);
    if (wasStreaming && !active) {
      const echo = orchestratorStore.lastLaunchEcho;
      if (
        echo &&
        (echo.startsWith('Dispatching:') ||
          echo.startsWith('Checking:') ||
          echo.startsWith('Replying:'))
      ) {
        orchestratorStore.lastLaunchEcho = null;
      }
    }
    wasStreaming = active;
  });

  function handleOpenThread(taskId: string) {
    if (onOpenThread) {
      onOpenThread(taskId);
    } else {
      orchestratorStore.openTaskInspector(taskId, 'activity');
    }
  }

  $effect(() => {
    if (!hasQuoteHighlights || !highlightBackdropEl || !inputEl) return;
    void draft;
    syncHighlightScroll();
    const raf = requestAnimationFrame(syncHighlightScroll);
    return () => cancelAnimationFrame(raf);
  });

  $effect(() => {
    const el = inputEl;
    if (!el || typeof ResizeObserver === 'undefined') return;
    let lastWidth = el.clientWidth;
    const ro = new ResizeObserver(() => {
      const width = el.clientWidth;
      if (width === lastWidth) return;
      lastWidth = width;
      autoResize();
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  function syncHighlightScroll() {
    if (!inputEl || !highlightBackdropEl) return;
    const scrollbarWidth = Math.max(0, inputEl.offsetWidth - inputEl.clientWidth);
    highlightBackdropEl.style.right = `${scrollbarWidth}px`;
    highlightBackdropEl.scrollTop = inputEl.scrollTop;
    highlightBackdropEl.scrollLeft = inputEl.scrollLeft;
  }

  function autoResize() {
    if (!inputEl) return;
    if (draft.length === 0) {
      inputEl.style.height = '';
      syncHighlightScroll();
      return;
    }
    if (inputEl.clientWidth === 0) return;
    const prevScrollTop = inputEl.scrollTop;
    inputEl.style.height = 'auto';
    inputEl.style.height = `${Math.min(inputEl.scrollHeight, MAX_TEXTAREA_HEIGHT)}px`;
    if (prevScrollTop > 0) {
      inputEl.scrollTop = prevScrollTop;
    }
    syncHighlightScroll();
  }

  function syncCursor() {
    if (!inputEl) return;
    const start = inputEl.selectionStart ?? draft.length;
    const end = inputEl.selectionEnd ?? start;
    slashCursorPos = start;
    composerSelection = { start, end };
  }

  $effect(() => {
    const request = store.launcherRequest;
    if (!request || !inputEl) return;
    untrack(() => {
      store.launcherRequest = null;
      if (request.projectId !== undefined) setSelectedProjectId(request.projectId);
      if (request.text) draft = draft.trim() ? `${draft.trimEnd()}\n\n${request.text}` : request.text;
      slashCursorPos = draft.length;
    });
    requestAnimationFrame(() => {
      autoResize();
      inputEl?.focus();
      inputEl?.setSelectionRange(draft.length, draft.length);
    });
  });

  export function setSelectedProjectId(projectId: string | null) {
    store.launcherProjectId = projectId;
    repoMenuOpen = false;
  }

  export async function addFiles(files: FileList | File[]) {
    await addOrchestratorFiles(LAUNCHER_DRAFT_KEY, files);
    requestAnimationFrame(() => inputEl?.focus());
  }

  export function insertQuote(quotedText: string, _sourceLabel?: string | null) {
    const sel = composerSelection;
    const applied = insertInlineQuote(draft, quotedText, sel?.start, sel?.end);
    if (!applied.inserted) return;
    draft = applied.text;
    slashCursorPos = applied.cursorPos;
    composerSelection = { start: applied.cursorPos, end: applied.cursorPos };
    slashDismissedKey = null;
    atDismissedKey = null;
    requestAnimationFrame(() => {
      autoResize();
      if (!inputEl) return;
      inputEl.focus();
      inputEl.setSelectionRange(applied.cursorPos, applied.cursorPos);
      syncHighlightScroll();
    });
  }

  export function attachThread(task: OrchTask, crewIdentity?: CrewThreadIdentity | null) {
    const projectName = task.project_id
      ? (store.projects.find((p) => p.id === task.project_id)?.name ?? null)
      : null;
    const pendingDecisions = orchestratorStore.pendingDecisions.filter(
      (d) => d.task_id === task.id
    ).length;
    const artifactCount = orchestratorStore.artifactGroupsByTask[task.id]?.length ?? 0;
    const liveActivity =
      orchestratorStore.liveActivity[task.id]?.activity || task.current_activity || null;

    const item = buildThreadContextItem(task, {
      projectName,
      crewIdentity,
      pendingDecisions,
      artifactCount,
      liveActivity
    });

    const alreadyAttached = contextItems.some(
      (c) => c.id === item.id || (c.kind === 'thread' && c.ref_id === task.id)
    );
    if (alreadyAttached) {
      store.replaceContextItem(item, LAUNCHER_DRAFT_KEY);
      store.showToast(`“${task.title}” is already attached`);
    } else {
      store.attachContextItem(item, { silent: true, chatId: LAUNCHER_DRAFT_KEY });
    }
    inputEl?.focus();
    requestAnimationFrame(() => inputEl?.focus());
  }

  export function attachLinearIssue(issue: LinearIssue) {
    const item = buildLinearContextItem(issue);
    const alreadyAttached = contextItems.some((c) => c.id.toLowerCase() === item.id.toLowerCase());
    if (alreadyAttached) {
      store.showToast(`${issueCode(issue)} is already attached`);
    } else {
      store.attachContextItem(item, { silent: true, chatId: LAUNCHER_DRAFT_KEY });
      if (issue.description === undefined) void fillLinearDetail(issueCode(issue));
    }
    inputEl?.focus();
    requestAnimationFrame(() => inputEl?.focus());
  }

  async function fillLinearDetail(code: string) {
    try {
      const { issue } = await api.getLinearIssue(code);
      store.replaceContextItem(buildLinearContextItem(issue), LAUNCHER_DRAFT_KEY);
    } catch {
      // The chip only loses its description preview; the backend re-reads the issue on send.
    }
  }

  function insertTextAtCursor(text: string) {
    const start = inputEl?.selectionStart ?? draft.length;
    const end = inputEl?.selectionEnd ?? start;
    const next = `${draft.slice(0, start)}${text}${draft.slice(end)}`;
    const nextCursor = start + text.length;
    draft = next;
    slashCursorPos = nextCursor;
    requestAnimationFrame(() => {
      autoResize();
      if (!inputEl) return;
      inputEl.focus();
      inputEl.setSelectionRange(nextCursor, nextCursor);
    });
  }

  async function resolvePastedLinearIssue(code: string, url: string) {
    try {
      const res = await api.getLinearIssue(code);
      if (res?.issue) {
        store.cacheLinearIssue(res.issue);
        store.replaceContextItem(buildLinearContextItem(res.issue), LAUNCHER_DRAFT_KEY);
        return;
      }
    } catch {
      // Keep link-only fallback below.
    }
    store.replaceContextItem(buildPendingLinearContextItem(code, url, false), LAUNCHER_DRAFT_KEY);
  }

  function processPasteEvent(e: ClipboardEvent, insertPlainTextDirectly: boolean) {
    const pastedFiles = extractClipboardFiles(e.clipboardData);
    if (pastedFiles.length > 0) {
      e.preventDefault();
      void addFiles(pastedFiles);
      return;
    }

    const text = e.clipboardData?.getData('text/plain') ?? '';
    if (!text) return;

    if (text.length > LARGE_PASTE_CHARS) {
      e.preventDefault();
      const { file, lines } = createLargePasteFile(text);
      void addFiles([file]);
      store.showToast(`Large paste attached as a text file (${lines} lines)`);
      return;
    }

    if (linearConfigured) {
      const linearPaste = replaceLinearIssueUrlsInText(text);
      if (linearPaste.matches.length > 0) {
        e.preventDefault();
        const start = inputEl?.selectionStart ?? draft.length;
        const end = inputEl?.selectionEnd ?? start;
        const before = draft.slice(0, start);
        const after = draft.slice(end);
        let inserted = linearPaste.text;
        if (linearPaste.isStandaloneUrl) {
          const code = linearPaste.matches[0].code;
          const needsLeadingSpace = before.length > 0 && !/[\s(\[{]$/.test(before);
          const needsTrailingSpace = after.length === 0 || !/^[\s.,;:!?)\]}]/.test(after);
          inserted = `${needsLeadingSpace ? ' ' : ''}@${code}${needsTrailingSpace ? ' ' : ''}`;
        }
        const nextCursor = before.length + inserted.length;
        draft = `${before}${inserted}${after}`;
        slashCursorPos = nextCursor;
        atDismissedKey = null;

        const existingIds = new Set(contextItems.map((item) => item.id.toLowerCase()));
        for (const match of linearPaste.matches) {
          const cached = store.linearIssues.find(
            (issue) => issueCode(issue).toLowerCase() === match.code.toLowerCase()
          );
          if (cached) {
            store.attachContextItem(buildLinearContextItem(cached), {
              silent: true,
              chatId: LAUNCHER_DRAFT_KEY
            });
            continue;
          }
          if (existingIds.has(`linear:${match.code.toLowerCase()}`)) continue;
          store.attachContextItem(buildPendingLinearContextItem(match.code, match.url, true), {
            silent: true,
            chatId: LAUNCHER_DRAFT_KEY
          });
          void resolvePastedLinearIssue(match.code, match.url);
        }

        requestAnimationFrame(() => {
          autoResize();
          if (inputEl) {
            inputEl.focus();
            inputEl.setSelectionRange(nextCursor, nextCursor);
          }
        });
        return;
      }
    }

    if (insertPlainTextDirectly) {
      e.preventDefault();
      insertTextAtCursor(text);
      return;
    }

    // Native textarea paste handles plain text; schedule resize after browser updates value.
    requestAnimationFrame(() => {
      syncCursor();
      autoResize();
    });
  }

  function handlePaste(e: ClipboardEvent) {
    processPasteEvent(e, false);
  }

  /** Called by OrchestratorView when the user presses Cmd+V while focus isn't inside any input. */
  export function handleExternalPaste(e: ClipboardEvent) {
    processPasteEvent(e, true);
  }

  async function handleAttachClick() {
    if (picking) return;
    picking = true;
    try {
      await pickOrchestratorFiles(LAUNCHER_DRAFT_KEY, fileInputEl);
    } finally {
      picking = false;
      requestAnimationFrame(() => inputEl?.focus());
    }
  }

  function handleFileInputChange(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    if (input.files && input.files.length > 0) {
      void addFiles(input.files);
      input.value = '';
    }
  }

  function handleDrop(e: DragEvent) {
    e.preventDefault();
    e.stopPropagation();
    const files = e.dataTransfer?.files;
    if (files && files.length > 0) {
      void addFiles(files);
    }
  }

  function selectSlashSkill(skill: SkillInfo) {
    if (!slashMatch) return;
    const applied = applySlashSkillSelection(draft, slashMatch, skill.name);
    draft = applied.text;
    slashCursorPos = applied.cursorPos;
    composerSelection = { start: applied.cursorPos, end: applied.cursorPos };
    slashDismissedKey = null;
    requestAnimationFrame(() => {
      autoResize();
      if (inputEl) {
        inputEl.focus();
        inputEl.setSelectionRange(applied.cursorPos, applied.cursorPos);
      }
    });
  }

  function dismissSlashMenu() {
    if (slashMatchKey) slashDismissedKey = slashMatchKey;
  }

  function dismissAtMenu() {
    if (atMatchKey) atDismissedKey = atMatchKey;
  }

  function selectLinearIssue(issue: LinearIssue) {
    if (!atMatch) return;
    const code = issueCode(issue);
    const applied = applyLinearMentionSelection(draft, atMatch, code);
    draft = applied.text;
    slashCursorPos = applied.cursorPos;
    composerSelection = { start: applied.cursorPos, end: applied.cursorPos };
    atDismissedKey = null;

    const ctxItem = buildLinearContextItem(issue);
    store.cacheLinearIssue(issue);
    store.attachContextItem(ctxItem, { silent: true, chatId: LAUNCHER_DRAFT_KEY });

    requestAnimationFrame(() => {
      autoResize();
      if (inputEl) {
        inputEl.focus();
        inputEl.setSelectionRange(applied.cursorPos, applied.cursorPos);
      }
    });
  }

  function refreshActiveLinearMentions() {
    void store.refreshLinearIssues({ force: true });
    const query = atQueryTrimmed;
    const key = query.toLowerCase();
    if (!atMenuOpen || linearNeedsSetup || !key) return;
    const seq = ++linearSearchSeq;
    linearSearchPending = false;
    linearSearchLoading = true;
    linearSearchError = null;
    void store.searchLinearIssues(query, { force: true }).then((res) => {
      if (seq !== linearSearchSeq) return;
      linearSearchLoading = false;
      linearSearchError = res.error;
      if (!res.error) {
        linearSearchQuery = key;
        linearSearchIssues = res.issues;
        linearSearchPool = res.issues;
      }
    });
  }

  async function handleSubmit() {
    if (!canSend) return;
    if (loopConfig?.mode === 'shell_check' && !loopConfig.verify_command?.trim()) {
      repoMenuOpen = false;
      loopPopoverOpen = true;
      void tick().then(() => loopPopoverRef?.focusVerifyCommand(true));
      return;
    }
    const text = draft.trim();
    secretBlocked = isMcpSecretMessage(text);
    if (secretBlocked) return;
    const atts = [...readyAttachments];
    const ctxSnapshot = [...contextItems];
    const launchAutonomous = autonomous;
    const launchLoopConfig = loopConfig && loopConfig.mode !== 'off' ? loopConfig : null;
    submitting = true;
    draft = '';
    autonomous = false;
    loopConfig = null;
    loopPopoverOpen = false;
    slashCursorPos = 0;
    composerSelection = null;
    slashDismissedKey = null;
    atDismissedKey = null;
    if (inputEl) inputEl.style.height = '';
    // Cleared up front: the store puts back whatever could not be sent.
    store.clearPendingAttachments(LAUNCHER_DRAFT_KEY);
    store.clearContextItems(LAUNCHER_DRAFT_KEY);
    try {
      await store.sendFromLauncher(
        text,
        selectedProjectId,
        atts,
        ctxSnapshot,
        launchAutonomous,
        launchLoopConfig,
        selectedNodeId
      );
    } finally {
      submitting = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (
      (isMac ? e.metaKey : e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      !e.isComposing &&
      e.key.toLowerCase() === 'u'
    ) {
      e.preventDefault();
      void handleAttachClick();
      return;
    }

    if (
      e.key === 'Backspace' &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.shiftKey &&
      !e.isComposing &&
      inputEl
    ) {
      const res = deleteInlineQuoteOnBackspace(
        draft,
        inputEl.selectionStart ?? draft.length,
        inputEl.selectionEnd ?? draft.length
      );
      if (res.deleted) {
        e.preventDefault();
        draft = res.text;
        inputEl.value = res.text;
        inputEl.setSelectionRange(res.cursorPos, res.cursorPos);
        slashCursorPos = res.cursorPos;
        composerSelection = { start: res.cursorPos, end: res.cursorPos };
        slashDismissedKey = null;
        atDismissedKey = null;
        autoResize();
        requestAnimationFrame(() => {
          autoResize();
          syncHighlightScroll();
        });
        return;
      }
    }

    if (slashMenuOpen && !e.isComposing && filteredSlashSkills.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        slashSelectedIndex = (slashSelectedIndex + 1) % filteredSlashSkills.length;
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        slashSelectedIndex =
          (slashSelectedIndex - 1 + filteredSlashSkills.length) % filteredSlashSkills.length;
        return;
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey && !e.metaKey && !e.ctrlKey)) {
        if (activeSlashSkill) {
          e.preventDefault();
          selectSlashSkill(activeSlashSkill);
          return;
        }
      }
    }

    if (atMenuOpen && !e.isComposing && filteredLinearIssues.length > 0) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        atSelectedIndex = (atSelectedIndex + 1) % filteredLinearIssues.length;
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        atSelectedIndex =
          (atSelectedIndex - 1 + filteredLinearIssues.length) % filteredLinearIssues.length;
        return;
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey && !e.metaKey && !e.ctrlKey)) {
        if (activeLinearIssue) {
          e.preventDefault();
          selectLinearIssue(activeLinearIssue);
          return;
        }
      }
    }

    if (e.key !== 'Enter' || e.isComposing) return;
    if (store.settings.send_with_cmd_enter) {
      if (e.metaKey || e.ctrlKey) {
        e.preventDefault();
        void handleSubmit();
      }
    } else if (!e.shiftKey) {
      e.preventDefault();
      void handleSubmit();
    }
  }

  function stopDispatch() {
    orchestratorStore.cancelPendingReplyTurn();
    void store.stopGeneration();
  }

  function pickProject(id: string | null) {
    store.launcherProjectId = id;
    repoMenuOpen = false;
    inputEl?.focus();
  }

  function pickNode(id: string | null) {
    store.launcherNodeId = id;
    nodeMenuOpen = false;
    inputEl?.focus();
  }

  function handleNodeMenuKeydown(e: KeyboardEvent) {
    if (e.key === 'Tab') {
      nodeMenuOpen = false;
      nodeChipEl?.focus();
      return;
    }
    const items = Array.from(
      nodePopoverEl?.querySelectorAll<HTMLButtonElement>('[role^="menuitem"]') ?? []
    );
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    const targets: Record<string, number> = {
      ArrowDown: (idx + 1) % items.length,
      ArrowUp: (idx <= 0 ? items.length : idx) - 1,
      Home: 0,
      End: items.length - 1
    };
    if (!(e.key in targets)) return;
    e.preventDefault();
    items[targets[e.key]]?.focus();
  }

  function editProject(proj: (typeof store.projects)[number]) {
    repoMenuOpen = false;
    repoChipEl?.focus();
    store.openEditProject(proj);
  }

  function handleRepoMenuKeydown(e: KeyboardEvent) {
    // The menu precedes the chip in the DOM, so Tab has to leave from the chip.
    if (e.key === 'Tab') {
      repoMenuOpen = false;
      repoChipEl?.focus();
      return;
    }
    const items = Array.from(
      repoPopoverEl?.querySelectorAll<HTMLButtonElement>('[role^="menuitem"]') ?? []
    );
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    const targets: Record<string, number> = {
      ArrowDown: (idx + 1) % items.length,
      ArrowUp: (idx <= 0 ? items.length : idx) - 1,
      Home: 0,
      End: items.length - 1
    };
    if (!(e.key in targets)) return;
    e.preventDefault();
    items[targets[e.key]]?.focus();
  }

  function addProject() {
    repoMenuOpen = false;
    // The menu item unmounts with the menu; the modal restores focus to the chip on close.
    repoChipEl?.focus();
    store.openCreateProject((project) => (store.launcherProjectId = project.id));
  }

  function handlePillPointerDown(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (!target || target.closest('button, a, textarea, input')) return;
    requestAnimationFrame(() => inputEl?.focus());
  }
</script>

<div class="launcher-dock" class:has-echo={Boolean(statusEcho)} bind:offsetHeight={height}>
  <div class="launcher-stack">
    {#if showToasts}
      <ToastStack anchored />
    {/if}

    {#if selectedProjectId}
      <div class="launcher-trust">
        <WorkspaceTrustBanner chatId={null} projectId={selectedProjectId} />
      </div>
    {/if}

    <div class="launcher-echo" role="status" aria-live="polite">
      {#if statusEcho}
        <span class="echo-dot" class:live={statusEcho.live} aria-hidden="true"></span>
        <span class="echo-text">{statusEcho.text}</span>
      {/if}
    </div>

    {#if showSecretNotice}
      <div class="secret-notice">
        <Banner tone="warning" role="alert" noAutoFix compact>
          That looks like an API key. Ask for the MCP server without it, and paste the key into the
          card instead.
        </Banner>
      </div>
    {/if}

    <div class="launcher-pill-wrap">
    <SlashCommandMenu
      open={slashMenuOpen}
      anchorEl={pillEl}
      width={pillWidth}
      id={slashListboxId}
      popoverKey={slashMenuKey}
      skills={filteredSlashSkills}
      query={slashMatch?.query ?? ''}
      loading={store.skillsLoading && store.skills.length === 0}
      selectedIndex={slashSelectedIndex}
      optionId={slashOptionId}
      onSelect={selectSlashSkill}
      onHighlight={(idx) => (slashSelectedIndex = idx)}
      onDismiss={dismissSlashMenu}
    />

    <LinearMentionMenu
      open={atMenuOpen}
      anchorEl={pillEl}
      width={pillWidth}
      id={atListboxId}
      popoverKey={atMenuKey}
      issues={filteredLinearIssues}
      query={atMatch?.query ?? ''}
      loading={linearMentionLoading}
      searching={linearMentionSearching}
      error={linearMentionError}
      needsSetup={linearNeedsSetup}
      selectedIndex={atSelectedIndex}
      optionId={atOptionId}
      onSelect={selectLinearIssue}
      onHighlight={(idx) => (atSelectedIndex = idx)}
      onRefresh={refreshActiveLinearMentions}
      onDismiss={dismissAtMenu}
    />

    {#if loopPopoverOpen}
      <div bind:this={loopPopoverWrapEl} class="loop-popover-anchor">
        <LoopConfigPopover
          bind:this={loopPopoverRef}
          config={loopConfig}
          onChange={handleLoopConfigChange}
          onClose={() => {
            loopPopoverOpen = false;
            loopChipEl?.focus();
          }}
        />
      </div>
    {/if}

    {#if nodeMenuOpen && store.workers.length > 0}
      <div
        bind:this={nodePopoverEl}
        class="repo-popover node-popover"
        role="menu"
        aria-label="Execution node"
        tabindex="-1"
        onkeydown={handleNodeMenuKeydown}
      >
        <button
          type="button"
          role="menuitemradio"
          aria-checked={selectedNodeId === null}
          class="repo-item"
          class:active={selectedNodeId === null}
          onclick={() => pickNode(null)}
        >
          <span class="repo-dot muted"></span>
          <span class="repo-item-name">Auto (overflow)</span>
        </button>
        <button
          type="button"
          role="menuitemradio"
          aria-checked={selectedNodeId === 'local'}
          class="repo-item"
          class:active={selectedNodeId === 'local'}
          onclick={() => pickNode('local')}
        >
          <span class="repo-dot online"></span>
          <span class="repo-item-name">This Mac</span>
        </button>
        <div class="repo-sep" role="separator"></div>
        {#each store.workers as worker (worker.id)}
          <button
            type="button"
            role="menuitemradio"
            aria-checked={selectedNodeId === worker.id}
            class="repo-item"
            class:active={selectedNodeId === worker.id}
            onclick={() => pickNode(worker.id)}
          >
            <span
              class="repo-dot"
              class:online={worker.status === 'online'}
              class:warn={worker.status === 'degraded' || worker.status === 'draining'}
              class:offline={worker.status === 'offline'}
            ></span>
            <span class="repo-item-name">{worker.name}</span>
            <span class="repo-prefix-badge">
              {worker.telemetry.active_slots}/{worker.telemetry.max_slots}
            </span>
          </button>
        {/each}
      </div>
    {/if}

    {#if repoMenuOpen && store.projects.length > 0}
      <div
        bind:this={repoPopoverEl}
        class="repo-popover"
        role="menu"
        aria-label="Target project hint"
        tabindex="-1"
        onkeydown={handleRepoMenuKeydown}
      >
        <button
          type="button"
          role="menuitemradio"
          aria-checked={selectedProjectId === null}
          class="repo-item"
          class:active={selectedProjectId === null}
          onclick={() => pickProject(null)}
        >
          <span class="repo-dot muted"></span>
          <span>Auto project</span>
        </button>
        {#each store.projects as proj (proj.id)}
          <div class="repo-row" role="none" class:active={selectedProjectId === proj.id}>
            <button
              type="button"
              role="menuitemradio"
              aria-checked={selectedProjectId === proj.id}
              class="repo-item"
              class:active={selectedProjectId === proj.id}
              onclick={() => pickProject(proj.id)}
            >
              <span
                class="repo-dot"
                style:background={proj.color || 'var(--accent-color)'}
              ></span>
              <span class="repo-item-name">{proj.name}</span>
              {#if proj.ticket_prefix}
                <span class="repo-prefix-badge" title={`Ticket prefix: ${proj.ticket_prefix}`}>
                  {proj.ticket_prefix}
                </span>
              {/if}
              {#if !proj.default_use_worktree}
                <span class="repo-mode-tag" title="Worktrees disabled for this repo — edits run in place">
                  in-place
                </span>
              {/if}
            </button>
            <IconButton
              size="xs"
              class="repo-edit-btn"
              role="menuitem"
              ariaLabel={`Edit ${proj.name} settings`}
              title={`Edit ${proj.name} settings`}
              onclick={(e) => {
                e.stopPropagation();
                editProject(proj);
              }}
            >
              <Pencil size={11} aria-hidden="true" />
            </IconButton>
          </div>
        {/each}
        <div class="repo-sep" role="separator"></div>
        <button type="button" role="menuitem" class="repo-item" onclick={addProject}>
          <Plus size={11} aria-hidden="true" />
          <span>Add project…</span>
        </button>
      </div>
    {/if}

    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <form
      bind:this={pillEl}
      bind:offsetWidth={pillWidth}
      class="launcher-pill"
      class:has-tray={hasTray}
      class:drag-over={dragOver}
      onmousedown={handlePillPointerDown}
      use:trackFileDrag={(over) => (dragOver = over)}
      ondragover={(e) => e.preventDefault()}
      ondrop={handleDrop}
      onsubmit={(e) => {
        e.preventDefault();
        void handleSubmit();
      }}
    >
      {#if hasTray}
        <div class="launcher-tray">
          <ContextAttachmentStrip
            draftKey={LAUNCHER_DRAFT_KEY}
            {contextItems}
            attachments={pendingItems}
            onRemoveContextItem={(id) => store.removeContextItem(id, LAUNCHER_DRAFT_KEY)}
            onOpenThread={handleOpenThread}
            onRetryAttachment={(key) => retryOrchestratorAttachment(LAUNCHER_DRAFT_KEY, key)}
            onRemoveAttachment={(key) => store.removePendingAttachment(LAUNCHER_DRAFT_KEY, key)}
          />
        </div>
      {/if}

      <div class="launcher-row">
        <button
          type="button"
          class="attach-btn"
          aria-label="Attach files or images"
          aria-keyshortcuts={attachKeyShortcuts}
          aria-busy={picking || uploading ? 'true' : undefined}
          title={`Attach files or images (${attachShortcutLabel})`}
          onclick={() => void handleAttachClick()}
        >
          <Paperclip size={14} aria-hidden="true" />
        </button>

        <label class="sr-only" for="orch-launcher-input">Start a background thread</label>
        <div class="launcher-input-wrap">
          {#if hasQuoteHighlights}
            <div
              bind:this={highlightBackdropEl}
              class="launcher-highlight-backdrop"
              aria-hidden="true"
            >{#each draftSegments as seg}{#if seg.quote}<mark class="composer-quote-mark">{seg.text}</mark>{:else}{seg.text}{/if}{/each}{'\u200B'}</div>
          {/if}
          <textarea
            id="orch-launcher-input"
            bind:this={inputEl}
            bind:value={draft}
            rows={1}
            spellcheck="true"
            class="launcher-input"
            class:has-quote-highlight={hasQuoteHighlights}
            placeholder="Ask for something to be done…"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={slashMenuOpen || atMenuOpen}
            aria-controls={slashMenuOpen
              ? slashListboxId
              : atMenuOpen
                ? atListboxId
                : undefined}
            aria-activedescendant={slashMenuOpen && activeSlashSkill
              ? slashOptionId(slashSelectedIndex)
              : atMenuOpen && activeLinearIssue
                ? atOptionId(atSelectedIndex)
                : undefined}
            aria-keyshortcuts={attachKeyShortcuts}
            oninput={() => {
              slashDismissedKey = null;
              atDismissedKey = null;
              syncCursor();
              autoResize();
            }}
            onscroll={syncHighlightScroll}
            onclick={syncCursor}
            onselect={syncCursor}
            onkeyup={syncCursor}
            onkeydown={handleKeydown}
            onpaste={handlePaste}
          ></textarea>
        </div>

        {#if isDispatching && !hasContent}
          <button
            type="button"
            class="send-btn stop"
            aria-label="Stop dispatching"
            title="Stop dispatching"
            onclick={stopDispatch}
          >
            <Square size={11} fill="currentColor" aria-hidden="true" />
          </button>
        {:else}
          <SendButton
            label="Start background thread"
            loading={submitting || uploading}
            disabled={!canSend}
            title={store.settings.send_with_cmd_enter
              ? `Start background thread (${isMac ? '⌘Enter' : 'Ctrl+Enter'})`
              : 'Start background thread (Enter)'}
          />
        {/if}
      </div>

      <input
        bind:this={fileInputEl}
        type="file"
        multiple
        class="sr-file-input"
        onchange={handleFileInputChange}
        aria-hidden="true"
        tabindex="-1"
      />
    </form>

    <div class="launcher-controls" role="group" aria-label="New thread options">
      <button
        type="button"
        class="chat-launch-chip"
        class:active={isStandaloneChatActive}
        aria-pressed={isStandaloneChatActive}
        title={isStandaloneChatActive
          ? 'Close standalone chat'
          : 'Open standalone chat to ask questions'}
        onclick={() => {
          loopPopoverOpen = false;
          repoMenuOpen = false;
          nodeMenuOpen = false;
          orchestratorStore.toggleStandaloneChat({ projectId: selectedProjectId });
        }}
      >
        {#if orchestratorStore.hasStreamingStandaloneChat}
          <Spinner size={10} />
        {:else}
          <MessageSquare size={11} aria-hidden="true" />
        {/if}
        <span>Chat</span>
        {#if openStandaloneCount > 0}
          <span class="chat-chip-count">{openStandaloneCount}</span>
        {/if}
      </button>
      <span class="controls-divider" aria-hidden="true"></span>

      <button
        type="button"
        class="auto-launch-chip"
        class:active={autonomous}
        aria-pressed={autonomous}
        title={autonomous
          ? 'Autonomous mode ON — new thread will auto-resolve plans and decisions with recommended defaults.'
          : 'Enable Autonomous mode for this new thread'}
        onclick={() => (autonomous = !autonomous)}
      >
        <Zap size={11} aria-hidden="true" />
        <span>Autonomous</span>
      </button>

      <button
        bind:this={loopChipEl}
        type="button"
        class="loop-launch-chip"
        class:active={loopActive}
        aria-expanded={loopPopoverOpen}
        aria-haspopup="dialog"
        title={loopActive && loopConfig
          ? `Loop runner ON (${loopConfig.mode === 'shell_check' ? 'Shell check' : 'Self-check'}, up to ${loopConfig.max_iterations}×)`
          : 'Configure Repeat-Until-Check loop runner'}
        onclick={() => {
          repoMenuOpen = false;
          nodeMenuOpen = false;
          loopPopoverOpen = !loopPopoverOpen;
        }}
      >
        <Repeat size={11} aria-hidden="true" />
        <span>{loopActive && loopConfig ? `Loop · ${loopConfig.max_iterations}×` : 'Loop'}</span>
      </button>

      {#if store.projects.length > 0}
        <button
          bind:this={repoChipEl}
          type="button"
          class="repo-chip"
          aria-expanded={repoMenuOpen}
          aria-haspopup="menu"
          title="Optional project hint for new threads"
          onclick={() => {
            loopPopoverOpen = false;
            nodeMenuOpen = false;
            repoMenuOpen = !repoMenuOpen;
          }}
        >
          {#if selectedProject}
            <span
              class="repo-dot"
              style:background={selectedProject.color || 'var(--accent-color)'}
              aria-hidden="true"
            ></span>
            <span>{selectedProject.name}</span>
          {:else}
            <Folder size={11} aria-hidden="true" />
            <span>Auto</span>
          {/if}
        </button>
      {/if}

      {#if store.workers.length > 0}
        <button
          bind:this={nodeChipEl}
          type="button"
          class="repo-chip"
          aria-expanded={nodeMenuOpen}
          aria-haspopup="menu"
          title="Choose where this new thread runs"
          onclick={() => {
            loopPopoverOpen = false;
            repoMenuOpen = false;
            nodeMenuOpen = !nodeMenuOpen;
          }}
        >
          {#if selectedWorker}
            <span
              class="repo-dot"
              class:online={selectedWorker.status === 'online'}
              class:warn={selectedWorker.status === 'degraded' || selectedWorker.status === 'draining'}
              class:offline={selectedWorker.status === 'offline'}
              aria-hidden="true"
            ></span>
            <span>{selectedNodeLabel}</span>
          {:else}
            <Server size={11} aria-hidden="true" />
            <span>{selectedNodeLabel}</span>
          {/if}
        </button>
      {/if}
    </div>
    </div>
  </div>
</div>

<style>
  .launcher-dock {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 28px 20px 10px;
  }

  .launcher-dock.has-echo {
    padding-top: 4px;
  }

  .launcher-stack {
    position: relative;
    width: 100%;
    max-width: 680px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0;
  }

  .launcher-dock.has-echo .launcher-stack {
    gap: 6px;
  }

  .launcher-trust {
    width: 100%;
  }

  .launcher-echo {
    height: 0;
    min-height: 0;
    overflow: hidden;
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .launcher-dock.has-echo .launcher-echo {
    height: auto;
    min-height: 18px;
    overflow: visible;
  }

  .echo-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--text-muted);
  }

  .echo-dot.live {
    background: var(--success);
    animation: echo-pulse 1.6s var(--ease-in-out) infinite;
  }

  @keyframes echo-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .echo-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .secret-notice {
    width: 100%;
    margin-bottom: 6px;
  }

  .launcher-pill-wrap {
    position: relative;
    width: 100%;
    max-width: 680px;
  }

  .launcher-pill {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 7px 8px 7px 10px;
    border: 1px solid var(--border-medium);
    border-radius: 24px;
    background: var(--bg-composer);
    box-shadow: 0 14px 38px rgba(0, 0, 0, 0.42);
    transition:
      border-color var(--dur-fast) var(--ease-out),
      box-shadow var(--dur-fast) var(--ease-out),
      border-radius var(--dur-fast) var(--ease-out);
  }

  .launcher-pill.has-tray {
    border-radius: 18px;
    padding-top: 9px;
  }

  .launcher-pill:focus-within,
  .launcher-pill.drag-over {
    border-color: var(--accent-border);
    box-shadow:
      0 14px 38px rgba(0, 0, 0, 0.48),
      0 0 0 3px var(--accent-soft);
  }

  .launcher-tray {
    padding: 0 4px 2px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .launcher-row {
    display: flex;
    align-items: flex-end;
    gap: 6px;
  }

  .attach-btn {
    width: 28px;
    height: 28px;
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .attach-btn:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .launcher-input-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
    margin: 4px 2px;
  }

  .launcher-highlight-backdrop,
  .launcher-input {
    font-family: inherit;
    font-size: var(--text-ui);
    font-weight: 400;
    font-style: normal;
    line-height: 1.45;
    letter-spacing: normal;
    word-spacing: normal;
    font-kerning: auto;
    font-variant-ligatures: normal;
    text-align: left;
    text-indent: 0;
    text-transform: none;
    white-space: pre-wrap;
    word-wrap: break-word;
    overflow-wrap: break-word;
    tab-size: 4;
    margin: 0;
    padding: 0;
    box-sizing: border-box;
    border: none;
  }

  .launcher-highlight-backdrop {
    position: absolute;
    inset: 0;
    pointer-events: none;
    overflow: hidden;
    color: var(--text-strong);
  }

  .composer-quote-mark {
    background: var(--bg-surface-hover);
    color: var(--text-secondary);
    border-radius: 3px;
  }

  .launcher-input {
    position: relative;
    display: block;
    width: 100%;
    outline: none;
    resize: none;
    overflow-y: auto;
    overflow-x: hidden;
    background: transparent;
    color: var(--text-strong);
  }

  .launcher-input.has-quote-highlight {
    color: transparent;
    -webkit-text-fill-color: transparent;
    caret-color: var(--text-strong);
  }

  .launcher-input.has-quote-highlight::selection {
    background: rgba(59, 130, 246, 0.32);
  }

  .launcher-input::placeholder {
    color: var(--text-muted);
    -webkit-text-fill-color: var(--text-muted);
  }

  .sr-file-input {
    display: none;
  }

  .launcher-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 6px;
    margin-top: 8px;
  }

  .chat-launch-chip,
  .repo-chip,
  .auto-launch-chip,
  .loop-launch-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex: 0 0 auto;
    height: 24px;
    padding: 0 9px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .chat-launch-chip:hover,
  .repo-chip:hover,
  .auto-launch-chip:hover,
  .loop-launch-chip:hover {
    background: var(--bg-surface-hover);
    color: var(--text-primary);
  }

  .chat-launch-chip.active,
  .auto-launch-chip.active,
  .loop-launch-chip.active {
    background: var(--accent-soft);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .chat-chip-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 15px;
    height: 15px;
    padding: 0 4px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-secondary);
    font-size: var(--text-2xs);
    font-weight: 600;
    line-height: 1;
  }

  .chat-launch-chip.active .chat-chip-count {
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .controls-divider {
    width: 1px;
    height: 12px;
    flex: 0 0 auto;
    background: var(--border-subtle);
    margin: 0 2px;
  }

  .attach-btn:focus-visible,
  .chat-launch-chip:focus-visible,
  .repo-chip:focus-visible,
  .auto-launch-chip:focus-visible,
  .loop-launch-chip:focus-visible,
  .send-btn:focus-visible,
  .repo-item:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .loop-popover-anchor {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    bottom: calc(100% + 8px);
    z-index: 30;
  }

  .repo-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: 0 0 auto;
  }

  .repo-dot.muted {
    background: var(--text-muted);
  }

  .repo-dot.online {
    background: var(--success);
  }

  .repo-dot.warn {
    background: var(--warning);
  }

  .repo-dot.offline {
    background: var(--danger);
  }

  .node-popover {
    min-width: 220px;
  }

  .repo-popover {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    bottom: calc(100% + 8px);
    min-width: 210px;
    max-height: 240px;
    overflow-y: auto;
    padding: 5px;
    border: 1px solid var(--border-medium);
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    box-shadow: var(--shadow-pop);
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 30;
  }

  .repo-sep {
    flex: 0 0 auto;
    height: 1px;
    margin: 3px 4px;
    background: var(--border-subtle);
  }

  .repo-row {
    display: flex;
    align-items: center;
    gap: 2px;
    border-radius: var(--radius-sm);
  }

  .repo-row:hover,
  .repo-row.active {
    background: var(--bg-surface-hover);
  }

  .repo-row .repo-item {
    flex: 1;
    min-width: 0;
  }

  .repo-row:hover .repo-item,
  .repo-row.active .repo-item {
    background: transparent;
    color: var(--text-strong);
  }

  .repo-item-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .repo-prefix-badge {
    flex: 0 0 auto;
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 500;
    letter-spacing: 0.02em;
    padding: 1px 5px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-muted);
  }

  .repo-mode-tag {
    flex: 0 0 auto;
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 999px;
    background: var(--bg-surface-active);
    color: var(--text-muted);
  }

  .repo-row :global(.repo-edit-btn) {
    flex: 0 0 auto;
    margin-right: 3px;
    opacity: 0;
    color: var(--text-muted);
  }

  .repo-row:hover :global(.repo-edit-btn),
  .repo-row:focus-within :global(.repo-edit-btn) {
    opacity: 1;
  }

  .repo-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 9px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    text-align: left;
    cursor: pointer;
  }

  .repo-item:hover,
  .repo-item.active {
    background: var(--bg-surface-hover);
    color: var(--text-strong);
  }

  .send-btn {
    width: 30px;
    height: 30px;
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: 50%;
    background: var(--bg-surface-active);
    color: var(--text-muted);
    cursor: default;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      color var(--dur-fast) var(--ease-out);
  }

  .send-btn.stop {
    background: var(--danger-soft);
    color: var(--danger);
    cursor: pointer;
  }

  @media (prefers-reduced-motion: reduce) {
    .echo-dot.live {
      animation: none;
    }
  }
</style>
