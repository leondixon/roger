import { spawn } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { chromium, devices, webkit } from "playwright";
import { PNG } from "pngjs";

const profile = devices["iPhone 14 Pro"];
if (!profile) throw new Error("Playwright has no iPhone 14 Pro profile");
// why: WebKit never sends Secure cookies to http://localhost, so the device cookie needs Chromium here; Safari gets it over tailscale serve's HTTPS.
const engine = process.env.ROGER_E2E_ENGINE === "webkit" ? webkit : chromium;
const phone = engine === webkit ? { ...profile, isMobile: false } : profile;

const here = fileURLToPath(new URL(".", import.meta.url));
const root = resolve(here, "../../..");
const webDir = process.env.ROGER_WEB_DIR || join(root, "target/web");
const backendBin = process.env.ROGER_BACKEND_BIN || join(root, "target/debug/roger-backend");
const outDir = join(root, "target/web-check");
const master = `e2e-${Math.random().toString(36).slice(2)}${Date.now()}`;

const ROWS = [165, 205];

const failures = [];
const check = (ok, message) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${message}`);
  if (!ok) failures.push(message);
};
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const until = async (page, predicate, timeout = 15000) => {
  const deadline = Date.now() + timeout;
  while (!(await page.evaluate(predicate))) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${predicate}`);
    await sleep(100);
  }
};

const port = await new Promise((ok) => {
  const probe = createServer();
  probe.listen(0, "127.0.0.1", () => {
    const { port } = probe.address();
    probe.close(() => ok(port));
  });
});
if (port === 47821) throw new Error("refusing the user's Roger port");

const dataDir = await mkdtemp(join(tmpdir(), "roger-web-e2e-"));
const origin = `http://localhost:${port}`;
let backend;
let backendLog = "";
// why: usage meters and sign-in checks read the home folder, and the user's accounts are not test data.
const home = join(dataDir, "home");
await mkdir(home);
const startBackend = async () => {
  backend = spawn(backendBin, [], {
    env: {
      ...process.env,
      HOME: home,
      ROGER_DATA_DIR: dataDir,
      ROGER_PORT: String(port),
      ROGER_AUTH_TOKEN: master,
      ROGER_WEB_DIR: webDir,
      ROGER_DISABLE_PREWARM: "1",
    },
    stdio: ["ignore", "ignore", "pipe"],
  });
  backend.stderr.on("data", (chunk) => (backendLog += chunk));
  for (let i = 0; i < 120; i++) {
    try {
      if ((await fetch(`${origin}/api/health`)).ok) return;
    } catch {}
    await sleep(250);
  }
};
const stopBackend = () =>
  new Promise((ok) => {
    if (!backend || backend.exitCode !== null || backend.signalCode !== null) return ok();
    backend.once("exit", ok);
    backend.kill("SIGTERM");
  });
