import { checkSignedIn } from "./api";
import { el } from "./dom";
import { showPairing } from "./pairing";
import { Store } from "./store";
import { mountThread } from "./thread";
import { mountThreadList } from "./threads";

let hadController = Boolean(navigator.serviceWorker && navigator.serviceWorker.controller);

async function registerWorker(): Promise<void> {
  if (!("serviceWorker" in navigator)) return;
  let reloaded = false;
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    if (!hadController) {
      hadController = true;
      return;
    }
    if (reloaded) return;
    reloaded = true;
    location.reload();
  });
  await navigator.serviceWorker.register("sw.js", { scope: "./", updateViaCache: "none" });
}

function forgetOldPrefs(): void {
  try {
    localStorage.removeItem("roger.ui-prefs");
  } catch (err) {
    console.warn("local storage is not available", err);
  }
}

function trackViewport(): void {
  const viewport = window.visualViewport;
  const root = document.documentElement;
  if (!viewport || !root) return;

  const update = () => {
    root.style.setProperty("--vvh", `${viewport.height}px`);
    root.style.setProperty("--vv-top", `${viewport.offsetTop}px`);
    const keyboard = window.innerHeight - viewport.height > 120;
    root.classList.toggle("keyboard-open", keyboard);
    // why: iOS scrolls the layout viewport to reveal a focused field, which would push the fixed app off screen.
    if (window.scrollY !== 0) {
      window.scrollTo(0, 0);
    }
  };

  update();
  viewport.addEventListener("resize", update);
  viewport.addEventListener("scroll", update);
}

function mountApp(): void {
  trackViewport();
  const root = el("div", { id: "dom-app", className: "app" });
  document.body.appendChild(root);

  const store = new Store();
  let unmountView: (() => void) | null = null;
  let currentRoute: string | null | undefined = undefined;

  const syncRoute = () => {
    if (store.route === currentRoute) return;
    currentRoute = store.route;
    if (unmountView) {
      unmountView();
      unmountView = null;
    }
    unmountView = currentRoute ? mountThread(root, store, currentRoute) : mountThreadList(root, store);
  };

  store.subscribe(syncRoute);
  syncRoute();
  store.start();
}

async function start(): Promise<void> {
  forgetOldPrefs();
  try {
    if (!(await checkSignedIn())) {
      document.body.dataset.state = "pairing";
      await showPairing();
    }
  } catch (err) {
    document.body.dataset.error = `Couldn't reach Roger: ${err}`;
  }
  document.body.dataset.state = "running";
  mountApp();
}

registerWorker().catch((err) => console.warn("service worker registration failed", err));

start().catch((err) => {
  console.error("roger failed to start", err);
  document.body.dataset.error = String(err);
});
