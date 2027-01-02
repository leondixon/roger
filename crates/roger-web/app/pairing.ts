import { el } from "./dom";

function defaultName(): string {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua)) return "iPad";
  if (/Android/.test(ua)) return "Android phone";
  return "Browser";
}

export function showPairing(): Promise<void> {
  return new Promise((resolve) => {
    const code = el("input", {
      id: "pair-code",
      attrs: {
        placeholder: "XXXX-XXXX",
        autocomplete: "one-time-code",
        autocapitalize: "characters",
        spellcheck: "false",
        inputmode: "text",
        maxlength: "9",
        required: "",
      },
    });
    const name = el("input", {
      id: "pair-name",
      attrs: {
        maxlength: "64",
        required: "",
      },
    });
    name.value = defaultName();

    const error = el("p", {
      id: "pair-error",
      className: "pair-error",
      attrs: { role: "alert" },
    });
    const button = el("button", {
      id: "pair-submit",
      text: "Pair this phone",
      attrs: { type: "submit" },
    });

    const form = el(
      "form",
      { id: "pair-form", className: "pair" },
      el("h1", { text: "Pair with Roger" }),
      el("p", {
        className: "pair-hint",
        text: "On your Mac, open Settings, Workers, Hub and choose Pair a phone. Type the code it shows.",
      }),
      el("label", { text: "Code", attrs: { for: "pair-code" } }),
      code,
      el("label", { text: "Name for this phone", attrs: { for: "pair-name" } }),
      name,
      error,
      button,
    );

    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      button.disabled = true;
      error.textContent = "";
      try {
        const response = await fetch("/m/pair", {
          method: "POST",
          credentials: "same-origin",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            code: code.value.trim(),
            device_name: name.value.trim(),
          }),
        });
        if (response.ok) {
          form.remove();
          resolve();
          return;
        }
        error.textContent =
          response.status === 429
            ? "Too many tries. Wait a minute, then ask your Mac for a new code."
            : "That code didn't work. Codes last five minutes and work once.";
      } catch {
        error.textContent = "Couldn't reach Roger. Check Tailscale is on.";
      }
      button.disabled = false;
    });

    document.body.appendChild(form);
    code.focus();
  });
}
