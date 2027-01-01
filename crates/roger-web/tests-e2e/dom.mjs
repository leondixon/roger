import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, devices, webkit } from "playwright";
import { WebSocketServer } from "ws";
import { serveShell } from "./shell.mjs";

const profile = devices["iPhone 14 Pro"];
// why: Playwright 1.42 WebKit hangs opening a page with isMobile on current macOS; touch, viewport and scale still apply.
const phone = { ...profile, isMobile: false };
const here = fileURLToPath(new URL(".", import.meta.url));
const root = resolve(here, "../../..");
const webDir = process.env.ROGER_WEB_DIR || join(root, "target/web");
const outDir = join(root, "target/web-check");
const engine = process.env.ROGER_E2E_ENGINE === "chromium" ? chromium : webkit;

const failures = [];
const check = (ok, message) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${message}`);
  if (!ok) failures.push(message);
};
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const until = async (test, what, timeout = 8000) => {
  const deadline = Date.now() + timeout;
  while (!(await test())) {
    if (Date.now() > deadline) {
      check(false, what);
      return false;
    }
    await sleep(25);
  }
  check(true, what);
  return true;
};

const task = (id, title, status, extra = {}) => ({
  id,
  title,
  status,
  latest_summary: `${title} summary`,
  ...extra,
});
const tasks = [
  task("t-done", "Old merged work", "completed", { merged_at: "2026-12-31T00:00:00Z" }),
  task("t1", "Port the phone app", "needs_decision", { work_key: "ROGR-1" }),
  task("t2", "Fix the build", "running", { current_activity: "Running cargo test" }),
];
const messages = Array.from({ length: 24 }, (_, i) => ({
  id: `m${i}`,
  task_id: "t1",
  role: i % 2 ? "assistant" : "user",
  content: i % 2
    ? `Reply ${i}.\n\n- a bullet with \`code\`\n- another **bold** one\n\n<img src=x onerror="window.__xss=1">\n\n\`\`\`rust\nfn main() {}\n\`\`\``
    : `Question ${i}: could you check this?`,
  tool_calls: i % 2 ? [{ id: `c${i}` }] : [],
  created_at: "2027-01-01T00:00:00Z",
}));
const decisions = [
  {
    id: "d-plan",
    task_id: "t1",
    kind: "plan",
    title: "Plan: DOM phone app",
    summary: "Build the **thread view** first.",
    status: "pending",
    questions: [
      {
        id: "q1",
        prompt: "Which framework?",
        section_heading: "Design",
        options: [
          { id: "leptos", label: "Leptos", recommended: true },
          { id: "yew", label: "Yew" },
        ],
      },
    ],
  },
  {
    id: "d-pick",
    task_id: "t1",
    kind: "decision",
    title: "Which branch?",
    question: "Pick the base branch.",
    status: "pending",
    options: [
      { id: "main", label: "main", recommended: true },
      { id: "dev", label: "dev" },
    ],
  },
];
const artifacts = [
  { id: "a1", task_id: "t1", decision_id: "d-plan", kind: "spec", title: "Spec", content: "## Overview\n\nRender real DOM." },
];
let permissions = [
  {
    id: "perm-1",
    chat_id: "c1",
    title: "Run rm -rf target",
    kind: "execute",
    options: [
      { option_id: "allow", name: "Allow once", kind: "allow_once" },
      { option_id: "reject", name: "Reject", kind: "reject_once" },
    ],
  },
];

const posts = [];
const json = (res, status, body) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(body));
const readBody = (req) =>
  new Promise((ok) => {
    let data = "";
    req.on("data", (chunk) => (data += chunk));
    req.on("end", () => ok(data ? JSON.parse(data) : null));
  });

