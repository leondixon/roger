import { spawn } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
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
const backend = spawn(backendBin, [], {
  env: {
    ...process.env,
    ROGER_DATA_DIR: dataDir,
    ROGER_PORT: String(port),
    ROGER_AUTH_TOKEN: master,
    ROGER_WEB_DIR: webDir,
    ROGER_DISABLE_PREWARM: "1",
  },
  stdio: ["ignore", "ignore", "pipe"],
});
let backendLog = "";
backend.stderr.on("data", (chunk) => (backendLog += chunk));

const origin = `http://localhost:${port}`;
const api = (path, init = {}) =>
  fetch(`${origin}${path}`, { ...init, headers: { Authorization: `Bearer ${master}`, ...(init.headers || {}) } });

let browser;
let page;
const errors = [];
const consoleLog = [];
try {
  for (let i = 0; i < 120; i++) {
    try {
      if ((await fetch(`${origin}/api/health`)).ok) break;
    } catch {}
    await sleep(250);
  }
  check((await fetch(`${origin}/api/health`)).ok, "scratch backend is up");
  check((await fetch(`${origin}/api/agents`)).status === 401, "API refuses requests without a token or device");

  const shell = await fetch(`${origin}/m/`);
  check(shell.ok && (shell.headers.get("content-security-policy") || "").includes("wasm-unsafe-eval"), "hub serves the PWA shell with its CSP");
  const wasm = await fetch(`${origin}/m/roger_web_bg.wasm`, { headers: { "Accept-Encoding": "gzip" } });
  check(wasm.headers.get("content-type") === "application/wasm", "wasm is served as application/wasm");

  const pairing = await (await api("/api/devices/pairings", { method: "POST" })).json();
  check(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/.test(pairing.code || ""), `hub token mints a pairing code (${pairing.code})`);

  browser = await engine.launch({ headless: true });
  const context = await browser.newContext(phone);
  page = await context.newPage();
  page.on("console", (m) => {
    consoleLog.push(`${m.type()}: ${m.text()}`);
    if (m.type() === "error" && !/Failed to load resource/.test(m.text())) errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(String(e)));
  const sockets = [];
  const apiPaths = new Set();
  page.on("websocket", (socket) => sockets.push(new URL(socket.url()).pathname));
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname.startsWith("/api/")) apiPaths.add(pathname);
  });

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
  backend.kill("SIGTERM");
  await sleep(300);
  await rm(dataDir, { recursive: true, force: true });
}

console.log(failures.length ? `${failures.length} check(s) failed` : "all checks passed");
process.exit(failures.length ? 1 : 0);
