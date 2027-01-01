import * as api from "./api";
import { el, setChildren } from "./dom";
import { renderMarkdown } from "./markdown";
import type { Store } from "./store";
import type {
  OrchArtifact,
  OrchDecision,
  OrchDecisionQuestion,
  PermissionRequestEvent,
  ResolveDecisionBody,
} from "./types";

function isPlan(decision: OrchDecision): boolean {
  return decision.kind === "plan";
}

function planAnswer(
  questions: OrchDecisionQuestion[],
  picks: Map<string, string>,
  note: string,
  revising: boolean,
): string {
  const lines: string[] = [];
  if (questions.length > 0) {
    lines.push("Settled decisions:");
    questions.forEach((q, index) => {
      const trimmedHeading = (q.section_heading ?? "").trim();
      const heading = trimmedHeading ? ` [Section: ${trimmedHeading}]` : "";
      const pickedId = picks.get(q.id);
      const option = pickedId ? q.options.find((o) => o.id === pickedId) : undefined;
      const answer = option ? option.label : "Use your judgment";
      lines.push(`${index + 1}. ${q.prompt}${heading}`);
      lines.push(`   Answer: ${answer}`);
    });
  }
  const trimmedNote = note.trim();
  if (trimmedNote) {
    if (lines.length > 0) lines.push("");
    lines.push(revising ? "Requested plan revisions:" : "Additional guidance:");
    lines.push(trimmedNote);
  }
  if (lines.length === 0) {
    return revising ? "Please revise the plan." : "Approved plan — proceed to build.";
  }
  return lines.join("\n");
}

export function createDecisionCard(
  store: Store,
  decision: OrchDecision,
  artifacts: OrchArtifact[],
): HTMLElement {
  const plan = isPlan(decision);
  const picks = new Map<string, string>();
  let busy = false;
  let noteValue = "";

  const kindLabel = plan ? "Plan" : "Decision";
  const title = decision.title && decision.title.length > 0 ? decision.title : kindLabel;
  const summary = decision.summary ?? "";
  const body = summary.trim().length > 0 ? summary : (decision.question ?? "");

  const specArtifact = artifacts.find(
    (a) => a.decision_id === decision.id && a.content !== null && a.content !== undefined,
  );

  const questions = (decision.questions ?? []).filter((q) => q.prompt.trim().length > 0);
  const errorLine = el("div", { className: "error-line", attrs: { role: "alert" } });
  errorLine.hidden = true;

  const actionButtons: HTMLButtonElement[] = [];

  const updateDisabled = () => {
    for (const btn of actionButtons) {
      if (btn.dataset.needsNote === "true") {
        btn.disabled = busy || noteValue.trim().length === 0;
      } else {
        btn.disabled = busy;
      }
    }
  };

  const submit = async (payload: ResolveDecisionBody) => {
    busy = true;
    errorLine.hidden = true;
    errorLine.textContent = "";
    updateDisabled();
    try {
      await api.resolveDecision(decision.id, payload);
      store.touch(decision.task_id);
      void store.refreshTasks();
    } catch (err) {
      errorLine.textContent = err instanceof Error ? err.message : String(err);
      errorLine.hidden = false;
      busy = false;
      updateDisabled();
    }
  };

  const card = el("section", {
    className: plan ? "card plan" : "card",
    dataset: {
      kind: decision.kind ?? "decision",
      decision: decision.id,
    },
  });

  card.appendChild(el("div", { className: "card-kind", text: kindLabel }));
  card.appendChild(el("h3", { className: "card-title", text: title }));

  if (body.trim().length > 0) {
    card.appendChild(renderMarkdown(body));
  }

  if (specArtifact && specArtifact.content != null) {
    const specTitle = specArtifact.title && specArtifact.title.length > 0 ? specArtifact.title : "Plan";
    const details = el(
      "details",
      { className: "spec" },
      el("summary", { text: specTitle }),
      renderMarkdown(specArtifact.content),
    );
    card.appendChild(details);
  }

  for (const q of questions) {
    const choiceButtons: { id: string; button: HTMLButtonElement }[] = [];
    const choices = el("div", { className: "choices" });
    for (const o of q.options) {
      const btn = el(
        "button",
        {
          className: o.recommended ? "choice recommended" : "choice",
          attrs: { type: "button" },
          on: {
            click: () => {
              picks.set(q.id, o.id);
              for (const entry of choiceButtons) {
                entry.button.classList.toggle("selected", entry.id === o.id);
              }
            },
          },
        },
        el("span", { className: "choice-label", text: o.label }),
        o.description ? el("span", { className: "choice-desc", text: o.description }) : null,
      );
      choiceButtons.push({ id: o.id, button: btn });
      choices.appendChild(btn);
    }
    card.appendChild(
      el(
        "div",
        { className: "question" },
        el("div", { className: "q-prompt", text: q.prompt }),
        choices,
      ),
    );
  }

  if (!plan && decision.options && decision.options.length > 0) {
    const choices = el("div", { className: "choices" });
    for (const o of decision.options) {
      const btn = el(
        "button",
        {
          className: o.recommended ? "choice recommended" : "choice",
          attrs: { type: "button" },
          on: {
            click: () => {
              const typed = noteValue.trim();
              const answer = typed ? `${o.label}\n\nAdditional guidance:\n${typed}` : o.label;
              void submit({ answer, option_id: o.id, resume: true });
            },
          },
        },
        el("span", { className: "choice-label", text: o.label }),
        o.description ? el("span", { className: "choice-desc", text: o.description }) : null,
      );
      actionButtons.push(btn);
      choices.appendChild(btn);
    }
    card.appendChild(choices);
  }

  const noteInput = el("textarea", {
    className: "card-note",
    attrs: {
      rows: "2",
      placeholder: plan ? "Add guidance or ask for changes" : "Or write your own answer",
      autocorrect: "on",
      autocapitalize: "sentences",
      spellcheck: "true",
    },
    on: {
      input: (ev) => {
        noteValue = (ev.target as HTMLTextAreaElement).value;
        updateDisabled();
      },
    },
  });
  card.appendChild(noteInput);
  card.appendChild(errorLine);

  const actions = el("div", { className: "card-actions" });
  if (plan) {
    const reviseBtn = el("button", {
      className: "btn secondary",
      text: "Revise",
      attrs: { type: "button" },
      on: {
        click: () => {
          const answer = planAnswer(questions, picks, noteValue, true);
          void submit({ answer, action: "revise", resume: true });
        },
      },
    });
    const approveBtn = el("button", {
      className: "btn primary",
      text: "Approve",
      attrs: { type: "button" },
      on: {
        click: () => {
          const answer = planAnswer(questions, picks, noteValue, false);
          void submit({ answer, action: "approve", resume: true });
        },
      },
    });
    actionButtons.push(reviseBtn, approveBtn);
    actions.append(reviseBtn, approveBtn);
  } else {
    const sendBtn = el("button", {
      className: "btn primary",
      text: "Send answer",
      attrs: { type: "button" },
      dataset: { needsNote: "true" },
      on: {
        click: () => {
          const typed = noteValue.trim();
          if (!typed) return;
          void submit({ answer: typed, resume: true });
        },
      },
    });
    sendBtn.disabled = true;
    actionButtons.push(sendBtn);
    actions.appendChild(sendBtn);
  }
  card.appendChild(actions);

  return card;
}