const server = serveShell(webDir, (url, res) => {
  const req = res.req;
  const path = url.pathname;
  if (!path.startsWith("/api/")) return false;
  if (req.method === "POST") {
    readBody(req).then((body) => {
      posts.push({ path, body });
      if (path === "/api/orchestrator/tasks/t1/send") {
        messages.push({ id: `m${messages.length}`, task_id: "t1", role: "user", content: body.content });
      }
      if (path.startsWith("/api/permissions/")) permissions = [];
      if (path.startsWith("/api/orchestrator/decisions/")) {
        const id = decodeURIComponent(path.split("/")[4]);
        decisions.find((d) => d.id === id).status = "resolved";
      }
      json(res, 200, { ok: true });
    });
    return true;
  }
  if (path === "/api/devices/me") return json(res, 200, { id: "dev" }), true;
  if (path === "/api/orchestrator/tasks") return json(res, 200, { tasks }), true;
  if (path === "/api/orchestrator/tasks/t1") {
    return json(res, 200, { task: tasks[1], messages, decisions, artifacts }), true;
  }
  if (path.startsWith("/api/orchestrator/tasks/")) {
    const id = decodeURIComponent(path.split("/")[4]);
    return json(res, 200, { task: tasks.find((t) => t.id === id), messages: [], decisions: [], artifacts: [] }), true;
  }
  if (path === "/api/permissions") return json(res, 200, permissions), true;
  res.writeHead(404).end();
  return true;
});
const hub = new WebSocketServer({ noServer: true });
const sockets = [];
server.on("upgrade", (req, socket, head) => {
  hub.handleUpgrade(req, socket, head, (ws) => {
    ws.path = new URL(req.url, "http://x").pathname;
    sockets.push(ws);
  });
});
const broadcast = (event) => {
  for (const ws of sockets) if (ws.path === "/api/ws") ws.send(JSON.stringify(event));
};
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const base = `http://127.0.0.1:${server.address().port}/m/`;

await mkdir(outDir, { recursive: true });
const browser = await engine.launch({ headless: true });
const context = await browser.newContext(phone);
const page = await context.newPage();
const errors = [];
page.on("console", (m) => {
  if (m.type() === "error") errors.push(m.text());
});
page.on("pageerror", (e) => errors.push(String(e)));

