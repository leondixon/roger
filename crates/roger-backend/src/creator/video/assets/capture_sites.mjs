import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';

const MAX_URLS = 16;
const CONCURRENCY = 4;
const NAV_TIMEOUT_MS = 8000;
const FONT_WAIT_MS = 1400;
const USER_AGENT =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';

function loadPlaywright(pwNodeModules) {
  const candidates = [];
  if (pwNodeModules && pwNodeModules.trim() !== '') {
    const resolved = path.resolve(pwNodeModules);
    const req = createRequire(path.join(resolved, 'package.json'));
    candidates.push(() => req('playwright'));
    candidates.push(() => req('playwright-core'));
  }
  const localReq = createRequire(import.meta.url);
  candidates.push(() => localReq('playwright'));
  candidates.push(() => localReq('playwright-core'));

  let lastErr;
  for (const loader of candidates) {
    try {
      const mod = loader();
      if (mod?.chromium) {
        return mod;
      }
    } catch (err) {
      lastErr = err;
    }
  }
  throw new Error(
    `Unable to load playwright (hint: ${pwNodeModules || 'none'}): ${lastErr?.message || 'not found'}`
  );
}

function isPrivateIpv4(octets) {
  const [a, b] = octets;
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a >= 224) return true;
  return false;
}

function parseIpv4(host) {
  const parts = host.split('.');
  if (parts.length !== 4) return null;
  const octets = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    const n = Number(part);
    if (n < 0 || n > 255) return null;
    octets.push(n);
  }
  return octets;
}

function expandIpv6(host) {
  let clean = host.toLowerCase();
  if (clean.includes('.')) {
    const lastColon = clean.lastIndexOf(':');
    if (lastColon === -1) return null;
    const v4 = parseIpv4(clean.slice(lastColon + 1));
    if (!v4) return null;
    const hi = ((v4[0] << 8) | v4[1]).toString(16);
    const lo = ((v4[2] << 8) | v4[3]).toString(16);
    clean = `${clean.slice(0, lastColon)}:${hi}:${lo}`;
  }
  const halves = clean.split('::');
  if (halves.length > 2) return null;
  const left = halves[0] ? halves[0].split(':') : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(':') : [];
  const missing = halves.length === 2 ? 8 - (left.length + right.length) : 0;
  if (halves.length === 2 && missing < 0) return null;
  if (halves.length === 1 && left.length !== 8) return null;
  const full = [...left, ...Array(missing).fill('0'), ...right];
  if (full.length !== 8) return null;
  const segs = [];
  for (const part of full) {
    if (!/^[0-9a-f]{1,4}$/.test(part)) return null;
    segs.push(parseInt(part, 16));
  }
  return segs;
}

function isPrivateIpv6(segs) {
  const allZero = segs.every((s) => s === 0);
  if (allZero) return true;
  const isLoopback = segs.slice(0, 7).every((s) => s === 0) && segs[7] === 1;
  if (isLoopback) return true;
  if ((segs[0] & 0xfe00) === 0xfc00) return true;
  if ((segs[0] & 0xffc0) === 0xfe80) return true;
  if ((segs[0] & 0xff00) === 0xff00) return true;
  const isV4Mapped =
    segs[0] === 0 &&
    segs[1] === 0 &&
    segs[2] === 0 &&
    segs[3] === 0 &&
    segs[4] === 0 &&
    segs[5] === 0xffff;
  if (isV4Mapped) {
    return isPrivateIpv4([
      (segs[6] >> 8) & 255,
      segs[6] & 255,
      (segs[7] >> 8) & 255,
      segs[7] & 255
    ]);
  }
  return false;
}