function createPermissionCard(store: Store, permission: PermissionRequestEvent): HTMLElement {
  let busy = false;
  const errorLine = el("div", { className: "error-line", attrs: { role: "alert" } });
  errorLine.hidden = true;
  const buttons: HTMLButtonElement[] = [];

  const respond = async (optionId: string | null) => {
    busy = true;
    for (const btn of buttons) btn.disabled = true;
    try {
      await api.respondPermission(permission.id, optionId);
      void store.refreshPermissions();
    } catch (err) {
      errorLine.textContent = err instanceof Error ? err.message : String(err);
      errorLine.hidden = false;
      busy = false;
      for (const btn of buttons) btn.disabled = false;
    }
  };

  const title = permission.title && permission.title.length > 0 ? permission.title : "Permission needed";
  const options = permission.options ?? [];

  const actions = el("div", { className: "card-actions wrap" });
  if (options.length > 0) {
    for (const o of options) {
      const btn = el("button", {
        className: o.kind.startsWith("allow") ? "btn primary" : "btn secondary",
        text: o.name,
        attrs: { type: "button" },
        on: {
          click: () => {
            if (!busy) void respond(o.option_id);
          },
        },
      });
      buttons.push(btn);
      actions.appendChild(btn);
    }
  } else {
    const denyBtn = el("button", {
      className: "btn secondary",
      text: "Deny",
      attrs: { type: "button" },
      on: {
        click: () => {
          if (!busy) void respond(null);
        },
      },
    });
    buttons.push(denyBtn);
    actions.appendChild(denyBtn);
  }

  return el(
    "section",
    {
      className: "card permission",
      dataset: { kind: "permission", permission: permission.id },
    },
    el("div", { className: "card-kind", text: "Permission" }),
    el("h3", { className: "card-title", text: title }),
    permission.kind ? el("div", { className: "card-sub", text: permission.kind }) : null,
    errorLine,
    actions,
  );
}

export function createPermissionList(store: Store): {
  element: HTMLDivElement;
  sync: () => void;
} {
  const container = el("div", { className: "permissions-slot" });
  const cards = new Map<string, HTMLElement>();

  const sync = () => {
    const wanted = new Set(store.permissions.map((p) => p.id));
    for (const id of cards.keys()) {
      if (!wanted.has(id)) cards.delete(id);
    }
    const nodes: HTMLElement[] = [];
    for (const perm of store.permissions) {
      let card = cards.get(perm.id);
      if (!card) {
        card = createPermissionCard(store, perm);
        cards.set(perm.id, card);
      }
      nodes.push(card);
    }
    setChildren(container, nodes);
  };

  sync();
  return { element: container, sync };
}