const seedThreads = () => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const insert = db.prepare(
    "INSERT INTO orch_tasks (id, title, goal, status, latest_summary, created_at, updated_at) VALUES (?, ?, ?, 'ready_to_ship', 'Done', ?, ?)",
  );
  for (const [id, title, at] of [
    ["otask_e2e_a", "Add a share button", "2026-12-28T10:00:00Z"],
    ["otask_e2e_b", "Fix the export", "2026-12-28T11:00:00Z"],
  ])
    insert.run(id, title, title, at, at);
  db.close();
};
const seedQuestions = () => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const at = "2026-12-28T12:00:00Z";
  // why: a question this long fills the card, so its footer sits at the bottom on every phone size.
  const question = "Which way should the till round a sale? ".repeat(40);
  const options = JSON.stringify([
    { id: "a", label: "Round once at the end of the sale", recommended: true },
    { id: "b", label: "Round every line", recommended: false },
  ]);
  for (const kind of ["plan", "decision"]) {
    db.prepare(
      "INSERT OR REPLACE INTO orch_tasks (id, title, goal, status, created_at, updated_at) VALUES (?, ?, ?, 'needs_decision', ?, ?)",
    ).run(`otask_e2e_${kind}`, `Round till totals ${kind}`, "Round till totals", at, at);
    db.prepare(
      "INSERT INTO orch_decisions (id, task_id, kind, title, question, options_json, status, created_at) VALUES (?, ?, ?, 'Round till totals', ?, ?, 'pending', ?)",
    ).run(`odec_e2e_${kind}`, `otask_e2e_${kind}`, kind, question, options, at);
  }
  db.close();
};
const seedLateThread = (id) => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const at = new Date().toISOString();
  db.prepare(
    "INSERT INTO orch_tasks (id, title, goal, status, latest_summary, created_at, updated_at) VALUES (?, ?, ?, 'ready_to_ship', 'Done', ?, ?)",
  ).run(`otask_e2e_${id}`, `Written ${id}`, "Late", at, at);
  db.close();
};
const askedCount = () => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const { count } = db.prepare("SELECT count(*) AS count FROM chat_messages WHERE content LIKE '%Add a guava%'").get();
  db.close();
  return count;
};
const clearThreads = () => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  db.exec("DELETE FROM orch_decisions; DELETE FROM orch_tasks;");
  db.close();
};
const questionStatus = (kind) => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const row = db.prepare("SELECT status FROM orch_decisions WHERE id = ?").get(`odec_e2e_${kind}`);
  db.close();
  return row?.status;
};
const api = (path, init = {}) =>
  fetch(`${origin}${path}`, { ...init, headers: { Authorization: `Bearer ${master}`, ...(init.headers || {}) } });