function isSafePublicHttpUrl(raw) {
  if (typeof raw !== 'string') return false;
  let parsed;
  try {
    parsed = new URL(raw.trim());
  } catch {
    return false;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false;
  const host = parsed.hostname.toLowerCase().replace(/^\[|\]$/g, '').replace(/\.+$/, '');
  if (!host) return false;
  if (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host.endsWith('.local') ||
    host.endsWith('.internal') ||
    host.endsWith('.home.arpa')
  ) {
    return false;
  }
  if (host.includes(':')) {
    const v6 = expandIpv6(host);
    if (!v6) return false;
    return !isPrivateIpv6(v6);
  }
  const v4 = parseIpv4(host);
  if (v4) {
    return !isPrivateIpv4(v4);
  }
  if (!host.includes('.')) return false;
  return true;
}

async function captureOne(browser, url, index, outDir) {
  if (!isSafePublicHttpUrl(url)) {
    return { url, ok: false, error: 'Blocked non-public URL' };
  }
  let context = null;
  try {
    context = await browser.newContext({
      viewport: { width: 1280, height: 1000 },
      deviceScaleFactor: 1,
      userAgent: USER_AGENT,
      reducedMotion: 'no-preference'
    });
    const page = await context.newPage();
    page.setDefaultTimeout(NAV_TIMEOUT_MS);

    await page.goto(url, { waitUntil: 'domcontentloaded', timeout: NAV_TIMEOUT_MS });
    if (!isSafePublicHttpUrl(page.url())) {
      return { url, ok: false, error: 'Redirected to non-public URL' };
    }

    await page.evaluate(async (waitMs) => {
      const cap = new Promise((resolve) => setTimeout(resolve, waitMs));
      const fontsReady =
        document.fonts && document.fonts.ready
          ? document.fonts.ready.catch(() => {})
          : Promise.resolve();
      const settle = new Promise((resolve) => setTimeout(resolve, 450));
      await Promise.race([Promise.all([fontsReady, settle]), cap]);
    }, FONT_WAIT_MS);

    await page.evaluate(() => {
      const nodes = document.querySelectorAll(
        '[id*="cookie" i], [class*="cookie" i], [class*="consent" i]'
      );
      for (const node of nodes) {
        const style = window.getComputedStyle(node);
        if (style.position === 'fixed' || style.position === 'sticky') {
          node.style.setProperty('display', 'none', 'important');
          node.style.setProperty('visibility', 'hidden', 'important');
        }
      }
    });

    const outPath = path.join(outDir, `site_${index}.png`);
    await page.screenshot({ path: outPath, fullPage: false, type: 'png', timeout: NAV_TIMEOUT_MS });
    return { url, path: outPath, ok: true };
  } catch (err) {
    return { url, ok: false, error: err?.message || String(err) };
  } finally {
    if (context) {
      try {
        await context.close();
      } catch {}
    }
  }
}

async function main() {
  const [manifestPath, outDir, pwNodeModules = ''] = process.argv.slice(2);
  if (!manifestPath || !outDir) {
    throw new Error(
      'Usage: node capture_sites.mjs <manifest.json> <out_dir> <playwright_node_modules_or_empty>'
    );
  }

  fs.mkdirSync(outDir, { recursive: true });
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  const rawUrls = Array.isArray(manifest?.urls) ? manifest.urls : [];
  const urls = rawUrls.slice(0, MAX_URLS);
  const results = new Array(urls.length);

  if (urls.length === 0) {
    fs.writeFileSync(path.join(outDir, 'results.json'), JSON.stringify({ results: [] }));
    return;
  }

  const { chromium } = loadPlaywright(pwNodeModules);
  let browser = null;
  try {
    browser = await chromium.launch({
      headless: true,
      args: ['--no-sandbox', '--disable-dev-shm-usage']
    });

    let nextIdx = 0;
    const workerCount = Math.min(CONCURRENCY, urls.length);
    const workers = Array.from({ length: workerCount }, async () => {
      while (true) {
        const current = nextIdx;
        nextIdx += 1;
        if (current >= urls.length) break;
        results[current] = await captureOne(browser, urls[current], current, outDir);
      }
    });
    await Promise.all(workers);
  } catch (err) {
    for (let i = 0; i < urls.length; i += 1) {
      if (!results[i]) {
        results[i] = { url: urls[i], ok: false, error: err?.message || String(err) };
      }
    }
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {}
    }
  }

  fs.writeFileSync(path.join(outDir, 'results.json'), JSON.stringify({ results }));
}

main().catch((err) => {
  process.stderr.write(`${err?.stack || err}\n`);
  process.exit(0);
});
