import { readFileSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";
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
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await sleep(20);
  }
  check(true, what);
};

const varint = (value) => {
  const bytes = [];
  for (; value > 127; value = Math.floor(value / 128)) bytes.push((value % 128) | 128);
  return Buffer.from([...bytes, value]);
};
const f32 = (...values) => {
  const out = Buffer.alloc(values.length * 4);
  values.forEach((value, i) => out.writeFloatLE(value, i * 4));
  return out;
};
const text = (value) => Buffer.concat([varint(Buffer.byteLength(value)), Buffer.from(value)]);
const list = (items) => Buffer.concat([varint(items.length), ...items]);
const option = (value) => (value ? Buffer.concat([Buffer.from([1]), value]) : Buffer.from([0]));
const pack = (...parts) => deflateRawSync(Buffer.concat(parts));

const box = (x, y, w, h, r, g, b) =>
  Buffer.concat([varint(0), f32(x, y, w, h), f32(8, 8, 8, 8), f32(r, g, b, 1), Buffer.from([0, 0])]);
const page0 = [box(20, 60, 200, 80, 0.2, 0.8, 0.4), box(20, 200, 200, 40, 0.9, 0.9, 0.9)];
const field = [20, 200, 200, 40];
let seq = 0;
const frame = ({ head = 0, tail = 0, commands = page0, surfaces = [], caret = null } = {}) =>
  pack(
    varint(1),
    varint(++seq),
    f32(0.1, 0.1, 0.3, 1),
    varint(head),
    varint(tail),
    list(commands),
    list(
      surfaces.map(({ id, html }) =>
        Buffer.concat([
          text(id),
          option(html && Buffer.concat([varint(0), text(html)])),
          f32(20, 300, 200, 100),
          f32(20, 300, 200, 100),
          f32(6),
        ]),
      ),
    ),
    option(caret && f32(...caret)),
    list([f32(...field)]),
    text("Connected"),
    text("threads"),
    text(""),
    varint(0),
  );
const same = (extra = {}) => frame({ head: page0.length, commands: [], ...extra });

const kinds = ["Hello", "Resize", "Input", "Painted"];
const names = ["Move", "Down", "Up", "Leave", "Scroll", "PanStart", "PanEnd", "Text", "Key", "Ime"];
names[14] = "Seen";
const sizes = { Move: 8, Down: 13, Up: 9, Leave: 0, Scroll: 13, PanStart: 8, PanEnd: 1, Seen: 1 };
const parse = (bytes) => {
  let at = 0;
  const number = () => {
    let value = 0;
    for (let scale = 1; ; scale *= 128) {
      const byte = bytes[at++];
      value += (byte & 127) * scale;
      if (byte < 128) return value;
    }
  };
  const kind = kinds[number()];
  if (kind === "Hello") return { kind, version: number(), width: bytes.readFloatLE(at), height: bytes.readFloatLE(at + 4) };
  if (kind === "Resize") return { kind, width: bytes.readFloatLE(at), height: bytes.readFloatLE(at + 4) };
  if (kind === "Painted") return { kind, seq: number() };
  const events = [];
  for (let left = number(); left > 0; left--) {
    const name = names[number()];
    const event = { name };
    if (name === "Text") {
      const length = number();
      event.text = bytes.subarray(at, at + length).toString();
      at += length;
    } else if (name === "Key" || name === "Ime") {
      events.push(event);
      break;
    } else {
      if (name === "Scroll") event.dy = bytes.readFloatLE(at + 4);
      if (name === "Seen") event.visible = bytes[at] === 1;
      at += sizes[name];
    }
    events.push(event);
  }
  return { kind, events };
};

