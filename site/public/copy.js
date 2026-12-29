import { $, $$, pinWidth } from "./dom.js";

export async function writeClipboard(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch (err) {
    // The async API refuses an unfocused or embedded document, where a selection copy still works.
    try {
      const box = document.createElement("textarea");
      box.value = text;
      box.setAttribute("readonly", "");
      box.style.position = "fixed";
      box.style.left = "-9999px";
      document.body.append(box);
      box.select();
      const ok = document.execCommand("copy");
      box.remove();
      return ok;
    } catch (err2) {
      return false;
    }
  }
}

export function copyPageButtons() {
  for (const link of $$("a[data-copy-md]")) {
    let fetchFailed = false;
    // The menu closes on a click, so the button beside it says what happened.
    const said = $("a.btn[data-copy-md]") ?? link;
    // Read once: a second click inside the 1.6 s would read "Copied" back as the label.
    const was = said.textContent;
    link.addEventListener("click", async (e) => {
      if (fetchFailed || !navigator.clipboard) return;
      e.preventDefault();
      pinWidth(said);
      const res = await fetch(link.href).catch(() => null);
      const md = res && res.ok ? await res.text() : "";
      fetchFailed = !md;
      said.textContent = md && (await writeClipboard(md)) ? "Copied" : "Open it instead";
      setTimeout(() => (said.textContent = was), 1600);
    });
  }
}

export function announce(msg) {
  let region = document.getElementById("copy-status");
  if (!region) {
    region = document.createElement("div");
    region.id = "copy-status";
    region.className = "sr-only";
    region.setAttribute("aria-live", "polite");
    document.body.appendChild(region);
  }
  region.textContent = msg;
}
