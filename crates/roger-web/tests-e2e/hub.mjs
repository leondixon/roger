import { spawn } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { chromium, devices, webkit } from "playwright";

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

const failures = [];
const check = (ok, message) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${message}`);
  if (!ok) failures.push(message);
};
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const until = async (predicate, what, timeout = 15000) => {
  const deadline = Date.now() + timeout;
  while (!(await predicate())) {
    if (Date.now() > deadline) {
      check(false, what);
      return false;
    }
    await sleep(50);
  }
  check(true, what);
  return true;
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

const seedData = () => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const at = "2026-12-28T12:00:00Z";
  db.prepare(
    "INSERT INTO orch_tasks (id, title, goal, status, latest_summary, created_at, updated_at) VALUES (?, ?, ?, 'needs_decision', 'Needs input', ?, ?)",
  ).run("otask_e2e_a", "Add a share button", "Add a share button", at, at);
  db.prepare(
    "INSERT INTO orch_tasks (id, title, goal, status, latest_summary, created_at, updated_at) VALUES (?, ?, ?, 'ready_to_ship', 'Done', ?, ?)",
  ).run("otask_e2e_b", "Fix the export", "Fix the export", at, at);
  db.prepare(
    "INSERT INTO orch_decisions (id, task_id, kind, title, question, options_json, status, created_at) VALUES (?, ?, 'decision', 'Pick branch', 'Which branch?', ?, 'pending', ?)",
  ).run(
    "odec_e2e_a",
    "otask_e2e_a",
    JSON.stringify([
      { id: "main", label: "main", recommended: true },
      { id: "dev", label: "dev", recommended: false },
    ]),
    at,
  );
  db.close();
};

const decisionStatus = (id) => {
  const db = new DatabaseSync(join(dataDir, "clankers.db"));
  const row = db.prepare("SELECT status FROM orch_decisions WHERE id = ?").get(id);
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
  check(shell.ok && (shell.headers.get("content-security-policy") || "").includes("script-src 'self'"), "hub serves the PWA shell with its CSP");
  const bundle = await fetch(`${origin}/m/app.js`, { headers: { "Accept-Encoding": "gzip" } });
  check(bundle.ok, "hub serves app.js");

  const pairing = await (await api("/api/devices/pairings", { method: "POST" })).json();
  check(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/.test(pairing.code || ""), `hub token mints a pairing code (${pairing.code})`);

  browser = await engine.launch({ headless: true, executablePath: process.env.ROGER_E2E_BROWSER || undefined });
  const context = await browser.newContext(phone);
  page = await context.newPage();
  page.on("console", (m) => {
    consoleLog.push(`${m.type()}: ${m.text()}`);
    if (m.type() === "error" && !/Failed to load resource|WebSocket connection/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));

  await mkdir(outDir, { recursive: true });
  await page.goto(`${origin}/m/`);
  await page.waitForSelector("#pair-form", { timeout: 15000 });
  check(true, "an unpaired phone is asked for a code");
  await writeFile(join(outDir, "hub-pairing.png"), await page.screenshot());

  await page.evaluate(() => localStorage.setItem("roger.ui-prefs", "{}"));
  await page.reload();
  await page.waitForSelector("#pair-form", { timeout: 15000 });

  await page.fill("#pair-code", "ZZZZ-ZZZZ");
  await page.click("#pair-submit");
  await until(() => page.locator("#pair-error").textContent().then((t) => Boolean(t && t.length > 0)), "a wrong code is refused");

  await page.fill("#pair-code", pairing.code.toLowerCase().replace("-", ""));
  await page.fill("#pair-name", "E2E iPhone");
  await page.click("#pair-submit");
  await until(() => page.evaluate(() => document.body.dataset.state === "running"), "the right code pairs the phone");

  const cookies = await context.cookies();
  const device = cookies.find((c) => c.name === "roger_device");
  check(Boolean(device?.httpOnly && device?.secure) && device?.value.startsWith("rgd_"), "device token is an HttpOnly, Secure rgd_ cookie");
  check((await page.evaluate(() => localStorage.length)) === 0, "old localStorage prefs are cleared");

  await stopBackend();
  seedData();
  await startBackend();

  await page.reload();
  await until(() => page.locator(".thread-row").count().then((n) => n === 2), "seeded threads appear in the thread list");
  await writeFile(join(outDir, "hub-threads.png"), await page.screenshot());

  await page.click('[data-task="otask_e2e_a"]');
  await until(() => page.locator('[data-decision="odec_e2e_a"]').isVisible(), "opening a thread shows its pending decision card");
  await page.locator('[data-decision="odec_e2e_a"] .choice', { hasText: "dev" }).click();
  await until(() => Promise.resolve(decisionStatus("odec_e2e_a") === "resolved"), "choosing a decision option resolves it in the hub");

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
  if (consoleLog.length) console.log(consoleLog.slice(-30).join("\n"));
  if (errors.length) console.log(`page errors: ${errors.join(" | ")}`);
  if (backendLog) console.log(backendLog.split("\n").slice(-20).join("\n"));
} finally {
  if (browser) await browser.close();
  await stopBackend();
  await rm(dataDir, { recursive: true, force: true });
}

console.log(failures.length ? `${failures.length} check(s) failed` : "all hub checks passed");
process.exit(failures.length ? 1 : 0);
