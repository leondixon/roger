import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";

// why: the policy in crates/roger-backend/src/http/web.rs, so a page the hub would block fails here too.
const csp = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src 'self' blob: data:; worker-src 'self'; base-uri 'none'; frame-ancestors 'none'";

const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".wasm": "application/wasm",
  ".png": "image/png",
  ".webmanifest": "application/manifest+json",
};

export const serveShell = (webDir, answer = () => false) => createServer(async (req, res) => {
  const url = new URL(req.url, "http://localhost");
  if (answer(url, res)) return;
  if (!url.pathname.startsWith("/m/")) {
    res.writeHead(404).end();
    return;
  }
  const rel = normalize(url.pathname.slice(3) || "index.html").replace(/^(\.\.[/\\])+/, "");
  try {
    const body = await readFile(join(webDir, rel === "" || rel.endsWith("/") ? rel + "index.html" : rel));
    res.writeHead(200, { "content-type": types[extname(rel)] || "application/octet-stream", "content-security-policy": csp }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
