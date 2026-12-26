// vyrn-ui.js - what the components of std/components cannot do from HTML alone.
//
// Plain, dependency-free JavaScript, a sibling of vyrn-nav.js. It reads roles and
// attributes and names no component, so any markup that states the same thing gets the
// same behaviour:
//
//   role="tablist"      a tab shows the pane its aria-controls names; arrow keys, Home
//                       and End move along aria-orientation and the text direction
//   role="menu"         a popover menu takes focus when it opens; arrow keys, Home, End
//                       and letters move, Tab and a chosen item close it
//   role="tooltip"      Escape closes a shown tip until the pointer or the focus leaves it
//   data-filter         a search field shows the choices of the list it names that hold every
//                       word typed; arrow keys move through them, Enter picks the first, and
//                       the panel around the list closes once one of a set of radios is picked
//   data-chosen         an element shows the labels of what is checked in the list it names
//   command             the commands --show and --hide of a button show and hide the element
//                       its commandfor names
//   data-toasts         a box shows its messages over the page and has them read out; one with
//                       data-lasts goes after that many seconds, which stop while the pointer
//                       or the focus is in the box, and sends a close event. The key in
//                       data-hotkey moves the focus to the box, and Escape closes a message
//   data-cycle          a button steps the attribute it names on <html> through the
//                       data-value of its children, and keeps the choice in data-store
//   data-copy           a button copies the nearest data-copy-source, says data-done or
//                       data-failed for a moment and announces it
//   data-spy            the link to the section being read gets aria-current="location",
//                       and the box it scrolls in keeps it in view
//
// Every listener sits on the document, so markup that arrives later needs no setup.
// A page that must not flash the default first sets the stored value itself, in <head>.
// Without this file a menu and a dialog still open and close, the tabs are links to
// their panes, and the copy and theme buttons are hidden.

const SPOKEN_MS = 1600;
const TICK_MS = 200;
const HEARD_MS = 100;
const SPY_LINE = 0.25;

const modified = (e) => e.metaKey || e.ctrlKey || e.shiftKey || e.altKey;
const own = (root, sel, within) => [...root.querySelectorAll(sel)].filter((el) => el.closest(within) === root);

// The id the hash `hash` names, or null for an empty one and one that does not decode.
export function idOf(hash) {
  try {
    return decodeURIComponent(hash.slice(1)) || null;
  } catch {
    return null;
  }
}

const named = (hash) => {
  const id = idOf(hash);
  return id && document.getElementById(id);
};

// --- tabs --------------------------------------------------------------------

const paneOf = (tab) => document.getElementById(tab.getAttribute("aria-controls"));
const tabsOf = (list) => own(list, '[role="tab"]', '[role="tablist"]');

function select(list, chosen) {
  for (const tab of tabsOf(list)) {
    const on = tab === chosen;
    tab.setAttribute("aria-selected", String(on));
    tab.tabIndex = on ? 0 : -1;
    paneOf(tab)?.setAttribute("data-state", on ? "active" : "inactive");
  }
}

// The hash wins, as it does for the CSS that shows a pane without this file.
function syncTabs(root = document) {
  const target = named(location.hash);
  for (const list of root.querySelectorAll('[role="tablist"]')) {
    const tabs = tabsOf(list);
    const chosen =
      (target && tabs.find((t) => paneOf(t)?.contains(target))) ||
      tabs.find((t) => t.getAttribute("aria-selected") === "true") ||
      tabs[0];
    if (chosen) select(list, chosen);
  }
}

// Which of `count` items the key `key` moves to from `at`, or -1 when it moves to none.
export function moveBy(key, at, count, { vertical = false, rtl = false } = {}) {
  if (count === 0) return -1;
  if (key === "Home") return 0;
  if (key === "End") return count - 1;
  const [back, on] = vertical ? ["ArrowUp", "ArrowDown"] : rtl ? ["ArrowRight", "ArrowLeft"] : ["ArrowLeft", "ArrowRight"];
  if (key === on) return (at + 1) % count;
  if (key === back) return (at - 1 + count) % count;
  return -1;
}