try {
  await page.goto(base);
  await until(() => page.locator(".thread-row").count().then((n) => n === 2), "the thread list shows open threads and hides merged ones");
  const order = await page.$$eval(".thread-row", (rows) => rows.map((r) => r.dataset.task));
  check(order[0] === "t1", `a thread that needs you comes first (${order.join(", ")})`);
  check(await page.locator("canvas").count() === 0, "the DOM app replaces the canvas");
  await until(() => page.locator('[data-permission="perm-1"]').isVisible(), "a pending permission shows as a card on the thread list");
  await until(() => Promise.resolve(sockets.some((s) => s.path === "/api/ws")), "the app listens on the event socket");
  await writeFile(join(outDir, "dom-threads.png"), await page.screenshot());

  broadcast({ type: "orchestrator:event", payload: { kind: "task_progress", task_id: "t2", activity: "Linting" } });
  await until(() => page.locator('[data-task="t2"] .row-sub').textContent().then((t) => t === "Linting"), "live progress updates a row");

  await page.click('[data-task="t1"]');
  await until(() => page.locator(".msg").count().then((n) => n === messages.length), "opening a thread shows its messages");
  check(page.url().endsWith("#/t/t1"), "the open thread is in the URL, so Back works");
  await sleep(300);
  const scroll = await page.$eval("#messages", (el) => ({
    scrollable: el.scrollHeight > el.clientHeight,
    overflow: getComputedStyle(el).overflowY,
  }));
  check(scroll.scrollable && scroll.overflow === "auto", "the message list scrolls natively");
  await writeFile(join(outDir, "dom-thread.png"), await page.screenshot());

  const selectable = await page.$eval(".msg.agent .bubble", (el) => getComputedStyle(el).webkitUserSelect || getComputedStyle(el).userSelect);
  check(selectable !== "none", `message text is selectable (${selectable})`);

  const input = page.locator("#composer-input");
  const attrs = await input.evaluate((el) => ({
    autocorrect: el.getAttribute("autocorrect"),
    autocapitalize: el.getAttribute("autocapitalize"),
    spellcheck: el.spellcheck,
    size: parseFloat(getComputedStyle(el).fontSize),
  }));
  check(attrs.autocorrect === "on" && attrs.autocapitalize === "sentences" && attrs.spellcheck, `the composer has autocorrect, capitals and spellcheck on (${JSON.stringify(attrs)})`);
  check(attrs.size >= 16, "the composer text is 16px, so iOS does not zoom in on focus");

  await input.tap();
  await page.keyboard.type("Hello from the phone");
  await page.click("#composer-send");
  await until(
    () => Promise.resolve(posts.some((p) => p.path === "/api/orchestrator/tasks/t1/send" && p.body.content === "Hello from the phone")),
    "sending posts the message to the thread",
  );
  check((await input.inputValue()) === "", "the composer clears after sending");
  await until(() => page.locator(".msg.user").last().textContent().then((t) => t.includes("Hello from the phone")), "the sent message shows in the list");
  const atBottom = await page.$eval("#messages", (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 4);
  check(atBottom, "the list follows the newest message");

  messages.push({ id: "reply", task_id: "t1", role: "assistant", content: "Live reply arrived" });
  broadcast({ type: "orchestrator:event", payload: { kind: "task_turn_finished", task_id: "t1" } });
  await until(() => page.locator(".msg.agent").last().textContent().then((t) => t.includes("Live reply arrived")), "a reply pushed over the socket appears");

  await page.setViewportSize({ width: phone.viewport.width, height: 420 });
  await sleep(300);
  const fits = await page.evaluate(() => {
    const box = document.querySelector(".composer").getBoundingClientRect();
    const vv = window.visualViewport;
    return { bottom: box.bottom, height: vv ? vv.height : innerHeight };
  });
  check(fits.bottom <= fits.height + 1, `the composer stays inside a keyboard-shrunk viewport (${fits.bottom} <= ${fits.height})`);
  await writeFile(join(outDir, "dom-keyboard.png"), await page.screenshot());
  await page.setViewportSize(phone.viewport);

  const plan = page.locator('[data-decision="d-plan"]');
  await plan.scrollIntoViewIfNeeded();
  check(await plan.locator("details.spec").count() === 1, "the plan card carries its spec");
  await writeFile(join(outDir, "dom-cards.png"), await page.screenshot());
  await plan.locator(".choice", { hasText: "Leptos" }).click();
  await plan.locator("button", { hasText: "Approve" }).click();
  await until(() => Promise.resolve(posts.some((p) => p.path === "/api/orchestrator/decisions/d-plan/resolve")), "approving the plan resolves it");
  const planBody = posts.find((p) => p.path === "/api/orchestrator/decisions/d-plan/resolve").body;
  check(planBody.action === "approve" && planBody.answer.includes("Answer: Leptos") && planBody.answer.includes("[Section: Design]"), "the plan answer carries the picked option");

  const pick = page.locator('[data-decision="d-pick"]');
  await pick.locator(".choice", { hasText: "dev" }).click();
  await until(() => Promise.resolve(posts.some((p) => p.path === "/api/orchestrator/decisions/d-pick/resolve")), "choosing a decision option resolves it");
  const pickBody = posts.find((p) => p.path === "/api/orchestrator/decisions/d-pick/resolve").body;
  check(pickBody.option_id === "dev" && pickBody.answer === "dev", "the decision answer is the chosen option");
  await until(() => page.locator("[data-decision]").count().then((n) => n === 0), "resolved cards leave the thread");

  await page.locator('[data-permission="perm-1"] button', { hasText: "Allow once" }).click();
  await until(() => Promise.resolve(posts.some((p) => p.path === "/api/permissions/perm-1/respond")), "allowing a permission responds to it");
  const permBody = posts.find((p) => p.path === "/api/permissions/perm-1/respond").body;
  check(permBody.outcome === "selected" && permBody.option_id === "allow", "the permission reply names the option");
  await until(() => page.locator("[data-permission]").count().then((n) => n === 0), "the permission card goes away");

  await page.click(".back");
  await until(() => page.locator(".thread-row").count().then((n) => n === 2), "Back returns to the thread list");
  check(await page.locator("#open-canvas").count() === 0, "the PWA has no canvas toggle");

  const xss = await page.evaluate(() => Boolean(window.__xss));
  check(!xss, "markdown never injects executable HTML");

  const manifest = await (await fetch(`${base}manifest.webmanifest`)).json();
  check(manifest.start_url === "/m/" && manifest.scope === "/m/" && manifest.display === "standalone", "manifest is installable");
  const sw = await (await fetch(`${base}sw.js`)).text();
  check(!sw.includes("__BUILD_ID__") && !sw.includes("__SHELL_FILES__"), "service worker has generated build id and shell list");
  check(sw.includes("app.js") && !sw.includes(".wasm"), "service worker caches app.js and never caches wasm");

  const real = errors.filter((e) => !/WebSocket|Failed to load resource/.test(e));
  check(real.length === 0, `no console errors (${real.join(" | ")})`);
} catch (err) {
  check(false, String(err));
  await writeFile(join(outDir, "dom-failure.png"), await page.screenshot()).catch(() => {});
} finally {
  await browser.close();
  server.close();
  for (const ws of sockets) ws.terminate();
}

if (failures.length) {
  console.error(`\n${failures.length} check(s) failed`);
  process.exit(1);
}
console.log("\nall DOM checks passed");
