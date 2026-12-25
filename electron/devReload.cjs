const http = require('http');
const https = require('https');

function requestPrepareDevReload({ backendUrl, authToken, timeoutMs = 12000, warn = console.warn }) {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      resolve(value);
    };

    let target;
    try {
      target = new URL(`${backendUrl}/api/dev/prepare-reload`);
    } catch {
      finish({ pausedThreads: 0 });
      return;
    }

    const headers = { 'Content-Type': 'application/json' };
    if (authToken) {
      headers.Authorization = `Bearer ${authToken}`;
    }

    const transport = target.protocol === 'https:' ? https : http;
    const req = transport.request(
      target,
      {
        method: 'POST',
        headers
      },
      (res) => {
        let body = '';
        res.on('data', (chunk) => {
          body += chunk;
        });
        res.on('error', () => finish({ pausedThreads: 0 }));
        res.on('end', () => {
          if (!res.statusCode || res.statusCode < 200 || res.statusCode >= 300) {
            warn(`[roger] prepare-dev-reload failed (HTTP ${res.statusCode ?? 'unknown'})`);
            finish({ pausedThreads: 0 });
            return;
          }
          try {
            const parsed = JSON.parse(body || '{}');
            finish({
              pausedThreads: Array.isArray(parsed.paused_orchestrator_tasks)
                ? parsed.paused_orchestrator_tasks.length
                : 0
            });
          } catch {
            finish({ pausedThreads: 0 });
          }
        });
      }
    );
    req.on('error', () => finish({ pausedThreads: 0 }));
    req.setTimeout(timeoutMs, () => {
      req.destroy();
      finish({ pausedThreads: 0 });
    });
    req.end();
  });
}

module.exports = { requestPrepareDevReload };