function tabClick(e, tab) {
  if (e.button || modified(e)) return;
  e.preventDefault();
  select(tab.closest('[role="tablist"]'), tab);
}

function tabKey(e, tab) {
  if (modified(e)) return;
  const list = tab.closest('[role="tablist"]');
  const tabs = tabsOf(list);
  if (e.key === " ") {
    e.preventDefault();
    select(list, tab);
    return;
  }
  const to = moveBy(e.key, tabs.indexOf(tab), tabs.length, {
    vertical: list.getAttribute("aria-orientation") === "vertical",
    rtl: getComputedStyle(list).direction === "rtl",
  });
  if (to < 0) return;
  e.preventDefault();
  select(list, tabs[to]);
  tabs[to].focus();
}

// --- menu --------------------------------------------------------------------

const itemsOf = (menu) => own(menu, '[role="menuitem"]', '[role="menu"]');

// The first of `texts` after `at` that starts with `letter`, or -1.
export function nextWith(letter, at, texts) {
  for (let k = 1; k <= texts.length; k += 1) {
    const i = (at + k) % texts.length;
    if (texts[i].trim().toLowerCase().startsWith(letter.toLowerCase())) return i;
  }
  return -1;
}

function menuKey(e, item) {
  if (modified(e) && e.key !== "Tab") return;
  const menu = item.closest('[role="menu"]');
  if (e.key === "Tab") {
    if (menu.matches(":popover-open")) menu.hidePopover();
    return;
  }
  const items = itemsOf(menu);
  const at = items.indexOf(item);
  let to = moveBy(e.key, at, items.length, { vertical: true });
  if (to < 0 && e.key.length === 1 && e.key !== " ") to = nextWith(e.key, at, items.map((i) => i.textContent));
  if (to < 0) return;
  e.preventDefault();
  items[to].focus();
}

function openMenu(e, btn) {
  const menu = btn.popoverTargetElement;
  if (modified(e) || !["ArrowDown", "ArrowUp"].includes(e.key) || !menu || menu.matches(":popover-open")) return;
  e.preventDefault();
  btn.click();
}

// --- tooltip -----------------------------------------------------------------

function closeTips() {
  for (const tip of document.querySelectorAll('[role="tooltip"]')) {
    if (getComputedStyle(tip).visibility === "visible") tip.setAttribute("data-state", "closed");
  }
}

// A tip closed by Escape may show again once neither the pointer nor the focus is on its holder.
function reopenTips() {
  for (const tip of document.querySelectorAll('[role="tooltip"][data-state="closed"]')) {
    if (!tip.parentElement.matches(":hover, :focus-within")) tip.removeAttribute("data-state");
  }
}

// --- a list with a search ----------------------------------------------------

const CONTROL = "input, a[href], button";
const rowOf = (control) => control.closest("label, li") ?? control;
const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

// Whether `text` holds every word of `asked`, whatever the case and the accents.
export function holds(text, asked) {
  const all = plain(text);
  return plain(asked).split(/\s+/).every((word) => all.includes(word));
}

const listOf = (field) => document.getElementById(field.dataset.filter);
const fieldOf = (list) => list && document.querySelector(`[data-filter="${CSS.escape(list.id)}"]`);
const rowsShown = (list) => [...list.querySelectorAll(CONTROL)].filter((c) => !c.disabled && !rowOf(c).hidden);

function filter(field) {
  const list = listOf(field);
  for (const control of list.querySelectorAll(CONTROL)) {
    const row = rowOf(control);
    row.hidden = !holds(row.textContent, field.value);
  }
  for (const group of list.querySelectorAll("fieldset, ul")) {
    group.hidden = !group.querySelector(":is(label, li):not([hidden])");
  }
  const shown = rowsShown(list).length;
  const none = document.querySelector(`[data-empty="${CSS.escape(list.id)}"]`);
  if (none) none.hidden = shown > 0;
  return shown;
}

