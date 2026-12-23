import { describe, expect, test } from 'bun:test';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { createDesktopSampler, FrameRecorder, isMissingIpcHandler, processUsage } from '../src/lib/perfMonitor';
import type { PerfSample } from '../src/lib/types';

const require = createRequire(import.meta.url);
const { readPerfSample } = require('../electron/perfSample.cjs');

function sample(atMs: number, pid: number, cpuSeconds: number): PerfSample {
  return { atMs, renderer: { pid, cpuSeconds, memoryMb: 200 }, gpu: null, software: [] };
}

describe('frame recorder', () => {
  test('separates the capped orbit draws from the display rate', () => {
    const recorder = new FrameRecorder();
    for (let i = 1; i <= 201; i++) {
      recorder.tick(i * 10);
      if (i % 4 === 0) recorder.draw(i * 10, i === 200 ? 9 : 1);
    }
    const summary = recorder.summary(2010);
    expect(summary?.displayHz).toBeCloseTo(100);
    expect(summary?.lateFrames).toBe(0);
    expect(summary?.drawsPerSecond).toBeCloseTo(25);
    expect(summary?.drawMaxMs).toBe(9);
    expect(summary?.drawP95Ms).toBe(1);
  });

  test('counts a late frame, but not the pause of a hidden window', () => {
    const recorder = new FrameRecorder();
    const run = (from: number) => {
      for (let i = 0; i < 20; i++) recorder.tick(from + i * 10);
    };
    run(0);
    recorder.draw(190, 1);
    run(240);
    expect(recorder.summary(430)?.lateFrames).toBe(1);

    run(9_000);
    expect(recorder.summary(9_190)).toBeNull();
    recorder.draw(9_190, 1);
    expect(recorder.summary(9_190)?.lateFrames).toBe(0);
  });

  test('only looks at the last five seconds', () => {
    const recorder = new FrameRecorder();
    for (let at = 10; at <= 8_000; at += 10) {
      recorder.tick(at);
      recorder.draw(at, at < 2_000 ? 50 : 1);
    }
    expect(recorder.summary(8_000)?.drawMaxMs).toBe(1);
  });
});

describe('process usage', () => {
  test('reports CPU as a share of one core between two samples', () => {
    const usage = processUsage(sample(1_000, 7, 2), sample(3_000, 7, 2.5), (s) => s.renderer);
    expect(usage).toEqual({ cpuPercent: 25, memoryMb: 200 });
  });

  test('has no CPU figure on the first sample or after the process was replaced', () => {
    const now = sample(3_000, 8, 0.1);
    expect(processUsage(null, now, (s) => s.renderer)?.cpuPercent).toBeNull();
    expect(processUsage(sample(1_000, 7, 2), now, (s) => s.renderer)?.cpuPercent).toBeNull();
    expect(processUsage(null, now, (s) => s.gpu)).toBeNull();
  });
});

describe('desktop sample', () => {
  const metric = (pid: number, type: string) => ({
    pid,
    type,
    cpu: { cumulativeCPUUsage: pid / 10 },
    memory: { workingSetSize: pid * 1024 }
  });
  const app = (status: Record<string, string>) => ({
    getAppMetrics: () => [metric(1, 'Browser'), metric(2, 'GPU'), metric(3, 'Tab'), metric(4, 'Tab')],
    getGPUFeatureStatus: () => status
  });
  const webContents = { getOSProcessId: () => 4 };

  test('picks the asking window and the GPU process', () => {
    const status = { '2d_canvas': 'enabled', gpu_compositing: 'enabled', rasterization: 'enabled_on' };
    expect(readPerfSample(app(status), webContents, 5)).toEqual({
      atMs: 5,
      renderer: { pid: 4, cpuSeconds: 0.4, memoryMb: 4 },
      gpu: { pid: 2, cpuSeconds: 0.2, memoryMb: 2 },
      software: []
    });
  });

  test('names what fell back to software', () => {
    const status = {
      '2d_canvas': 'disabled_software',
      gpu_compositing: 'enabled',
      rasterization: 'unavailable_software'
    };
    expect(readPerfSample(app(status), webContents, 5).software).toEqual(['canvas', 'raster']);
  });

  test('registers the perf:sample IPC handler matching preload', () => {
    const root = path.resolve(import.meta.dir, '..');
    const main = fs.readFileSync(path.join(root, 'electron/main.cjs'), 'utf8');
    const preload = fs.readFileSync(path.join(root, 'electron/preload.cjs'), 'utf8');
    expect(preload).toContain("ipcRenderer.invoke('perf:sample')");
    expect(main).toContain("ipcMain.handle('perf:sample'");
  });
});

describe('desktop sampler', () => {
  test('reports unavailable outside Electron', async () => {
    const read = createDesktopSampler(undefined);
    expect(await read()).toEqual({ status: 'unavailable' });
  });

  test('returns samples when the handler succeeds', async () => {
    const expected = sample(1_000, 7, 2);
    const read = createDesktopSampler(async () => expected);
    expect(await read()).toEqual({ status: 'ok', sample: expected });
  });

  test('stops polling and asks for restart when the perf:sample handler is missing', async () => {
    let calls = 0;
    const read = createDesktopSampler(async () => {
      calls++;
      throw new Error("Error invoking remote method 'perf:sample': Error: No handler registered for 'perf:sample'");
    });

    expect(await read()).toEqual({ status: 'restart-required' });
    expect(await read()).toEqual({ status: 'restart-required' });
    expect(calls).toBe(1);
  });

  test('does not hide unrelated perf:sample errors', async () => {
    const read = createDesktopSampler(async () => {
      throw new Error('Unexpected metrics failure');
    });
    await expect(read()).rejects.toThrow('Unexpected metrics failure');
    expect(isMissingIpcHandler(new Error('Unexpected metrics failure'), 'perf:sample')).toBe(false);
  });
});
