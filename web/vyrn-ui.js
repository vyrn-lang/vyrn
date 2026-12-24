// vyrn-ui.js - what the components of std/components cannot do from HTML alone.
//
// Plain, dependency-free JavaScript, a sibling of vyrn-nav.js. It reads roles and
// attributes and names no component, so any markup that states the same thing gets the
// same behaviour:
//
//   role="tablist"      a tab shows the pane its aria-controls names; arrow keys, Home
//                       and End move along aria-orientation and the text direction
//   data-copy           a button copies the nearest data-copy-source, says data-done or
//                       data-failed for a moment and announces it
//   data-spy            the link to the section being read gets aria-current="location"
//
// Every listener sits on the document, so markup that arrives later needs no setup.
// Without this file the tabs are links to their panes and the copy button is what a
// page chooses to leave out.

const SPOKEN_MS = 1600;
const SPY_LINE = 0.25;

const own = (root, sel, within) => [...root.querySelectorAll(sel)].filter((el) => el.closest(within) === root);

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
  const target = location.hash.length > 1 && document.getElementById(decodeURIComponent(location.hash.slice(1)));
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
  if (e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  e.preventDefault();
  select(tab.closest('[role="tablist"]'), tab);
}

function tabKey(e, tab) {
  if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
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

// --- copy --------------------------------------------------------------------

export function nearestSource(btn) {
  for (let at = btn.parentElement; at; at = at.parentElement) {
    const found = at.querySelector("[data-copy-source]");
    if (found) return found;
  }
  return null;
}

let region = null;

// A region has to stand in the page before its text changes for a reader to say it.
function announce(message) {
  if (!region?.isConnected) {
    region = document.createElement("div");
    region.setAttribute("role", "status");
    // Styles set from a script pass a policy that refuses style attributes in markup.
    Object.assign(region.style, { position: "absolute", width: "1px", height: "1px", overflow: "hidden", clipPath: "inset(50%)" });
    document.body.append(region);
  }
  region.textContent = message;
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

// --- the section being read --------------------------------------------------

function spy() {
  for (const nav of document.querySelectorAll("[data-spy]")) {
    let current = null;
    let last = null;
    for (const link of nav.querySelectorAll('a[href^="#"]')) {
      const section = document.getElementById(decodeURIComponent(link.hash.slice(1)));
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
  }
}

// --- the document ------------------------------------------------------------

function refresh() {
  syncTabs();
  spy();
}

if (typeof document !== "undefined") {
  document.addEventListener("click", (e) => {
    const tab = e.target.closest('[role="tab"][aria-controls]');
    if (tab) return tabClick(e, tab);
    const btn = e.target.closest("[data-copy]");
    if (btn) copy(btn);
  });
  document.addEventListener("keydown", (e) => {
    const tab = e.target.closest?.('[role="tab"][aria-controls]');
    if (tab) tabKey(e, tab);
  });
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
