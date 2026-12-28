const BUILD_ID = "__BUILD_ID__";
const CACHE = `roger-shell-${BUILD_ID}`;
const SHELL = [
  "./",
  "index.html",
  "style.css",
  "boot.js",
  "roger_web.js",
  "roger_web_bg.wasm",
  "manifest.webmanifest",
  "icons/icon-180.png",
  "icons/icon-192.png",
  "icons/icon-512.png",
];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.addAll(SHELL.map((path) => new Request(path, { cache: "reload" }))))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((key) => key !== CACHE).map((key) => caches.delete(key))))
      .then(() => self.clients.claim()),
  );
});

function isShellRequest(url) {
  if (url.origin !== self.location.origin) {
    return false;
  }
  const scope = new URL(self.registration.scope).pathname;
  if (!url.pathname.startsWith(scope)) {
    return false;
  }
  const rest = url.pathname.slice(scope.length);
  if (rest.startsWith("pair") || url.pathname.startsWith("/api/")) {
    return false;
  }
  return rest === "" || SHELL.includes(rest);
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") {
    return;
  }
  const url = new URL(request.url);
  if (!isShellRequest(url)) {
    return;
  }
  event.respondWith(
    caches.open(CACHE).then(async (cache) => {
      const key = url.pathname.endsWith("/") ? new Request(new URL("index.html", url)) : request;
      const hit = await cache.match(key, { ignoreSearch: true });
      if (hit) {
        return hit;
      }
      return fetch(request);
    }),
  );
});