let browser;
let page;
const errors = [];
const consoleLog = [];
try {
  await startBackend();
  check((await fetch(`${origin}/api/health`)).ok, "scratch backend is up");
  check((await fetch(`${origin}/api/agents`)).status === 401, "API refuses requests without a token or device");

  const shell = await fetch(`${origin}/m/`);
  check(shell.ok && (shell.headers.get("content-security-policy") || "").includes("wasm-unsafe-eval"), "hub serves the PWA shell with its CSP");
  const wasm = await fetch(`${origin}/m/roger_web_bg.wasm`, { headers: { "Accept-Encoding": "gzip" } });
  check(wasm.headers.get("content-type") === "application/wasm", "wasm is served as application/wasm");

  const pairing = await (await api("/api/devices/pairings", { method: "POST" })).json();
  check(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/.test(pairing.code || ""), `hub token mints a pairing code (${pairing.code})`);

  browser = await engine.launch({ headless: true, executablePath: process.env.ROGER_E2E_BROWSER || undefined, args: engine === chromium ? ["--use-angle=metal", "--enable-gpu"] : [] });
  const context = await browser.newContext(phone);
  page = await context.newPage();
  page.on("console", (m) => {
    consoleLog.push(`${m.type()}: ${m.text()}`);
    if (m.type() === "error" && !/Failed to load resource|WebSocket connection/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
  const sockets = [];
  const apiPaths = new Set();
  page.on("websocket", (socket) => sockets.push(new URL(socket.url()).pathname));
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname.startsWith("/api/")) apiPaths.add(pathname);
  });

  await page.addInitScript(() => {
    let touching = false;
    addEventListener("touchend", () => (touching = true), true);
    addEventListener("touchend", () => (touching = false));
    const focus = HTMLTextAreaElement.prototype.focus;
    window.keyboardOpens = 0;
    HTMLTextAreaElement.prototype.focus = function (...args) {
      if (touching && document.activeElement !== this) window.keyboardOpens++;
      return focus.apply(this, args);
    };
  });

  await mkdir(outDir, { recursive: true });
  await page.goto(`${origin}/m/?canvas`);
  await page.waitForSelector("#pair-form", { timeout: 15000 });
  check(true, "an unpaired phone is asked for a code");
  await writeFile(join(outDir, "hub-pairing.png"), await page.screenshot());

  await page.evaluate(() => localStorage.setItem("roger.ui-prefs", "{}"));
  await page.reload();
  await page.waitForSelector("#pair-form", { timeout: 15000 });

  await page.fill("#pair-code", "ZZZZ-ZZZZ");
  await page.click("#pair-submit");
  await until(page, () => document.querySelector("#pair-error")?.textContent.length > 0);
  check(true, `a wrong code is refused (${await page.textContent("#pair-error")})`);

  await page.fill("#pair-code", pairing.code.toLowerCase().replace("-", ""));
  await page.fill("#pair-name", "E2E iPhone");
  await page.click("#pair-submit");
  await until(page, () => document.body.dataset.state === "running");
  check(true, "the right code pairs the phone");

  const cookies = await context.cookies();
  const device = cookies.find((c) => c.name === "roger_device");
  check(Boolean(device?.httpOnly && device?.secure) && device?.value.startsWith("rgd_"), "device token is an HttpOnly, Secure rgd_ cookie");

  await until(page, () => Number(document.querySelector("#roger-canvas")?.dataset.seq) > 0, 60000);
  await until(page, () => (document.querySelector("#roger-canvas")?.dataset.status || "").includes("Connected"), 30000);
  check(true, "the view socket connects and its first frame is drawn");
  console.log(`gpu backend: ${await page.getAttribute("#roger-canvas", "data-backend")}`);
  await sleep(800);
  const home = await page.screenshot();
  await writeFile(join(outDir, "hub-app.png"), home);
  const png = PNG.sync.read(home);
  const colors = new Set();
  for (let i = 0; i < png.data.length; i += 16) colors.add((png.data[i] << 16) | (png.data[i + 1] << 8) | png.data[i + 2]);
  check(colors.size > 30, `the app screen has real content (${colors.size} colours)`);

  const box = await page.locator("#roger-canvas").boundingBox();
  const tap = async (x, y) => {
    await page.touchscreen.tap(box.x + x, box.y + y);
    await sleep(500);
  };
  await tap(box.width - 50, 28);
  const threads = await page.screenshot();
  await writeFile(join(outDir, "hub-threads.png"), threads);
  check(!threads.equals(home), "tapping the close button dismisses the first-run sheet");
  await tap(box.width * 0.9, box.height - 28);
  const more = await page.screenshot();
  await writeFile(join(outDir, "hub-more.png"), more);
  check(!more.equals(threads), "tapping More opens it");
  await tap(box.width * 0.3, box.height - 28);
  const cards = await page.screenshot();
  await writeFile(join(outDir, "hub-cards.png"), cards);
  check(!cards.equals(more), "tapping Cards opens it");

  check(sockets.length === 1 && sockets[0] === "/api/view", `the page opens one view socket (${sockets.join(", ")})`);
  const allowed = new Set(["/api/view", "/api/devices/me", "/api/agents"]);
  const others = [...apiPaths].filter((path) => !allowed.has(path));
  check(others.length === 0, `the page calls no other API${others.length ? `: ${others.join(", ")}` : ""}`);
  check((await page.evaluate(() => localStorage.length)) === 0, "nothing is stored on the phone");

  await page.reload();
  await until(page, () => Number(document.querySelector("#roger-canvas")?.dataset.seq) > 0, 60000);
  let reloaded = await page.screenshot();
  for (let i = 0; i < 20 && !reloaded.equals(cards); i++) {
    await sleep(500);
    reloaded = await page.screenshot();
  }
  await writeFile(join(outDir, "hub-reloaded.png"), reloaded);
  check(reloaded.equals(cards), "a page reload returns to the same screen");

  const data = (name) => page.getAttribute("#roger-canvas", `data-${name}`);
  const waitFor = async (name, want, timeout = 15000) => {
    const deadline = Date.now() + timeout;
    const matches = (value) => (want instanceof RegExp ? want.test(value) : value === want);
    while (!matches(await data(name))) {
      if (Date.now() > deadline) return false;
      await sleep(100);
    }
    return true;
  };
  const connected = () =>
    until(page, () => (document.querySelector("#roger-canvas")?.dataset.status || "") === "Connected", 30000);

  await stopBackend();
  seedThreads();
  await startBackend();

  for (const [width, height] of [
    [390, 844],
    [320, 568],
  ]) {
    const size = `${width}x${height}`;
    const shoot = async (name) => writeFile(join(outDir, `hub-${size}-${name}.png`), await page.screenshot());
    await page.setViewportSize({ width, height });
    await page.reload();
    await connected();
    await sleep(1500);
    await shoot("threads");
    check((await data("tab")) === "threads", `${size}: the app opens on Threads`);

    const opened = [];
    for (const y of ROWS) {
      await page.touchscreen.tap(width * 0.1, height - 28);
      await waitFor("tab", "threads");
      await page.touchscreen.tap(width / 2, y);
      if (await waitFor("tab", "cards", 3000)) opened.push(await data("card"));
    }
    await shoot("card");
    check(
      opened.sort().join() === "otask_e2e_a,otask_e2e_b",
      `${size}: tapping each thread shows its own card (${opened.join() || "stayed on Threads"})`,
    );

    await stopBackend();
    await until(page, () => (document.querySelector("#roger-canvas")?.dataset.status || "") !== "Connected", 30000);
    await startBackend();
    await connected();
    await page.touchscreen.tap(width * 0.3, height - 28);
    check(await waitFor("card", /^otask_e2e_[ab]$/), `${size}: the app reads everything again after a hub restart`);
    let most = 0;
    for (let i = 0; i < 20; i++) {
      most = Math.max(most, Number(await data("notices")));
      await sleep(150);
    }
    await shoot("reconnected");
    check(most === 0, `${size}: reconnecting raises no error notice`);
    await page.touchscreen.tap(width * 0.1, height - 28);
    await waitFor("tab", "threads");
  }
  // why: the robots are animated and the heading changes shade, so only the strip of row text can be compared.
  const titles = (shot) => {
    const png = PNG.sync.read(shot);
    const scale = phone.deviceScaleFactor;
    const [x, y, width, height] = [44, 125, 180, 165].map((v) => v * scale);
    const strip = new PNG({ width, height });
    PNG.bitblt(png, strip, x, y, width, height, 0, 0);
    return strip.data;
  };
  const swipe = async (x, from, to) => {
    const cdp = await context.newCDPSession(page);
    const touch = (type, y) =>
      cdp.send("Input.dispatchTouchEvent", { type, touchPoints: y === null ? [] : [{ x, y }] });
    await touch("touchStart", from);
    for (let i = 1; i <= 12; i++) {
      await touch("touchMove", from + ((to - from) * i) / 12);
      await sleep(25);
    }
    await touch("touchEnd", null);
    await cdp.detach();
  };
  for (const [width, height] of [
    [390, 844],
    [320, 568],
  ]) {
    const size = `${width}x${height}`;
    const shoot = async (name) => {
      const png = await page.screenshot();
      await writeFile(join(outDir, `hub-${size}-${name}.png`), png);
      return png;
    };
    const press = async (x, y) => {
      await page.touchscreen.tap(x, y);
      await sleep(600);
    };
    await stopBackend();
    clearThreads();
    seedQuestions();
    await startBackend();
    await page.setViewportSize({ width, height });
    await page.reload();
    await connected();
    await sleep(2000);

    const before = await shoot("list-before-touch");
    await press(width / 2, height - 90);
    check(titles(before).equals(titles(await shoot("list-after-touch"))), `${size}: the first touch does not move the list`);

    if (engine === chromium) {
      // why: a touched row stays lit, so a touch on the empty part comes first.
      const list = async () => {
        await press(width / 2, height - 90);
        return titles(await page.screenshot());
      };
      const start = await list();
      // why: written behind the hub's back, so only a refresh can show it.
      seedLateThread("late_a");
      await swipe(width / 2, 150, 185);
      await sleep(1200);
      check(start.equals(await list()), `${size}: a short pull does not refresh`);
      await swipe(width / 2, 150, 320);
      await sleep(1500);
      const pulled = await list();
      check(!start.equals(pulled), `${size}: pulling the list down refreshes`);
      seedLateThread("late_b");
      await press(width - 34, 102);
      await sleep(1200);
      check(!pulled.equals(await list()), `${size}: the refresh button refreshes`);
    }

    const seen = [];
    for (let i = 0; i < 2; i++) {
      await waitFor("notices", "0");
      await press(width * 0.3, height - 28);
      const kind = (await data("card")).replace("otask_e2e_", "");
      seen.push(kind);
      await shoot(`question-${kind}`);
      await press(width - 28, 72);
      check(
        (await data("tab")) === "threads" && questionStatus(kind) === "pending",
        `${size}: the close button leaves the ${kind} waiting`,
      );
      await press(width * 0.3, height - 28);
      await press(62, height - 89);
      await shoot(`question-${kind}-asks`);
      check(questionStatus(kind) === "pending", `${size}: Dismiss on the ${kind} asks first`);
      await press(width - 163, height - 90);
      check(questionStatus(kind) === "pending", `${size}: Keep it leaves the ${kind} waiting`);
      await press(62, height - 89);
      await press(width - 77, height - 90);
      await sleep(1200);
      check(questionStatus(kind) !== "pending", `${size}: Close thread dismisses the ${kind} (${questionStatus(kind)})`);
    }
    check(seen.sort().join() === "decision,plan", `${size}: both question cards were tried (${seen.join()})`);

    await waitFor("notices", "0");
    await press(width * 0.1, height - 28);
    const opens = () => page.evaluate(() => window.keyboardOpens);
    const typing = () => page.evaluate(() => document.activeElement?.id === "roger-input");
    const opened = await opens();
    await press(width - 28, 22);
    check((await opens()) === opened + 1 && (await typing()), `${size}: tapping New thread opens the keyboard within the tap`);
    await page.evaluate(() => document.activeElement.blur());
    await press(width / 2, height - 110);
    check((await opens()) === opened + 1 && !(await typing()), `${size}: tapping outside the field leaves a closed keyboard closed`);
    await press(width / 2, 180);
    check((await opens()) === opened + 2 && (await typing()), `${size}: tapping the field opens a closed keyboard again`);
    await page.keyboard.type("Add a guava");
    await press(80, 453);
    await shoot("new-thread");
    const askedBefore = askedCount();
    await press(width / 2, height - 36);
    let started = false;
    for (let i = 0; i < 50 && !started; i++) {
      started = askedCount() > askedBefore;
      await sleep(100);
    }
    await shoot("started");
    check(started, `${size}: Start thread sends the goal with More options open`);
  }

  const listed = await (await api("/api/devices")).json();
  const paired = (listed.devices || []).find((d) => d.name === "E2E iPhone");
  check(Boolean(paired), "the hub lists the paired phone");
  const me = await page.evaluate(async () => (await fetch("/api/devices/me")).status);
  check(me === 200, "the phone can read its own device record");
  const denied = await page.evaluate(async () => (await fetch("/api/devices")).status);
  check(denied === 403, `the phone cannot list devices (${denied})`);
  const vault = await page.evaluate(async () => (await fetch("/api/workers")).status);
  check(vault === 403, `the phone cannot manage workers (${vault})`);

  const revoked = await api(`/api/devices/${paired.id}`, { method: "DELETE" });
  check(revoked.ok, "the hub token revokes the phone");
  await page.waitForSelector("#pair-form", { timeout: 30000 });
  check(true, "a revoked phone is asked to pair again without a manual reload");
  const after = await page.evaluate(async () => (await fetch("/api/devices/me")).status);
  check(after === 401, "a revoked phone is signed out");

  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.join(" | ")}` : ""}`);
} catch (err) {
  check(false, `unexpected error: ${err?.stack || err}`);
  if (page) console.log(`canvas status: ${await page.getAttribute("#roger-canvas", "data-status").catch(() => "?")}`);
  if (consoleLog.length) console.log(consoleLog.slice(-30).join("\n"));
  if (errors.length) console.log(`page errors: ${errors.join(" | ")}`);
  if (backendLog) console.log(backendLog.split("\n").slice(-20).join("\n"));
} finally {
  if (browser) await browser.close();
  await stopBackend();
  await rm(dataDir, { recursive: true, force: true });
}

console.log(failures.length ? `${failures.length} check(s) failed` : "all checks passed");
process.exit(failures.length ? 1 : 0);
