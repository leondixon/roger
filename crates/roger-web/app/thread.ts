import * as api from "./api";
import { createDecisionCard, createPermissionList } from "./cards";
import { el, setChildren } from "./dom";
import { renderMarkdown } from "./markdown";
import { openThread, type Store } from "./store";
import { statusLabel, type OrchTaskMessage, type TaskDetailResponse } from "./types";

const STICK_PX = 120;

function nearBottom(node: HTMLElement): boolean {
  return node.scrollHeight - node.scrollTop - node.clientHeight < STICK_PX;
}

function toBottom(node: HTMLElement): void {
  node.scrollTop = node.scrollHeight;
}

function createMessageView(message: OrchTaskMessage): HTMLDivElement {
  const fromUser = message.role === "user";
  const tools = message.tool_calls?.length ?? 0;
  const toolLabel = tools === 1 ? "1 tool call" : `${tools} tool calls`;
  return el(
    "div",
    {
      className: fromUser ? "msg user" : "msg agent",
      dataset: { role: message.role },
    },
    el("div", { className: "bubble" }, renderMarkdown(message.content)),
    tools > 0 ? el("div", { className: "tools", text: toolLabel }) : null,
  );
}

export function mountThread(root: HTMLElement, store: Store, id: string): () => void {
  let disposed = false;
  let detail: TaskDetailResponse | null = null;
  let errorText: string | null = null;
  let sending = false;
  let prevMessageCount = 0;
  let lastChangedSeq = store.changedSeq;

  const titleEl = el("div", { className: "title", text: "Thread" });
  const statusEl = el("div", { className: "sub", text: "" });
  const header = el(
    "header",
    { className: "bar" },
    el("button", {
      className: "icon-btn back",
      text: "‹",
      attrs: { type: "button", "aria-label": "Threads" },
      on: { click: () => openThread(null) },
    }),
    el("div", { className: "bar-title" }, titleEl, statusEl),
  );

  const loadingEl = el("div", { className: "empty", text: "Loading…" });
  const messagesSlot = el("div", { className: "messages-slot" });
  const perms = createPermissionList(store);
  const decisionsSlot = el("div", { className: "decisions-slot" });
  const activityEl = el("div", { className: "activity" });
  activityEl.hidden = true;

  const list = el(
    "div",
    { className: "scroll messages", id: "messages" },
    loadingEl,
    messagesSlot,
    perms.element,
    decisionsSlot,
    activityEl,
  );

  const errorLine = el("div", { className: "error-line", attrs: { role: "alert" } });
  errorLine.hidden = true;

  const decisionCards = new Map<string, HTMLElement>();
  let renderedMessagesKey = "";

  const textarea = el("textarea", {
    id: "composer-input",
    attrs: {
      rows: "1",
      placeholder: "Message",
      autocorrect: "on",
      autocapitalize: "sentences",
      spellcheck: "true",
      autocomplete: "on",
      enterkeyhint: "enter",
    },
  });

  const sendBtn = el("button", {
    className: "send",
    id: "composer-send",
    text: "↑",
    attrs: { type: "submit", "aria-label": "Send" },
    on: { mousedown: (ev) => ev.preventDefault() },
  });
  sendBtn.disabled = true;

  const syncSendButton = () => {
    sendBtn.disabled = textarea.value.trim().length === 0 || sending;
  };

  const render = () => {
    if (disposed) return;

    const title = detail?.task.title && detail.task.title.length > 0 ? detail.task.title : "Thread";
    titleEl.textContent = title;
    statusEl.textContent = detail ? statusLabel(detail.task.status) : "";

    loadingEl.hidden = detail !== null;

    const messages = detail?.messages ?? [];
    const nextKey = messages.map((m) => `${m.id}:${m.content.length}`).join("|");
    const shouldStick = prevMessageCount === 0 || nearBottom(list);
    if (nextKey !== renderedMessagesKey) {
      renderedMessagesKey = nextKey;
      setChildren(
        messagesSlot,
        messages.map((m) => createMessageView(m)),
      );
      if (messages.length !== prevMessageCount && shouldStick) {
        toBottom(list);
        requestAnimationFrame(() => toBottom(list));
      }
      prevMessageCount = messages.length;
    }

    perms.sync();

    const pending = (detail?.decisions ?? []).filter((d) => d.status === "pending");
    const artifacts = detail?.artifacts ?? [];
    const activeKeys = new Set(pending.map((d) => `${d.id}:${d.status}`));
    for (const key of decisionCards.keys()) {
      if (!activeKeys.has(key)) decisionCards.delete(key);
    }
    const decisionNodes: HTMLElement[] = [];
    for (const decision of pending) {
      const key = `${decision.id}:${decision.status}`;
      let card = decisionCards.get(key);
      if (!card) {
        card = createDecisionCard(store, decision, artifacts);
        decisionCards.set(key, card);
      }
      decisionNodes.push(card);
    }
    setChildren(decisionsSlot, decisionNodes);

    const activity = store.activity.get(id);
    if (activity) {
      activityEl.textContent = activity;
      activityEl.hidden = false;
    } else {
      activityEl.hidden = true;
    }

    if (errorText) {
      errorLine.textContent = errorText;
      errorLine.hidden = false;
    } else {
      errorLine.hidden = true;
    }

    syncSendButton();
  };

  const load = async () => {
    try {
      const next = await api.getTask(id);
      if (disposed) return;
      detail = next;
      errorText = null;
    } catch (err) {
      if (disposed) return;
      errorText = err instanceof Error ? err.message : String(err);
    }
    render();
  };

  const send = async () => {
    const text = textarea.value.trim();
    if (!text || sending) return;
    sending = true;
    if (detail) {
      detail = {
        ...detail,
        messages: [
          ...detail.messages,
          {
            id: `pending-${detail.messages.length}`,
            role: "user",
            content: text,
            tool_calls: [],
          },
        ],
      };
    }
    textarea.value = "";
    textarea.style.height = "auto";
    render();
    toBottom(list);
    requestAnimationFrame(() => toBottom(list));

    try {
      await api.sendMessage(id, text);
    } catch (err) {
      if (!disposed) {
        errorText = err instanceof Error ? err.message : String(err);
        textarea.value = text;
      }
    }
    if (!disposed) {
      sending = false;
      syncSendButton();
      void load();
    }
  };

  textarea.addEventListener("input", () => {
    textarea.style.height = "auto";
    textarea.style.height = `${Math.min(textarea.scrollHeight, 160)}px`;
    syncSendButton();
  });

  textarea.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey)) {
      ev.preventDefault();
      void send();
    }
  });

  const form = el(
    "form",
    {
      className: "composer",
      on: {
        submit: (ev) => {
          ev.preventDefault();
          void send();
        },
      },
    },
    textarea,
    sendBtn,
  );

  root.replaceChildren(header, list, errorLine, form);
  render();
  void load();

  const unsubscribe = store.subscribe(() => {
    if (store.changedSeq !== lastChangedSeq) {
      lastChangedSeq = store.changedSeq;
      if (store.changedId === id) {
        void load();
      }
    }
    render();
  });

  return () => {
    disposed = true;
    unsubscribe();
  };
}
