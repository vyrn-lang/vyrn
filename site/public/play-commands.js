// The playground's commands: `site/play/commands.json`, which the page renders as the rows of its command palette.
import { $, $$ } from "./dom.js";

export const commandsIn = (root) =>
  $$("[data-command]", root).map((b) => ({ id: b.dataset.command, label: b.dataset.label, keys: b.dataset.keys.split(" ").filter(Boolean), at: b.dataset.at }));

// Whether the key event `e` is `keys`, such as "Shift+Alt+F". Ctrl is also the Command key of a Mac.
export function matches(keys, e) {
  const parts = keys.split("+");
  const key = parts.pop();
  const held = { Shift: e.shiftKey, Alt: e.altKey, Ctrl: e.ctrlKey || e.metaKey };
  // Alt changes the character a letter key types, so a letter, a digit and the space are matched by their key.
  const same = e.key === key || e.code === key || e.code === "Key" + key || e.code === "Digit" + key;
  // Some layouts hold Shift to type a sign.
  if (/^[^\w]$/.test(key)) held.Shift = parts.includes("Shift");
  return same && Object.entries(held).every(([mod, on]) => on === parts.includes(mod));
}

// Binds the palette. `run` answers a command by its id, and `files()` lists what else it offers: [name, open].
export function bindPalette(root, run, files, icon) {
  const dialog = $("[data-play-palette]", root);
  const group = $("[data-play-palfiles]", dialog);
  let chosen = null;
  for (const b of $$("[data-command]", dialog)) b.addEventListener("click", () => (chosen = run[b.dataset.command]));
  // The dialog gives the focus back as it closes, and a command may move it.
  dialog.addEventListener("close", () => {
    const act = chosen;
    chosen = null;
    if (act) act();
  });
  // Opens the palette, or with `only`, a list of just those rows.
  return (only) => {
    if (dialog.open) return;
    dialog.toggleAttribute("data-only", Boolean(only));
    for (const old of $$("button", group)) old.remove();
    const rows = only ?? files();
    for (const [name, open] of rows) {
      const b = Object.assign(document.createElement("button"), { type: "button", textContent: name });
      b.addEventListener("click", () => (chosen = open));
      if (!only) icon(b, name);
      group.append(b);
    }
    const field = $("[data-filter]", dialog);
    field.value = "";
    field.dispatchEvent(new Event("input", { bubbles: true }));
    group.hidden = !rows.length;
    dialog.showModal();
  };
}