function filterKey(e, field) {
  if (e.isComposing || modified(e)) return;
  const shown = rowsShown(listOf(field));
  if (e.key === "Enter") {
    // Enter in a field sends its form, and this one belongs to none of its answers.
    e.preventDefault();
    if (field.value.trim()) shown[0]?.click();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    shown.at(e.key === "ArrowDown" ? 0 : -1)?.focus();
  }
}

function rowKey(e, control, field) {
  if (e.isComposing || modified(e)) return;
  const shown = rowsShown(listOf(field));
  const at = shown.indexOf(control);
  if (e.key === "Enter" && control.matches("input")) {
    e.preventDefault();
    control.click();
  } else if (e.key === "ArrowUp" && at === 0) {
    e.preventDefault();
    field.focus();
  } else if (e.key.length === 1 && e.key !== " ") {
    field.focus();
  } else {
    // A radio's own arrow keys pick as they move, which would close the panel.
    if (e.key.startsWith("Arrow")) e.preventDefault();
    const to = moveBy(e.key, at, shown.length, { vertical: true });
    if (to < 0) return;
    e.preventDefault();
    shown[to].focus();
  }
}

function syncChosen(root = document) {
  for (const el of root.querySelectorAll("[data-chosen]")) {
    const list = document.getElementById(el.dataset.chosen);
    const labels = [...(list?.querySelectorAll("input:checked") ?? [])].map((c) => rowOf(c).textContent.trim());
    el.textContent = labels.join(", ") || el.dataset.none || "";
  }
}

const filteredBy = (control) => {
  for (let at = control.parentElement; at; at = at.parentElement) {
    const field = at.id && fieldOf(at);
    if (field) return field;
  }
  return null;
};

// --- a choice kept on the document -------------------------------------------

const storage = (use) => {
  try {
    return use(localStorage);
  } catch {
    return null;
  }
};

const valuesOf = (btn) => [...btn.querySelectorAll("[data-value]")].map((c) => c.getAttribute("data-value"));

function showChoice(value, btn) {
  const root = document.documentElement;
  if (value) root.setAttribute(btn.dataset.cycle, value);
  else root.removeAttribute(btn.dataset.cycle);
  for (const c of btn.querySelectorAll("[data-value]")) {
    c.setAttribute("data-state", c.dataset.value === value ? "active" : "inactive");
  }
}

function syncChoices() {
  for (const btn of document.querySelectorAll("[data-cycle]")) {
    const kept = storage((s) => s.getItem(btn.dataset.store)) ?? "";
    showChoice(valuesOf(btn).includes(kept) ? kept : "", btn);
  }
}

function cycle(btn) {
  const values = valuesOf(btn);
  const now = document.documentElement.getAttribute(btn.dataset.cycle) ?? "";
  const value = values[(values.indexOf(now) + 1) % values.length];
  storage((s) => (value ? s.setItem(btn.dataset.store, value) : s.removeItem(btn.dataset.store)));
  syncChoices();
  announce(btn.innerText);
}

// --- copy --------------------------------------------------------------------

export function nearestSource(btn) {
  for (let at = btn.parentElement; at; at = at.parentElement) {
    const found = at.querySelector("[data-copy-source]");
    if (found) return found;
  }
  return null;
}

let region = null;
let saying = 0;

// A region has to stand in the page before its text changes for a reader to say it, and a
// modal dialog silences every region outside it.
function announce(message) {
  const host = [...document.querySelectorAll("dialog:modal")].at(-1) ?? document.body;
  clearTimeout(saying);
  if (region?.parentElement === host) {
    region.textContent = message;
    return;
  }
  if (!region) {
    region = document.createElement("div");
    region.setAttribute("role", "status");
    // Styles set from a script pass a policy that refuses style attributes in markup.
    Object.assign(region.style, { position: "absolute", width: "1px", height: "1px", overflow: "hidden", clipPath: "inset(50%)" });
  }
  region.textContent = "";
  host.append(region);
  saying = setTimeout(() => (region.textContent = message), HEARD_MS);
}

const labels = new WeakMap();

