import init from "./roger_web.js";

let hadController = Boolean(navigator.serviceWorker && navigator.serviceWorker.controller);

async function registerWorker() {
  if (!("serviceWorker" in navigator)) {
    return;
  }
  let reloaded = false;
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    if (!hadController) {
      hadController = true;
      return;
    }
    if (reloaded) {
      return;
    }
    reloaded = true;
    location.reload();
  });
  await navigator.serviceWorker.register("sw.js", { scope: "./", updateViaCache: "none" });
}

function offline() {
  return new URLSearchParams(location.search).has("test-frame");
}

async function signedIn() {
  const me = await fetch("/api/devices/me", { credentials: "same-origin" });
  if (me.ok) {
    return true;
  }
  const open = await fetch("/api/agents", { credentials: "same-origin" });
  return open.ok;
}

function defaultName() {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua)) return "iPad";
  if (/Android/.test(ua)) return "Android phone";
  return "Browser";
}

function element(tag, props = {}, children = []) {
  const node = document.createElement(tag);
  Object.assign(node, props);
  for (const child of children) node.append(child);
  return node;
}

function showPairing() {
  return new Promise((resolve) => {
    const code = element("input", {
      id: "pair-code",
      placeholder: "XXXX-XXXX",
      autocomplete: "one-time-code",
      autocapitalize: "characters",
      spellcheck: false,
      inputMode: "text",
      maxLength: 9,
      required: true,
    });
    const name = element("input", { id: "pair-name", value: defaultName(), maxLength: 64, required: true });
    const error = element("p", { id: "pair-error", className: "pair-error", role: "alert" });
    const button = element("button", { id: "pair-submit", type: "submit", textContent: "Pair this phone" });
    const form = element("form", { id: "pair-form", className: "pair" }, [
      element("h1", { textContent: "Pair with Roger" }),
      element("p", {
        className: "pair-hint",
        textContent: "On your Mac, open Settings, Workers, Hub and choose Pair a phone. Type the code it shows.",
      }),
      element("label", { textContent: "Code", htmlFor: "pair-code" }),
      code,
      element("label", { textContent: "Name for this phone", htmlFor: "pair-name" }),
      name,
      error,
      button,
    ]);
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      button.disabled = true;
      error.textContent = "";
      try {
        const response = await fetch("/m/pair", {
          method: "POST",
          credentials: "same-origin",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ code: code.value.trim(), device_name: name.value.trim() }),
        });
        if (response.ok) {
          form.remove();
          resolve();
          return;
        }
        error.textContent = response.status === 429
          ? "Too many tries. Wait a minute, then ask your Mac for a new code."
          : "That code didn't work. Codes last five minutes and work once.";
      } catch (err) {
        error.textContent = "Couldn't reach Roger. Check Tailscale is on.";
      }
      button.disabled = false;
    });
    document.body.append(form);
    code.focus();
  });
}

function forgetOldPrefs() {
  try {
    localStorage.removeItem("roger.ui-prefs");
  } catch (err) {
    console.warn("local storage is not available", err);
  }
}

async function start() {
  forgetOldPrefs();
  if (!offline()) {
    try {
      if (!(await signedIn())) {
        document.body.dataset.state = "pairing";
        await showPairing();
      }
    } catch (err) {
      document.body.dataset.error = `Couldn't reach Roger: ${err}`;
    }
  }
  document.body.dataset.state = "running";
  await init();
}

registerWorker().catch((err) => console.warn("service worker registration failed", err));

start().catch((err) => {
  console.error("roger failed to start", err);
  document.body.dataset.error = String(err);
});
