import init from "./roger_web.js";

const hadController = Boolean(navigator.serviceWorker && navigator.serviceWorker.controller);

async function registerWorker() {
  if (!("serviceWorker" in navigator)) {
    return;
  }
  let reloaded = false;
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    if (!hadController || reloaded) {
      return;
    }
    reloaded = true;
    location.reload();
  });
  await navigator.serviceWorker.register("sw.js", { scope: "./", updateViaCache: "none" });
}

registerWorker().catch((err) => console.warn("service worker registration failed", err));

init().catch((err) => {
  console.error("roger failed to start", err);
  document.body.dataset.error = String(err);
});