async function copy(btn) {
  const source = nearestSource(btn);
  if (!source) return;
  const ok = await navigator.clipboard?.writeText(source.textContent.trim()).then(() => true, () => false);
  if (!ok) getSelection().selectAllChildren(source);
  const said = btn.getAttribute(ok ? "data-done" : "data-failed") ?? "";
  const was = labels.get(btn) ?? { text: btn.textContent };
  clearTimeout(was.timer);
  btn.textContent = said;
  btn.setAttribute("data-state", ok ? "copied" : "failed");
  announce(said);
  was.timer = setTimeout(() => {
    btn.textContent = was.text;
    btn.removeAttribute("data-state");
    labels.delete(btn);
  }, SPOKEN_MS);
  labels.set(btn, was);
}

// --- messages ----------------------------------------------------------------

// The seconds each shown message has left, Infinity for one that stays.
const left = new Map();
const watched = new WeakSet();
let ticking = 0;
let before = null;

function hide(el) {
  const held = el.contains(document.activeElement);
  el.hidden = true;
  el.dispatchEvent(new Event("close"));
  if (held && before?.isConnected) before.focus();
}

// The text of `toast` without its buttons', a space between two elements.
function saidBy(toast) {
  const texts = document.createTreeWalker(toast, NodeFilter.SHOW_TEXT);
  const said = [];
  while (texts.nextNode()) {
    if (!texts.currentNode.parentElement.closest("button")) said.push(texts.currentNode.data.trim());
  }
  return said.filter(Boolean).join(" ");
}

function tick() {
  for (const [toast, seconds] of left) {
    if (document.hidden || toast.closest("[data-toasts]")?.matches(":hover, :focus-within")) continue;
    left.set(toast, seconds - TICK_MS / 1000);
    if (seconds <= 0) hide(toast);
  }
}

function syncToasts() {
  const said = [];
  for (const toast of left.keys()) {
    if (toast.hidden || !toast.isConnected) left.delete(toast);
  }
  for (const box of document.querySelectorAll("[data-toasts]")) {
    if (!watched.has(box)) {
      watched.add(box);
      new MutationObserver(syncToasts).observe(box, { childList: true, subtree: true, attributeFilter: ["hidden"] });
    }
    const shown = [...box.querySelectorAll("[data-lasts]:not([hidden])")];
    const fresh = shown.filter((toast) => !left.has(toast));
    for (const toast of fresh) {
      left.set(toast, Number(toast.dataset.lasts) || Infinity);
      said.push(saidBy(toast));
    }
    // Opened again, the box stands over a dialog that was opened after it.
    if (box.matches(":popover-open") && (shown.length === 0 || (fresh.length > 0 && !box.matches(":focus-within")))) box.hidePopover();
    if (shown.length > 0 && !box.matches(":popover-open")) box.showPopover();
  }
  if (said.length > 0) announce(said.join(". "));
  if (left.size > 0) ticking ||= setInterval(tick, TICK_MS);
  else ticking = clearInterval(ticking) ?? 0;
}

function toastKey(e) {
  const box = [...document.querySelectorAll("[data-toasts]:popover-open")].find((b) => b.dataset.hotkey === e.key);
  if (box) {
    e.preventDefault();
    box.focus();
  }
  const toast = e.key === "Escape" && e.target.closest?.("[data-toasts] [data-lasts]");
  if (toast) hide(toast);
}

// --- the section being read --------------------------------------------------

function spy() {
  for (const nav of document.querySelectorAll("[data-spy]")) {
    let current = null;
    let last = null;
    for (const link of nav.querySelectorAll('a[href^="#"]')) {
      const section = named(link.hash);
      if (!section) continue;
      last = link;
      if (!current || section.getBoundingClientRect().top <= innerHeight * SPY_LINE) current = link;
    }
    const end = innerHeight + scrollY >= document.documentElement.scrollHeight - 2;
    if (end && scrollY > 0) current = last;
    const old = nav.querySelector('[aria-current="location"]');
    if (old === current) continue;
    old?.removeAttribute("aria-current");
    current?.setAttribute("aria-current", "location");
    if (current) keepInView(current);
  }
}

