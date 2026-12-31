import { createServer } from "node:http";
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, devices, webkit } from "playwright";
import { PNG } from "pngjs";

const profile = devices["iPhone 14 Pro"];
if (!profile) throw new Error("Playwright has no iPhone 14 Pro profile");
// why: Playwright 1.42 WebKit hangs opening a page with isMobile on current macOS; touch, viewport and scale still apply.
const phone = { ...profile, isMobile: false };

const here = fileURLToPath(new URL(".", import.meta.url));
const root = resolve(here, "../../..");
const webDir = process.env.ROGER_WEB_DIR || join(root, "target/web");
const outDir = join(root, "target/web-check");
const engine = process.env.ROGER_E2E_ENGINE === "chromium" ? chromium : webkit;

const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".wasm": "application/wasm",
  ".png": "image/png",
  ".webmanifest": "application/manifest+json",
};

const server = createServer(async (req, res) => {
  const url = new URL(req.url, "http://localhost");
  if (!url.pathname.startsWith("/m/")) {
    res.writeHead(404).end();
    return;
  }
  const rel = normalize(url.pathname.slice(3) || "index.html").replace(/^(\.\.[/\\])+/, "");
  try {
    const body = await readFile(join(webDir, rel === "" || rel.endsWith("/") ? rel + "index.html" : rel));
    res.writeHead(200, { "content-type": types[extname(rel)] || "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const base = `http://127.0.0.1:${server.address().port}/m/`;

const failures = [];
const check = (ok, message) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${message}`);
  if (!ok) failures.push(message);
};

const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
const browser = await engine.launch({ headless: true });
const context = await browser.newContext(phone);
const page = await context.newPage();
const errors = [];
page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
page.on("pageerror", (e) => errors.push(String(e)));

const canvas = page.locator("#roger-canvas");
const status = async () => (await canvas.getAttribute("data-status")) || "";
const field = async (name) => Number(((await status()).match(new RegExp(`${name}=(\\d+)`)) || [])[1]);

await page.goto(`${base}?test-frame`);
await page.waitForFunction(() => Number(document.querySelector("#roger-canvas")?.dataset.frames) > 0, null, {
  timeout: 30000,
});
await sleep(300);
const backend = await canvas.getAttribute("data-backend");
console.log(`gpu backend: ${backend}`);
check(Boolean(backend), "renderer reports a backend");

await mkdir(outDir, { recursive: true });
const shot = await page.screenshot();
await writeFile(join(outDir, "iphone.png"), shot);
const png = PNG.sync.read(shot);
const colors = new Set();
let bright = 0;
for (let i = 0; i < png.data.length; i += 4) {
  colors.add((png.data[i] << 16) | (png.data[i + 1] << 8) | png.data[i + 2]);
  if (png.data[i] > 200 && png.data[i + 1] > 200 && png.data[i + 2] > 200) bright++;
}
check(colors.size > 20, `screenshot has varied content (${colors.size} colours)`);
check(bright > 300, `screenshot has light text pixels (${bright})`);

const box = await canvas.boundingBox();
const point = { x: box.x + 60, y: box.y + 128 };
const swipe = async (steps, dy, gapMs, holdMs = 0) => {
  const fire = (type, y) =>
    page.evaluate(
      ([type, x, y]) =>
        document.querySelector("#roger-canvas").dispatchEvent(
          new PointerEvent(type, { pointerId: 7, pointerType: "touch", isPrimary: true, clientX: x, clientY: y, bubbles: true }),
        ),
      [type, point.x, y],
    );
  await fire("pointerdown", point.y);
  if (holdMs) await sleep(holdMs);
  for (let i = 1; i <= steps; i++) {
    await fire("pointermove", point.y - (dy * i) / steps);
    await sleep(gapMs);
  }
  await fire("pointerup", point.y - dy);
};

const before = await field("taps");
await swipe(0, 0, 0);
await sleep(200);
check((await field("taps")) === before + 1, `tap increments taps (${await status()})`);

const scrollBefore = await field("scroll");
await swipe(10, 300, 16);
await sleep(30);
const scrollAfterRelease = await field("scroll");
check(scrollAfterRelease > scrollBefore + 100, `pan scrolls the list (${scrollBefore} -> ${scrollAfterRelease})`);
await sleep(700);
const scrollSettled = await field("scroll");
check(scrollSettled > scrollAfterRelease, `momentum keeps scrolling after release (${scrollAfterRelease} -> ${scrollSettled})`);

const contextBefore = await field("context");
await swipe(0, 0, 0, 650);
await sleep(100);
check((await field("context")) === contextBefore + 1, `long press fires the context action (${await status()})`);

const wheelBefore = await field("scroll");
await page.evaluate(() =>
  document.querySelector("#roger-canvas").dispatchEvent(new WheelEvent("wheel", { deltaY: 120, bubbles: true, cancelable: true })),
);
await sleep(100);
check((await field("scroll")) > wheelBefore, "wheel scrolls the list");

const after = await page.screenshot();
await writeFile(join(outDir, "iphone-after.png"), after);
check(!after.equals(shot), "frame changed after interaction");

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
await page.goto(`${base}?demo`);
await page.waitForFunction(() => Number(document.querySelector("#roger-canvas")?.dataset.frames) > 0, null, {
  timeout: 30000,
});
await sleep(500);
const opens = () => page.evaluate(() => window.keyboardOpens);
const typing = () => page.evaluate(() => document.activeElement?.id === "roger-input");
await page.touchscreen.tap(box.x + box.width - 28, box.y + 22);
await sleep(600);
await writeFile(join(outDir, "new-thread.png"), await page.screenshot());
check((await opens()) === 1 && (await typing()), "tapping New thread opens the keyboard within the tap");
await page.evaluate(() => document.activeElement.blur());
await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height - 110);
await sleep(300);
check((await opens()) === 1, "tapping outside the field leaves a closed keyboard closed");
await page.touchscreen.tap(box.x + box.width / 2, box.y + 180);
await sleep(300);
check((await opens()) === 2 && (await typing()), "tapping the field opens a closed keyboard again");

check(errors.length === 0, `no console errors${errors.length ? `: ${errors.join(" | ")}` : ""}`);

const manifest = await (await fetch(`${base}manifest.webmanifest`)).json();
check(manifest.start_url === "/m/" && manifest.scope === "/m/" && manifest.display === "standalone", "manifest is installable");
const sw = await (await fetch(`${base}sw.js`)).text();
check(!sw.includes("__BUILD_ID__"), "service worker has a build id");

await browser.close();
server.close();
console.log(failures.length ? `${failures.length} check(s) failed` : "all checks passed");
process.exit(failures.length ? 1 : 0);
