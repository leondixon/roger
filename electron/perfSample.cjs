const ACCELERATED_FEATURES = { canvas: '2d_canvas', compositing: 'gpu_compositing', raster: 'rasterization' };

function toUsage(metric) {
  if (!metric) return null;
  return {
    pid: metric.pid,
    cpuSeconds: metric.cpu.cumulativeCPUUsage ?? 0,
    memoryMb: metric.memory.workingSetSize / 1024
  };
}

function readPerfSample(app, webContents, nowMs = Date.now()) {
  const metrics = app.getAppMetrics();
  const status = app.getGPUFeatureStatus();
  const rendererPid = webContents.getOSProcessId();
  const software = Object.entries(ACCELERATED_FEATURES)
    .filter(([, feature]) => !String(status[feature]).startsWith('enabled'))
    .map(([name]) => name);
  return {
    atMs: nowMs,
    renderer: toUsage(metrics.find((m) => m.pid === rendererPid)),
    gpu: toUsage(metrics.find((m) => m.type === 'GPU')),
    software
  };
}

module.exports = { readPerfSample };