// Scrolls the box around `link` as far as it takes to show it, and never the page.
function keepInView(link) {
  for (let box = link.parentElement; box && box !== document.body; box = box.parentElement) {
    if (box.scrollHeight <= box.clientHeight + 1 || getComputedStyle(box).overflowY === "visible") continue;
    const at = link.getBoundingClientRect();
    const seen = box.getBoundingClientRect();
    if (at.top < seen.top) box.scrollTop -= seen.top - at.top;
    else if (at.bottom > seen.bottom) box.scrollTop += at.bottom - seen.bottom;
    return;
  }
}

// --- the document ------------------------------------------------------------

function refresh() {
  syncTabs();
  syncChoices();
  syncChosen();
  syncToasts();
  spy();
}

if (typeof document !== "undefined") {
  document.addEventListener("input", (e) => {
    if (!e.target.matches("[data-filter]")) return;
    const shown = filter(e.target);
    if (e.target.dataset.count) announce(e.target.dataset.count.replace("#", shown));
  });
  document.addEventListener("change", (e) => {
    if (e.target.matches("input") && filteredBy(e.target)) syncChosen();
  });
  // The controls hold their first values only after the event.
  document.addEventListener("reset", () => setTimeout(syncChosen));
  document.addEventListener("click", (e) => {
    // A radio that is picked already sends no change event, and closes its panel all the same.
    if (e.target.matches('[type="radio"]') && filteredBy(e.target)) e.target.closest(":popover-open")?.hidePopover();
    const tab = e.target.closest('[role="tab"][aria-controls]');
    if (tab) return tabClick(e, tab);
    const btn = e.target.closest("[data-copy]");
    if (btn) return copy(btn);
    const step = e.target.closest("[data-cycle]");
    if (step) return cycle(step);
    const menu = e.target.closest('[role="menuitem"]')?.closest('[role="menu"]');
    if (menu?.matches(":popover-open")) menu.hidePopover();
  });
  // A toggle event does not bubble, so the document hears it on the way down.
  document.addEventListener(
    "toggle",
    (e) => {
      if (e.newState === "open" && e.target.matches('[role="menu"]')) itemsOf(e.target)[0]?.focus();
    },
    true
  );
  // The toggle event comes in a task of its own, after the panel has shown the old search.
  document.addEventListener(
    "beforetoggle",
    (e) => {
      const field = e.newState === "open" && e.target.querySelector("[data-filter]");
      if (field?.value) {
        field.value = "";
        filter(field);
      }
    },
    true
  );
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeTips();
    toastKey(e);
    if (e.target.matches?.("[data-filter]")) return filterKey(e, e.target);
    const field = e.target.matches?.(CONTROL) && filteredBy(e.target);
    if (field) return rowKey(e, e.target, field);
    const tab = e.target.closest?.('[role="tab"][aria-controls]');
    if (tab) return tabKey(e, tab);
    const item = e.target.closest?.('[role="menuitem"]');
    if (item?.closest('[role="menu"]')) return menuKey(e, item);
    const opener = e.target.closest?.('[aria-haspopup="menu"][popovertarget]');
    if (opener) openMenu(e, opener);
  });
  document.addEventListener("pointerover", reopenTips);
  document.addEventListener("focusin", reopenTips);
  document.addEventListener("focusin", (e) => {
    if (e.target.closest("[data-toasts]") && !e.relatedTarget?.closest("[data-toasts]")) before = e.relatedTarget;
  });
  // A command event does not bubble either.
  document.addEventListener(
    "command",
    (e) => {
      if (e.command === "--show") e.target.hidden = false;
      else if (e.command === "--hide") hide(e.target);
    },
    true
  );
  let asked = false;
  const soon = () => {
    if (asked) return;
    asked = true;
    requestAnimationFrame(() => {
      asked = false;
      spy();
    });
  };
  addEventListener("scroll", soon, { passive: true });
  addEventListener("resize", soon, { passive: true });
  addEventListener("hashchange", () => syncTabs());
  document.addEventListener("vyrn:nav-end", refresh);
  refresh();
}
