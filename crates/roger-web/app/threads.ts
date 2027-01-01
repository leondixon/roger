import { createPermissionList } from "./cards";
import { el, setChildren } from "./dom";
import { openThread, type Store } from "./store";
import {
  isActiveStatus,
  isLiveStatus,
  needsAttentionStatus,
  statusLabel,
  type OrchTask,
  type OrchTaskStatus,
} from "./types";

function statusClass(status: OrchTaskStatus): string {
  if (needsAttentionStatus(status)) return "dot attention";
  if (isLiveStatus(status)) return "dot live";
  if (status === "completed" || status === "ready_to_ship") return "dot done";
  if (status === "failed") return "dot failed";
  return "dot idle";
}

function rank(task: OrchTask): number {
  if (needsAttentionStatus(task.status)) return 0;
  if (isActiveStatus(task.status)) return 1;
  if (task.status === "completed" || task.status === "cancelled") return 3;
  return 2;
}

function createRow(task: OrchTask, activity: string | undefined): HTMLButtonElement {
  const title = task.title && task.title.length > 0 ? task.title : (task.goal ?? "");
  const fallbackSummary = (task.latest_summary ?? "").split(/\r?\n/)[0] ?? "";
  const sub =
    (activity && activity.length > 0 ? activity : null) ??
    (task.current_activity && task.current_activity.length > 0 ? task.current_activity : null) ??
    fallbackSummary;

  return el(
    "button",
    {
      className: "thread-row",
      attrs: { type: "button" },
      dataset: { task: task.id },
      on: { click: () => openThread(task.id) },
    },
    el("span", { className: statusClass(task.status) }),
    el(
      "span",
      { className: "row-main" },
      el("span", { className: "row-title", text: title }),
      el("span", { className: "row-sub", text: sub }),
    ),
    el(
      "span",
      { className: "row-meta" },
      task.work_key ? el("span", { className: "key", text: task.work_key }) : null,
      el("span", { className: "status", text: statusLabel(task.status) }),
    ),
  );
}

export function mountThreadList(root: HTMLElement, store: Store): () => void {
  const header = el(
    "header",
    { className: "bar" },
    el("div", { className: "bar-title" }, el("div", { className: "title big", text: "Threads" })),
  );

  const errorLine = el("div", { className: "error-line", attrs: { role: "alert" } });
  const perms = createPermissionList(store);
  const emptyLine = el("div", { className: "empty", text: "No open threads" });
  const rowsSlot = el("div");

  const list = el("div", { className: "scroll list", id: "thread-list" }, errorLine, perms.element, emptyLine, rowsSlot);

  root.replaceChildren(header, list);

  const render = () => {
    if (store.error) {
      errorLine.textContent = store.error;
      errorLine.hidden = false;
    } else {
      errorLine.hidden = true;
    }

    perms.sync();

    const visible = store.tasks
      .filter((t) => !t.merged_at && t.status !== "cancelled")
      .slice()
      .sort((a, b) => rank(a) - rank(b));

    emptyLine.hidden = !(store.loaded && visible.length === 0);

    setChildren(
      rowsSlot,
      visible.map((task) => createRow(task, store.activity.get(task.id))),
    );
  };

  render();
  return store.subscribe(render);
}
