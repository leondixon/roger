import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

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

function canUseVideoToolbox(ffmpegBin) {
  const probe = spawnSync(
    ffmpegBin,
    [
      '-hide_banner',
      '-loglevel',
      'error',
      '-f',
      'lavfi',
      '-i',
      'color=c=black:s=64x64:d=0.05',
      '-frames:v',
      '1',
      '-c:v',
      'h264_videotoolbox',
      '-f',
      'null',
      '-'
    ],
    { timeout: 5000 }
  );
  return probe.status === 0;
}

function buildFfmpegArgs({ fps, outputMp4, audioWav, useVt }) {
  const args = [
    '-hide_banner',
    '-loglevel',
    'error',
    '-y',
    '-f',
    'image2pipe',
    '-vcodec',
    'png',
    '-framerate',
    String(fps),
    '-i',
    '-'
  ];

  const hasAudio = Boolean(audioWav && audioWav.trim() !== '' && fs.existsSync(audioWav));
  if (hasAudio) {
    args.push('-i', audioWav);
  }

  if (useVt) {
    args.push('-c:v', 'h264_videotoolbox', '-b:v', '4500k');
  } else {
    args.push('-c:v', 'libx264', '-preset', 'veryfast', '-crf', '21');
  }

  args.push('-pix_fmt', 'yuv420p');

  if (hasAudio) {
    args.push('-c:a', 'aac', '-b:a', '160k', '-shortest');
  }

  args.push('-movflags', '+faststart', outputMp4);
  return args;
}

async function main() {
  const [
    payloadPath,
    htmlPath,
    outputMp4,
    audioWav = '',
    fpsRaw = '24',
    widthRaw = '1280',
    heightRaw = '720',
    pwNodeModules = ''
  ] = process.argv.slice(2);

  if (!payloadPath || !htmlPath || !outputMp4) {
    throw new Error(
      'Usage: node capture.mjs <payload.json> <html_path> <output_mp4> <audio_wav_or_empty> <fps> <width> <height> <playwright_node_modules_or_empty>'
    );
  }

  const fps = Math.max(1, Number.parseInt(fpsRaw, 10) || 24);
  const width = Math.max(320, Number.parseInt(widthRaw, 10) || 1280);
  const height = Math.max(240, Number.parseInt(heightRaw, 10) || 720);
  const ffmpegBin = process.env.FFMPEG_BIN || 'ffmpeg';

  const payload = JSON.parse(fs.readFileSync(payloadPath, 'utf8'));
  const durationSec = Number(payload?.timing?.duration_sec || 0);
  if (!Number.isFinite(durationSec) || durationSec <= 0) {
    throw new Error(`Invalid duration_sec in payload: ${durationSec}`);
  }

  const totalFrames = Math.max(1, Math.ceil(durationSec * fps));
  const useVt = canUseVideoToolbox(ffmpegBin);
  const { chromium } = loadPlaywright(pwNodeModules);

  let browser = null;
  let ffmpeg = null;
  let ffmpegStderr = '';
  let cleaningUp = false;

  const cleanup = async (exitCode = 0) => {
    if (cleaningUp) return;
    cleaningUp = true;
    if (ffmpeg && ffmpeg.exitCode === null) {
      try {
        ffmpeg.kill('SIGTERM');
      } catch {}
    }
    if (browser) {
      try {
        await browser.close();
      } catch {}
    }
    if (exitCode !== 0) {
      process.exit(exitCode);
    }
  };

  process.on('SIGTERM', () => void cleanup(143));
  process.on('SIGINT', () => void cleanup(130));

  try {
    browser = await chromium.launch({
      headless: true,
      args: ['--no-sandbox', '--disable-dev-shm-usage']
    });

    const page = await browser.newPage({
      viewport: { width, height },
      deviceScaleFactor: 1
    });

    await page.goto(pathToFileURL(path.resolve(htmlPath)).href, {
      waitUntil: 'domcontentloaded'
    });

    await page.evaluate((data) => window.__initExplainer(data), payload);

    await page.evaluate(async () => {
      const imgs = Array.from(document.querySelectorAll('img'));
      if (imgs.length === 0) return;
      const waitOne = (img) => {
        if (img.complete) {
          return typeof img.decode === 'function' ? img.decode().catch(() => {}) : Promise.resolve();
        }
        return new Promise((resolve) => {
          const done = () => {
            if (typeof img.decode === 'function') {
              img.decode().catch(() => {}).finally(resolve);
            } else {
              resolve();
            }
          };
          img.addEventListener('load', done, { once: true });
          img.addEventListener('error', resolve, { once: true });
        });
      };
      await Promise.race([
        Promise.all(imgs.map(waitOne)),
        new Promise((resolve) => setTimeout(resolve, 4000))
      ]);
    });

    const ffArgs = buildFfmpegArgs({ fps, outputMp4, audioWav, useVt });
    ffmpeg = spawn(ffmpegBin, ffArgs, { stdio: ['pipe', 'ignore', 'pipe'] });
    ffmpeg.stderr.on('data', (chunk) => {
      ffmpegStderr += chunk.toString();
    });

    let ffmpegError = null;
    ffmpeg.on('error', (err) => {
      ffmpegError = err;
    });

    let lastKey = null;
    let lastPng = null;
    let uniqueShots = 0;
    const tStart = Date.now();

    for (let i = 0; i < totalFrames; i += 1) {
      if (ffmpegError) {
        throw new Error(`ffmpeg failed to start: ${ffmpegError.message}`);
      }
      if (ffmpeg.exitCode !== null) {
        throw new Error(`ffmpeg exited early (${ffmpeg.exitCode}): ${ffmpegStderr.trim()}`);
      }

      const t = i / fps;
      const stateKey = await page.evaluate((sec) => {
        window.__seek(sec);
        return typeof window.__stateKey === 'function' ? window.__stateKey(sec) : String(sec);
      }, t);

      if (lastPng === null || stateKey !== lastKey) {
        lastPng = await page.screenshot({ type: 'png', animations: 'disabled' });
        lastKey = stateKey;
        uniqueShots += 1;
      }

      if (!ffmpeg.stdin.write(lastPng)) {
        await once(ffmpeg.stdin, 'drain');
      }
    }

    ffmpeg.stdin.end();
    const [code] = await once(ffmpeg, 'close');
    if (code !== 0) {
      throw new Error(`ffmpeg exited with code ${code}: ${ffmpegStderr.trim()}`);
    }

    const elapsed = ((Date.now() - tStart) / 1000).toFixed(1);
    process.stderr.write(
      `captured ${totalFrames} frames (${uniqueShots} unique screenshots, encoder=${useVt ? 'h264_videotoolbox' : 'libx264'}) in ${elapsed}s\n`
    );
  } finally {
    await cleanup(0);
  }
}

main().catch((err) => {
  process.stderr.write(`${err?.stack || err}\n`);
  process.exit(1);
});