const signedIn = { value: true };
const accepting = { value: true };
const paths = new Set();
const build = { value: "" };
const server = serveShell(webDir, (url, res) => {
  if (url.pathname === "/m/sw.js" && build.value) {
    const worker = readFileSync(join(webDir, "sw.js"), "utf8").replace(/BUILD_ID = "[^"]*"/, `BUILD_ID = "${build.value}"`);
    res.writeHead(200, { "content-type": "text/javascript" }).end(worker);
    return true;
  }
  if (!url.pathname.startsWith("/api/")) return false;
  paths.add(url.pathname);
  res.writeHead(signedIn.value ? 200 : 401, { "content-type": "application/json" }).end("{}");
  return true;
});
const hub = new WebSocketServer({ noServer: true });
const sockets = [];
server.on("upgrade", (req, socket, head) => {
  if (!accepting.value || !signedIn.value) {
    socket.end("HTTP/1.1 401 Unauthorized\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
    return;
  }
  hub.handleUpgrade(req, socket, head, (ws) => {
    ws.path = req.url;
    ws.got = [];
    ws.on("message", (data) => ws.got.push(parse(data)));
    sockets.push(ws);
  });
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const base = `http://127.0.0.1:${server.address().port}/m/`;

const browser = await engine.launch({ headless: true });
const context = await browser.newContext(phone);
const page = await context.newPage();
const errors = [];
let loads = 0;
page.on("console", (m) => m.type() === "error" && !/Failed to load|WebSocket/.test(m.text()) && errors.push(m.text()));
page.on("pageerror", (e) => errors.push(String(e)));
page.on("load", () => loads++);

const canvas = page.locator("#roger-canvas");
const data = (name) => canvas.getAttribute(`data-${name}`);
const focused = () => page.evaluate(() => document.activeElement?.id || "");
const inputs = (ws) => ws.got.filter((m) => m.kind === "Input");
const last = () => sockets[sockets.length - 1];
const drawn = (ws, what) => {
  const want = seq;
  return until(async () => ws.got.some((m) => m.kind === "Painted" && m.seq === want) && (await data("seq")) === String(want), what);
};
const nextSocket = async (count, what) => {
  await until(() => sockets.length === count + 1 && last().got.some((m) => m.kind === "Hello"), what);
  return last();
};
const touch = (steps) =>
  page.evaluate((steps) => {
    const target = document.querySelector("#roger-canvas");
    const origin = target.getBoundingClientRect();
    for (const [type, x, y] of steps) {
      target.dispatchEvent(
        new PointerEvent(type, { pointerId: 7, pointerType: "touch", clientX: origin.left + x, clientY: origin.top + y, bubbles: true }),
      );
      if (type === "pointerup") target.dispatchEvent(new Event("touchend", { bubbles: true, cancelable: true }));
    }
    return document.activeElement?.id || "";
  }, steps);

try {
  await mkdir(outDir, { recursive: true });
  await page.goto(`${base}manifest.webmanifest`);
  await page.evaluate(() => localStorage.setItem("roger.ui-prefs", "{}"));
  await page.goto(`${base}?demo`);
  let ws = await nextSocket(0, "the page opens a view socket and says hello");
  const size = await canvas.boundingBox();
  const hello = ws.got[0];
  check(ws.path === "/api/view?demo=1", `?demo asks the server for the demo (${ws.path})`);
  check(hello.version === 1 && Math.abs(hello.width - size.width) < 1 && Math.abs(hello.height - size.height) < 1, "hello has the wire version and the viewport");
  check((await data("status")) === "Reconnecting", "no frame yet: the status is Reconnecting");
  check((await page.evaluate(() => localStorage.length)) === 0, "the old prefs are removed and nothing is stored");

  ws.send(frame());
  await drawn(ws, "a frame is drawn and acknowledged");
  check((await data("status")) === "Connected", "the canvas shows the frame's status");
  const first = await page.screenshot();
  await writeFile(join(outDir, "view.png"), first);
  // why: headless engines report no safe-area insets, so a phone's 34px home indicator is stood in for by hand.
  const inset = await page.evaluate(() => {
    const style = document.createElement("style");
    style.id = "fake-inset";
    style.textContent = "#roger-canvas { margin-bottom: 34px; }";
    document.head.append(style);
    window.dispatchEvent(new Event("resize"));
    return innerHeight;
  });
  await until(() => ws.got.some((m) => m.kind === "Resize" && Math.abs(m.height - (inset - 34)) < 1), "the app lays out above the home indicator");
  const filled = await canvas.boundingBox();
  check(Math.abs(filled.y + filled.height - inset) < 1, `the canvas reaches the bottom of the screen (band ${inset - filled.y - filled.height}px)`);
  await page.evaluate(() => {
    document.getElementById("fake-inset").remove();
    window.dispatchEvent(new Event("resize"));
  });
  await until(() => ws.got.some((m) => m.kind === "Resize" && Math.abs(m.height - inset) < 1), "the app lays out to the bottom without an inset");
  await drawn(ws, "the frame is redrawn after the inset goes");
  const frames = await data("frames");
  await touch([["pointerdown", 100, 100]]);
  await sleep(400);
  check((await data("frames")) === frames, "nothing is redrawn while nothing changes");
  await touch([["pointercancel", 100, 100]]);

  ws.send(frame({ head: 1, commands: [box(20, 200, 200, 40, 0.9, 0.2, 0.2)] }));
  await drawn(ws, "a patch is applied to the frame before it");
  check(!(await page.screenshot()).equals(first), "the patch changed the picture");
  ws.send(frame({ head: 1, commands: [page0[1]] }));
  await drawn(ws, "the picture goes back");

  let before = inputs(ws).length;
  await touch([["pointerdown", 100, 100], ["pointerup", 100, 100]]);
  await until(() => inputs(ws).length > before, "a tap is sent");
  check(inputs(ws)[before].events.map((e) => e.name).join() === "Move,Down,Up", "a tap is one message");
  check((await focused()) !== "roger-input", "a tap outside the text fields does not raise the keyboard");

  before = inputs(ws).length;
  await touch([["pointerdown", 100, 140], ...[120, 110, 100, 90].map((y) => ["pointermove", 100, y]), ["pointercancel", 100, 90]]);
  await until(() => inputs(ws).length > before, "a pan is sent");
  await sleep(100);
  const pan = inputs(ws).slice(before);
  const dy = pan.flatMap((m) => m.events).reduce((sum, e) => sum + (e.dy || 0), 0);
  check(pan.length === 1 && dy === 50, `a pan is batched per frame and loses nothing (${pan.length} message, ${dy}px)`);

  check((await touch([["pointerdown", 100, 220], ["pointerup", 100, 220]])) === "roger-input", "tapping a text field focuses the input inside the tap");
  ws.send(same());
  await drawn(ws, "a frame that was on its way is drawn");
  check((await focused()) === "roger-input", "that frame does not close the keyboard");
  ws.send(same({ caret: [60, 205, 2, 30] }));
  await drawn(ws, "a frame with the caret is drawn");
  const caretLeft = await page.evaluate(() => document.querySelector("#roger-input").getBoundingClientRect().left);
  check(Math.abs(caretLeft - size.x - 60) < 1, `the input sits at the caret (${caretLeft})`);
  before = inputs(ws).length;
  await page.keyboard.type("h");
  await until(() => inputs(ws).slice(before).some((m) => m.events.some((e) => e.text === "h")), "typing is sent");
  ws.send(same());
  await until(async () => (await focused()) !== "roger-input", "a frame without a caret closes the keyboard");
  await touch([["pointerdown", 100, 220], ["pointerup", 100, 220]]);
  await until(async () => (await focused()) !== "roger-input", "the keyboard closes when the server never shows a caret");

  ws.send(same({ surfaces: [{ id: "a", html: "<p>hello</p>" }] }));
  await drawn(ws, "a frame with a surface is drawn");
  const mark = () => page.evaluate(() => (document.querySelector("iframe.roger-surface").dataset.mark = "kept"));
  const kept = () => page.evaluate(() => document.querySelector("iframe.roger-surface")?.dataset.mark);
  await mark();
  check((await page.getAttribute("iframe.roger-surface", "sandbox")) === "allow-scripts", "the surface keeps its sandbox");
  ws.send(same({ surfaces: [{ id: "a" }] }));
  await drawn(ws, "a frame that keeps the surface is drawn");
  check((await kept()) === "kept", "the surface did not reload");

  await page.evaluate(() => {
    window.opened = [];
    window.blocked = true;
    window.open = (...args) => (window.opened.push(args), null);
    window.copied = [];
    navigator.clipboard ??= {};
    navigator.clipboard.writeText = (value) => (window.blocked ? Promise.reject(new Error("blocked")) : (window.copied.push(value), Promise.resolve()));
  });
  ws.send(pack(varint(2), text("javascript:alert(1)")));
  ws.send(pack(varint(2), text("https://example.com/a")));
  await page.waitForSelector("#roger-action");
  await writeFile(join(outDir, "view-open-link.png"), await page.screenshot());
  await page.click("#roger-action button:text('Open link')");
  const opened = await page.evaluate(() => window.opened);
  check(opened.length === 2 && opened.every(([url]) => url === "https://example.com/a") && opened[1][2] === "noopener", "a blocked link opens from the bar; a script link never does");
  ws.send(pack(varint(3), text("copy me")));
  await page.waitForSelector("#roger-action");
  await page.evaluate(() => (window.blocked = false));
  await page.click("#roger-action button:text('Copy')");
  await until(() => page.evaluate(() => window.copied[0] === "copy me" && !document.querySelector("#roger-action")), "a blocked copy works from the bar");
  await page.evaluate(() => (window.blocked = true));
  ws.send(pack(varint(3), text("copy me")));
  await page.click("#roger-action button[aria-label=Close]");
  check((await page.locator("#roger-action").count()) === 0, "the bar can be closed");

  accepting.value = false;
  let count = sockets.length;
  before = inputs(ws).length;
  const shown = await page.screenshot();
  ws.terminate();
  await until(async () => (await data("status")) === "Reconnecting", "a lost socket shows in the status");
  await touch([["pointerdown", 100, 220], ["pointerup", 100, 220]]);
  check((await focused()) !== "roger-input", "taps do nothing while disconnected");
  check((await page.screenshot()).equals(shown), "the last picture stays");
  await until(async () => (await page.textContent("[role=status]")) === "Reconnecting…", "the notice appears");
  await writeFile(join(outDir, "view-reconnecting.png"), await page.screenshot());
  accepting.value = true;
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  ws = await nextSocket(count, "being online again reconnects");
  ws.send(frame({ surfaces: [{ id: "a", html: "<p>hello</p>" }] }));
  await drawn(ws, "the new connection starts from an empty list");
  check((await kept()) === "kept", "an equal surface did not reload after reconnecting");
  check((await page.textContent("[role=status]")) === "", "the notice goes away");
  check(inputs(ws).length === 0, "input made while disconnected is dropped");
  ws.send(same());
  await drawn(ws, "a frame without the surface is drawn");
  check((await page.locator("iframe.roger-surface").count()) === 0, "a surface missing from a frame is removed");

  count = sockets.length;
  ws.send(frame({ head: 99 }));
  ws = await nextSocket(count, "a patch that does not fit reconnects");
  ws.send(frame());
  await drawn(ws, "and starts over");

  const hide = (away) =>
    page.evaluate((away) => {
      const real = Date.now;
      const set = (value) => {
        Object.defineProperty(document, "visibilityState", { value, configurable: true });
        document.dispatchEvent(new Event("visibilitychange"));
      };
      set("hidden");
      Date.now = () => real() + away;
      set("visible");
      Date.now = real;
    }, away);
  count = sockets.length;
  await hide(3000);
  await sleep(300);
  check(sockets.length === count, "a short time away keeps the socket");
  await hide(11000);
  ws = await nextSocket(count, "more than 10 s away always reconnects");
  ws.send(frame());
  await drawn(ws, "and draws again");

  count = sockets.length;
  ws.close(4000);
  await page.waitForSelector("#roger-connection");
  await writeFile(join(outDir, "view-other-tab.png"), await page.screenshot());
  await hide(11000);
  await sleep(1500);
  check(sockets.length === count, "a page another tab took over does not fight for the socket");
  await page.click("#roger-connection button:text('Use here')");
  ws = await nextSocket(count, "Use here reconnects");
  ws.send(frame());
  await drawn(ws, "and draws here");

  await until(() => page.evaluate(() => Boolean(navigator.serviceWorker?.controller)), "the service worker controls the page");
  count = sockets.length;
  let loadsBefore = loads;
  build.value = "newer";
  ws.send(pack(varint(0), varint(2)));
  ws = await nextSocket(count, "an outdated page with a newer build reloads itself");
  ws.send(frame());
  await drawn(ws, "and draws with the newer build");
  await sleep(1000);
  check(loads === loadsBefore + 1, `it reloads once (${loads - loadsBefore})`);

  count = sockets.length;
  loadsBefore = loads;
  ws.send(pack(varint(0), varint(2)));
  await page.waitForSelector("#roger-connection button:text('Reload')", { timeout: 25000 });
  await sleep(1000);
  check(loads === loadsBefore && sockets.length === count, "an outdated page with no newer build waits for the user");
  await page.click("#roger-connection button:text('Reload')");
  ws = await nextSocket(count, "Reload starts again");
  ws.send(frame());
  await drawn(ws, "and draws after the reload");

  signedIn.value = false;
  ws.terminate();
  await page.waitForSelector("#pair-form", { timeout: 15000 });
  const settled = loads;
  await sleep(1500);
  check(loads === settled, "a signed-out phone shows the pairing form once");

  const others = [...paths].filter((path) => !["/api/devices/me", "/api/agents"].includes(path));
  check(others.length === 0, `the page calls no other API${others.length ? `: ${others.join(", ")}` : ""}`);
  check(errors.length === 0, `no console errors${errors.length ? `: ${errors.join(" | ")}` : ""}`);
} catch (err) {
  check(false, `unexpected error: ${err?.stack || err}`);
  if (errors.length) console.log(`page errors: ${errors.join(" | ")}`);
}

await browser.close();
for (const ws of hub.clients) ws.terminate();
server.close();
console.log(failures.length ? `${failures.length} check(s) failed` : "all checks passed");
process.exit(failures.length ? 1 : 0);
