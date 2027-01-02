// vyrn-ui.js - what the components of std/components cannot do from HTML alone.
//
// Plain, dependency-free JavaScript, a sibling of vyrn-nav.js. It reads roles and
// attributes and names no component, so any markup that states the same thing gets the
// same behaviour:
//
//   role="tablist"      a tab shows the pane its aria-controls names; arrow keys, Home
//                       and End move along aria-orientation and the text direction
//   role="menu"         a popover menu takes focus when it opens; arrow keys, Home, End
//                       and letters move, Tab and a chosen item close it. An item that opens
//                       a list of its own does so with the arrow key along the text and under
//                       a resting pointer
//   data-menu           a right click, a long press and the menu key open the menu it names
//                       at the pointer
//   aria-keyshortcuts   the keys press the button from anywhere on the page
//   role="menubar"      one stop of the Tab key; arrow keys move along it and into its lists
//   role="tooltip"      Escape closes a shown tip, or a card with data-card, until the
//                       pointer or the focus leaves it
//   data-filter         a search field shows the choices of the list it names that hold every
//                       word typed; arrow keys move through them, Enter picks the first, and
//                       the panel around the list closes once one of a set of radios is picked,
//                       and the dialog around it once a link or a button is
//   data-chosen         an element shows the labels of what is checked in the list it names
//   data-tags           what is typed into a field becomes tags in the list beside it, on Enter,
//                       a comma or when the focus leaves, and the field it names holds them with
//                       a comma between two. Backspace goes back to a tag and removes it
//   data-slides         the buttons beside a row of slides go to the slide before and after, and
//                       the text between them says which one is shown
//   role="separator"    one with an aria-valuenow moves with the arrow keys, Home, End and the
//                       pointer, and its parent's --at is the share of the pane before it
//   data-all            a checkbox stands for all those in its list item: it checks them all,
//                       and is half checked when some of them are
//   data-tree           a tree of folders (<details>) and files is one stop of the Tab key: the
//                       arrow keys, Home and End move through the rows that show, and the ones
//                       along the text open and close a folder. A search field in it leaves the
//                       rows whose data-path holds every word typed, and Escape clears it. A
//                       letter typed on a row goes on in the field
//   command             the commands --show and --hide of a button show and hide the element
//                       its commandfor names
//   data-toasts         a box shows its messages over the page and has them read out; one with
//                       data-lasts goes after that many seconds, which stop while the pointer
//                       or the focus is in the box, and sends a close event. The key in
//                       data-hotkey moves the focus to the box, and Escape closes a message
//   data-dates          a month of days fills the date field it names, or that and the one in
//                       data-until with a range. The fields hold the value and the bounds, and
//                       the lang of the page sets the names and the first day of the week.
//                       Arrow keys move by day and week, Home and End to the ends of the week,
//                       PageUp and PageDown by month, with Shift by year
//   data-cycle          a button steps the attribute it names on <html> through the
//                       data-value of its children, and keeps the choice in data-store
//   data-copy           a button copies the nearest data-copy-source, says data-done or
//                       data-failed for a moment and announces it
//   data-spy            the link to the section being read gets aria-current="location",
//                       and the box it scrolls in keeps it in view
//
// Every listener sits on the document, so markup that arrives later needs no setup. What is drawn
// here, such as the days of a month, is drawn at the start, after a navigation (`vyrn:nav-end`)
// and after each change of a view that a program builds (`vyrn:view`).
// A page that must not flash the default first sets the stored value itself, in <head>.
// Without this file a menu and a dialog still open and close, the tabs are links to
// their panes, and the copy and theme buttons are hidden.

const SPOKEN_MS = 1600;
const TICK_MS = 200;
const HEARD_MS = 100;
const REST_MS = 150;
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

// The hash wins, as it does for the CSS that shows a pane without this file, but not over a choice
// made since, which `fresh` leaves alone.
function syncTabs(fresh) {
  const hash = named(location.hash);
  for (const list of document.querySelectorAll('[role="tablist"]')) {
    const tabs = tabsOf(list);
    const target = fresh && tabs.some((t) => paneOf(t)?.hasAttribute("data-state")) ? null : hash;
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

const MENU = '[role="menu"], [role="menubar"]';
const isBar = (menu) => menu?.getAttribute("role") === "menubar";
const itemsOf = (menu) => own(menu, '[role="menuitem"]', MENU);

const menuAround = (menu) => menu.parentElement.closest(MENU);
const openerOf = (menu) => document.querySelector(`[popovertarget="${CSS.escape(menu.id)}"]`);

function outermost(menu) {
  let top = menu;
  while (menuAround(top) && !isBar(menuAround(top))) top = menuAround(top);
  return top;
}

function closeMenus(menu) {
  const top = outermost(menu);
  if (top.matches(":popover-open")) top.hidePopover();
}

// A bar is one stop of the Tab key, which stays at the item last used.
function stopAt(bar, item) {
  for (const other of itemsOf(bar)) other.tabIndex = other === item ? 0 : -1;
}

function syncBars() {
  for (const bar of document.querySelectorAll('[role="menubar"]')) {
    const items = itemsOf(bar);
    stopAt(bar, items.find((item) => item.getAttribute("tabindex") === "0") ?? items[0]);
  }
}

// Moves along a bar from `item`, and opens the next list when one was open.
function alongBar(bar, item, by) {
  const items = itemsOf(bar);
  const next = items[(items.indexOf(item) + by + items.length) % items.length];
  const open = bar.querySelector(":popover-open");
  open?.hidePopover();
  next.focus();
  if (open && next.popoverTargetElement) openSub(next);
}

// A click, and not showPopover, makes the item the anchor of the list it opens.
function openSub(item) {
  if (!item.popoverTargetElement.matches(":popover-open")) item.click();
}

let resting = 0;

// The pointer opens a list by resting on its item. It may cross other items on its way into
// the list, so nothing closes until it rests on one.
function restOn(e) {
  if (e.pointerType !== "mouse") return;
  clearTimeout(resting);
  const item = e.target.closest?.('[role="menuitem"]');
  const menu = item?.closest(MENU);
  if (isBar(menu)) {
    if (item.popoverTargetElement && menu.querySelector(":popover-open")) openSub(item);
    return;
  }
  if (!menu?.matches(":popover-open")) return;
  resting = setTimeout(() => {
    if (!menu.matches(":popover-open")) return;
    if (item.popoverTargetElement) return openSub(item);
    const open = menu.querySelector('[role="menu"]:popover-open');
    if (open) {
      open.hidePopover();
      item.focus();
    }
  }, REST_MS);
}

let pressing = false;
let asking = null;

function menuAt(e, area) {
  const menu = document.getElementById(area.dataset.menu);
  if (!menu) return;
  e.preventDefault();
  asking = () => {
    if (menu.matches(":popover-open")) menu.hidePopover();
    menu.showPopover();
    const { width, height } = menu.getBoundingClientRect();
    const x = getComputedStyle(menu).direction === "rtl" ? e.clientX - width : e.clientX;
    const within = (at, size, room) => `${Math.max(0, Math.min(at, room - size))}px`;
    Object.assign(menu.style, { left: within(x, width, innerWidth), top: within(e.clientY, height, innerHeight) });
  };
  if (!pressing) answer();
}

// Some systems ask for the menu while the button is down, and a popover that opens then is
// closed as the button comes up.
function answer() {
  const open = asking;
  asking = null;
  if (open) setTimeout(open);
}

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
  const menu = item.closest(MENU);
  if (e.key === "Tab") return isBar(menu) || closeMenus(menu);
  const [into, out] = getComputedStyle(menu).direction === "rtl" ? ["ArrowLeft", "ArrowRight"] : ["ArrowRight", "ArrowLeft"];
  const top = outermost(menu);
  const bar = isBar(menu) ? menu : menuAround(top);
  if (isBar(menu) && ["ArrowDown", "ArrowUp"].includes(e.key) && item.popoverTargetElement) {
    e.preventDefault();
    return openSub(item);
  }
  // From a list the bar opened, the arrow keys go on along the bar.
  if (bar && ((e.key === into && !item.popoverTargetElement) || (e.key === out && (menu === bar || menu === top)) || (e.key === into && menu === bar))) {
    e.preventDefault();
    return alongBar(bar, menu === bar ? item : openerOf(top), e.key === into ? 1 : -1);
  }
  if (e.key === into && item.popoverTargetElement) {
    e.preventDefault();
    return openSub(item);
  }
  if (e.key === out && menuAround(menu)) {
    e.preventDefault();
    return menu.hidePopover();
  }
  // The browser presses a button with Space, and scrolls the page from a link.
  if (e.key === " " && item.matches("a")) {
    e.preventDefault();
    return item.click();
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
  for (const tip of document.querySelectorAll('[role="tooltip"], [data-card]')) {
    if (getComputedStyle(tip).visibility === "visible") tip.setAttribute("data-state", "closed");
  }
}

// A tip closed by Escape may show again once neither the pointer nor the focus is on its holder.
function reopenTips() {
  for (const tip of document.querySelectorAll('[data-state="closed"]:is([role="tooltip"], [data-card])')) {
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
    group.hidden = [...group.querySelectorAll(CONTROL)].every((control) => rowOf(control).hidden);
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

// --- keys that press a button ------------------------------------------------

// Whether the key event `e` is one of `keys`, such as "Control+K Meta+K". A keyboard that
// types no Latin letters is read by the place of the key.
export function isShortcut(keys, e) {
  return keys.split(" ").some((one) => {
    const parts = one.split("+");
    const key = parts.pop();
    const typed = /^[\x21-\x7e]$/.test(e.key) ? e.key.toUpperCase() === key : e.code === `Key${key}` || e.code === `Digit${key}`;
    return typed && [["Control", e.ctrlKey], ["Alt", e.altKey], ["Meta", e.metaKey], ["Shift", e.shiftKey]].every(([name, on]) => parts.includes(name) === on);
  });
}

function pressShortcut(e) {
  const button = !e.repeat && [...document.querySelectorAll("button[aria-keyshortcuts]")].find((b) => isShortcut(b.getAttribute("aria-keyshortcuts"), e));
  if (!button) return false;
  e.preventDefault();
  button.click();
  return true;
}

// --- a list of tags ----------------------------------------------------------

// The tags in `text`, each once, with a comma between two.
export function tagsIn(text) {
  return [...new Set(text.split(",").map((tag) => tag.trim()).filter(Boolean))];
}

const heldBy = (entry) => document.getElementById(entry.dataset.tags);
const listAt = (entry) => entry.parentElement.querySelector("ul");

function drawTags(entry) {
  const row = (tag) => element("li", {}, element("span", {}, tag), element("button", { type: "button", "aria-label": entry.dataset.remove.replace("#", () => tag), "data-tag": tag }, "\u00d7"));
  listAt(entry).replaceChildren(...tagsIn(heldBy(entry).value).map(row));
}

// A list that shows its tags is left alone, and with it the focus on one of them.
function syncTags() {
  for (const entry of document.querySelectorAll("[data-tags]")) {
    const shown = [...listAt(entry).querySelectorAll("[data-tag]")].map((button) => button.dataset.tag);
    if (shown.join() !== tagsIn(heldBy(entry).value).join()) drawTags(entry);
  }
}

function setTags(entry, tags, said, which) {
  fill(heldBy(entry), tags.join(", "));
  drawTags(entry);
  announce(said.replace("#", () => which.join(", ")));
}

function addTags(entry) {
  const had = tagsIn(heldBy(entry).value);
  const fresh = tagsIn(entry.value).filter((tag) => !had.includes(tag));
  entry.value = "";
  if (fresh.length > 0) setTags(entry, [...had, ...fresh], entry.dataset.added, fresh);
}

function removeTag(button) {
  const entry = button.closest("ul").parentElement.querySelector("[data-tags]");
  const tags = tagsIn(heldBy(entry).value);
  const at = tags.indexOf(button.dataset.tag);
  setTags(entry, tags.toSpliced(at, 1), entry.dataset.removed, [button.dataset.tag]);
  (listAt(entry).querySelectorAll("button")[at] ?? entry).focus();
}

function tagKey(e, at) {
  if (e.isComposing || modified(e)) return;
  const box = at.closest("ul")?.parentElement ?? at.parentElement;
  const stops = [...box.querySelectorAll("[data-tag], [data-tags]")];
  const entry = stops.at(-1);
  if (at === entry) {
    if (e.key === "Enter" && entry.value.trim()) {
      e.preventDefault();
      return addTags(entry);
    }
    const back = getComputedStyle(box).direction === "rtl" ? "ArrowRight" : "ArrowLeft";
    if (entry.value || stops.length < 2 || (e.key !== "Backspace" && e.key !== back)) return;
    e.preventDefault();
    return stops.at(-2).focus();
  }
  if (e.key === "Backspace" || e.key === "Delete") {
    e.preventDefault();
    return removeTag(at);
  }
  if (e.key.length === 1 && e.key !== " ") return entry.focus();
  const to = moveBy(e.key, stops.indexOf(at), stops.length, { rtl: getComputedStyle(box).direction === "rtl" });
  if (to < 0) return;
  e.preventDefault();
  stops[to].focus();
}

// --- slides ------------------------------------------------------------------

// The slides are as wide as their row, which the browser scrolls, right to left as below zero.
function slideAt(row) {
  return Math.min(row.children.length - 1, Math.round(Math.abs(row.scrollLeft) / row.clientWidth || 0));
}

function drawSlides(row) {
  const at = slideAt(row);
  const all = row.children.length;
  const box = row.parentElement;
  for (const button of box.querySelectorAll("[data-slide]")) {
    const to = at + Number(button.dataset.slide);
    // A button that turns disabled under the focus would lose it.
    button.setAttribute("aria-disabled", String(to < 0 || to >= all));
  }
  const place = box.querySelector("[data-place]");
  const text = place.dataset.place.replace("#", at + 1).replace("#", all);
  if (place.textContent === text) return;
  const first = !place.textContent;
  place.textContent = text;
  if (!first) announce(text);
}

function syncSlides() {
  for (const row of document.querySelectorAll("[data-slides]")) drawSlides(row);
}

function slide(button) {
  const row = document.getElementById(button.getAttribute("aria-controls"));
  if (button.getAttribute("aria-disabled") === "true") return;
  row.children[slideAt(row) + Number(button.dataset.slide)].scrollIntoView({ block: "nearest", inline: "start" });
}

// --- two panes ---------------------------------------------------------------

const BAR = '[role="separator"][aria-valuenow]';
const BAR_STEP = 5;

function moveBar(bar, percent) {
  const [min, max] = ["min", "max"].map((name) => Number(bar.getAttribute(`aria-value${name}`)));
  const at = Math.round(Math.max(min, Math.min(max, percent)));
  bar.setAttribute("aria-valuenow", at);
  bar.parentElement.style.setProperty("--at", `${at}%`);
}

const isAcross = (bar) => bar.getAttribute("aria-orientation") === "horizontal";
const isRtl = (el) => getComputedStyle(el).direction === "rtl";

function barKey(e, bar) {
  if (modified(e)) return;
  const [back, on] = isAcross(bar) ? ["ArrowUp", "ArrowDown"] : isRtl(bar) ? ["ArrowRight", "ArrowLeft"] : ["ArrowLeft", "ArrowRight"];
  const at = Number(bar.getAttribute("aria-valuenow"));
  const to = { [back]: at - BAR_STEP, [on]: at + BAR_STEP, Home: 0, End: 100 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  moveBar(bar, to);
}

function dragBar(e, bar) {
  const box = bar.parentElement.getBoundingClientRect();
  if (isAcross(bar)) moveBar(bar, (100 * (e.clientY - box.top)) / box.height);
  else moveBar(bar, (100 * (isRtl(bar) ? box.right - e.clientX : e.clientX - box.left)) / box.width);
}

// --- a tree of files ---------------------------------------------------------

const TREE_ROW = "[data-tree] :is(summary, a, button)[data-path]";
const treeRowsOf = (tree) => [...tree.querySelectorAll("[data-path]")].filter((row) => row.checkVisibility());
const folderOf = (row) => row.closest("details");

// The rows of each tree but one leave the order of the Tab key.
function syncTrees(root = document) {
  for (const tree of root.querySelectorAll("[data-tree]")) {
    const rows = treeRowsOf(tree);
    const stop = rows.find((row) => row === document.activeElement) ?? rows.find((row) => row.ariaCurrent) ?? rows[0];
    for (const row of tree.querySelectorAll("[data-path]")) row.tabIndex = row === stop ? 0 : -1;
  }
}

function treeKey(e, row) {
  if (modified(e)) return;
  const tree = row.closest("[data-tree]");
  const rows = treeRowsOf(tree);
  const at = rows.indexOf(row);
  const rtl = getComputedStyle(tree).direction === "rtl";
  const [into, out] = rtl ? ["ArrowLeft", "ArrowRight"] : ["ArrowRight", "ArrowLeft"];
  const folder = row.matches("summary") ? folderOf(row) : null;
  let to = null;
  if (e.key === into || e.key === out) {
    if (folder && folder.open !== (e.key === into)) folder.open = !folder.open;
    else if (e.key === out) to = (folder ? folder.parentElement : row).closest("details")?.querySelector("summary");
    else if (folder) to = rows[at + 1];
  } else {
    const next = moveBy(e.key, at, rows.length, { vertical: true });
    if (next < 0) {
      // A letter goes on in the search field, which has the focus before the letter is typed.
      if (/^\S$/u.test(e.key)) tree.querySelector(':scope > [type="search"]')?.focus();
      return;
    }
    // The ends are ends: a long tree does not start over.
    if (!(e.key === "ArrowUp" && next > at) && !(e.key === "ArrowDown" && next < at)) to = rows[next];
  }
  e.preventDefault();
  to?.focus();
}

// Shows the rows of `tree` that hold the words `asked`, in folders opened for it, and all of them for no words.
export function filterTree(tree, asked) {
  const on = asked.trim() !== "";
  for (const item of tree.querySelectorAll("li")) {
    const row = item.querySelector(":scope > [data-path]");
    if (row) item.hidden = on && !holds(row.dataset.path, asked);
  }
  // From the inside out, so that a folder knows which of its folders stay.
  for (const folder of [...tree.querySelectorAll("details")].reverse()) {
    folder.parentElement.hidden = on && !folder.querySelector(":scope > ul > li:not([hidden])");
    if (on) {
      folder.dataset.was ??= folder.open;
      folder.open = true;
    } else if (folder.dataset.was) {
      folder.open = folder.dataset.was === "true";
      delete folder.dataset.was;
    }
  }
  syncTrees(tree.parentElement);
}

function treeFieldKey(e, field) {
  const tree = field.closest("[data-tree]");
  const files = treeRowsOf(tree).filter((row) => !row.matches("summary"));
  if (e.isComposing) return;
  if (e.key === "Escape" && field.value) {
    field.value = "";
    filterTree(tree, "");
  } else if (e.key === "ArrowDown") treeRowsOf(tree)[0]?.focus();
  else if (e.key === "Enter" && field.value) files[0]?.click();
  else return;
  e.preventDefault();
}

// --- a tree of checkboxes ----------------------------------------------------

const partsOf = (all) => [...all.closest("li").querySelectorAll('[type="checkbox"]:not([data-all], :disabled)')];

function syncAlls() {
  for (const all of document.querySelectorAll("[data-all]")) {
    const parts = partsOf(all);
    const on = parts.filter((part) => part.checked).length;
    all.checked = on > 0 && on === parts.length;
    all.indeterminate = on > 0 && on < parts.length;
  }
}

let telling = false;

// Every box is set before any change is told, so a listener meets the group as it ends up,
// and the boxes of the groups are drawn once and not once for each row.
function checkAll(all) {
  const { checked } = all;
  const moved = partsOf(all).filter((part) => part.checked !== checked);
  for (const part of moved) part.checked = checked;
  syncAlls();
  telling = true;
  for (const part of moved) part.dispatchEvent(new Event("change", { bubbles: true }));
  telling = false;
}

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
  // The nodes themselves come back, because a program that shows them still writes to them.
  const was = labels.get(btn) ?? { nodes: [...btn.childNodes] };
  clearTimeout(was.timer);
  btn.replaceChildren(said);
  btn.setAttribute("data-state", ok ? "copied" : "failed");
  announce(said);
  was.timer = setTimeout(() => {
    btn.replaceChildren(...was.nodes);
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

// --- a calendar --------------------------------------------------------------

const DAY_MS = 86400000;

// A day is the time of its midnight in UTC, which no change of the clocks moves.
export const dayOf = (text) => (/^\d{4}-\d\d-\d\d$/.test(text) ? Date.parse(text) : NaN);
export const textOf = (day) => new Date(day).toISOString().slice(0, 10);

// The day `date` of the `month`, counted from 0, of `year`. `Date.UTC` reads the years 0 to 99 as
// those from 1900, and a date field holds such a year while one is typed.
const utcDay = (year, month, date) => new Date(0).setUTCFullYear(year, month, date);

// `day` moved by `months`, held to the length of the month it comes to.
export function addMonths(day, months) {
  const from = new Date(day);
  const first = utcDay(from.getUTCFullYear(), from.getUTCMonth() + months, 1);
  const to = new Date(first);
  const length = new Date(utcDay(to.getUTCFullYear(), to.getUTCMonth() + 1, 0)).getUTCDate();
  return first + (Math.min(from.getUTCDate(), length) - 1) * DAY_MS;
}

// The weeks of the month of `day` as rows of seven, null for a place outside the month.
// `first` is the day a week starts with, 1 for Monday to 7 for Sunday.
export function weeksOf(day, first) {
  const start = addMonths(day, 0) - (new Date(day).getUTCDate() - 1) * DAY_MS;
  const stop = addMonths(start, 1);
  const lead = (new Date(start).getUTCDay() - first + 7) % 7;
  const weeks = [];
  for (let at = start - lead * DAY_MS; at < stop; at += 7 * DAY_MS) {
    weeks.push([0, 1, 2, 3, 4, 5, 6].map((k) => at + k * DAY_MS).map((d) => (d >= start && d < stop ? d : null)));
  }
  return weeks;
}

function firstDay(lang) {
  const locale = new Intl.Locale(lang);
  return (locale.getWeekInfo?.() ?? locale.weekInfo)?.firstDay ?? 1;
}

const langOf = (el) => {
  const lang = el.closest("[lang]")?.lang;
  try {
    if (lang && Intl.DateTimeFormat.supportedLocalesOf(lang).length > 0) return lang;
  } catch {
    // A `lang` that is no language tag, such as `en_US`, names none.
  }
  return navigator.language;
};

const today = () => {
  const now = new Date();
  return Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
};

// The day each calendar shows and moves from.
const shownDay = new WeakMap();
// The dates each calendar was last drawn for, as `datesOf` answers them.
const drawnFor = new WeakMap();
const sameDates = (a, b) =>
  ["from", "to", "min", "max"].every((name) => Object.is(a[name], b[name])) && [...a.taken].join() === [...b.taken].join();
// The bound the page gave the second field, which the first one narrows.
const givenMin = new WeakMap();

function datesOf(box) {
  const start = document.getElementById(box.dataset.dates);
  const end = box.dataset.until ? document.getElementById(box.dataset.until) : null;
  if (!start) return null;
  const last = end ?? start;
  return {
    start,
    end,
    from: dayOf(start.value),
    to: dayOf(last.value),
    min: dayOf(start.min),
    max: dayOf(last.max),
    taken: new Set((box.dataset.taken ?? "").split(" ").map(dayOf)),
  };
}

const held = (day, { min, max }) => Math.max(Number.isNaN(min) ? -Infinity : min, Math.min(Number.isNaN(max) ? Infinity : max, day));
const isFree = (day, dates) => held(day, dates) === day && !dates.taken.has(day);
const holdsTaken = (from, to, taken) => [...taken].some((day) => day >= from && day <= to);

function element(tag, attributes, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value !== null) el.setAttribute(name, value);
  }
  el.append(...children);
  return el;
}

function drawDates(box) {
  const dates = datesOf(box);
  if (!dates) return;
  drawnFor.set(box, dates);
  const lang = langOf(box);
  const say = (options) => new Intl.DateTimeFormat(lang, { timeZone: "UTC", calendar: "gregory", ...options });
  const at = held(shownDay.get(box) ?? (Number.isNaN(dates.from) ? today() : dates.from), dates);
  shownDay.set(box, at);
  const step = (months, name, sign) => {
    const button = element("button", { type: "button", "aria-label": name, "data-step": months }, sign);
    const edge = addMonths(at, months);
    const there = held(edge, dates);
    button.disabled = textOf(there).slice(0, 7) === textOf(at).slice(0, 7);
    return button;
  };
  const weeks = weeksOf(at, firstDay(lang));
  const full = weeks.find((week) => !week.includes(null));
  const month = say({ month: "long", year: "numeric" }).format(at);
  const long = say({ weekday: "long", day: "numeric", month: "long", year: "numeric" });
  const head = full.map((day) => element("th", { scope: "col", abbr: say({ weekday: "long" }).format(day) }, say({ weekday: "short" }).format(day)));
  const cell = (day) => {
    if (day === null) return element("td", {});
    const isFrom = day === dates.from;
    const isTo = day === dates.to;
    const button = element("button", {
      type: "button",
      "data-day": textOf(day),
      "aria-label": long.format(day),
      "aria-current": day === today() ? "date" : null,
      "aria-disabled": isFree(day, dates) ? null : "true",
      tabindex: day === at ? 0 : -1,
    }, String(new Date(day).getUTCDate()));
    const inside = isFrom || isTo || (day > dates.from && day < dates.to);
    return element("td", { role: "gridcell", "aria-selected": String(inside), "data-edge": isFrom || isTo ? "" : null }, button);
  };
  const rtl = getComputedStyle(box).direction === "rtl";
  const focused = box.contains(document.activeElement);
  const stepped = document.activeElement?.dataset?.step;
  box.replaceChildren(
    element("header", {}, step(-1, box.dataset.previous, rtl ? "\u203a" : "\u2039"), element("h2", {}, month), step(1, box.dataset.next, rtl ? "\u2039" : "\u203a")),
    element(
      "table",
      { role: "grid", "aria-label": month, "aria-multiselectable": dates.end ? "true" : null },
      element("thead", {}, element("tr", {}, ...head)),
      element("tbody", {}, ...weeks.map((week) => element("tr", {}, ...week.map(cell))))
    )
  );
  if (focused) (box.querySelector(`[data-step="${stepped}"]:enabled`) ?? box.querySelector('[data-day][tabindex="0"]')).focus();
}

// The browser holds back a form whose dates are taken, and one whose range ends before it starts.
function checkDates(box) {
  const dates = datesOf(box);
  if (!dates) return;
  const { start, end, from, to, taken } = dates;
  const bad = end ? holdsTaken(from, to, taken) : taken.has(from);
  (end ?? start).setCustomValidity(bad ? (box.dataset.refused ?? "") : "");
  if (!end) return;
  if (!givenMin.has(end)) givenMin.set(end, end.min);
  end.min = start.value || givenMin.get(end);
}

// With `fresh`, a calendar that is drawn for what its fields hold stays as it is, and one whose first
// day is another goes to its month.
function syncDates(fresh) {
  for (const box of document.querySelectorAll("[data-dates]")) {
    checkDates(box);
    const dates = datesOf(box);
    const was = drawnFor.get(box);
    if (fresh && was && dates) {
      if (sameDates(was, dates)) continue;
      if (was.from !== dates.from && !Number.isNaN(dates.from)) shownDay.set(box, dates.from);
    }
    drawDates(box);
  }
}

function fill(field, text) {
  if (field.value === text) return;
  field.value = text;
  for (const name of ["input", "change"]) field.dispatchEvent(new Event(name, { bubbles: true }));
}

function pickDay(box, day) {
  const dates = datesOf(box);
  shownDay.set(box, day);
  if (!isFree(day, dates)) return drawDates(box);
  const { start, end, from, to, taken } = dates;
  const closes = end && !Number.isNaN(from) && Number.isNaN(to) && day >= from && !holdsTaken(from, day, taken);
  if (closes) {
    fill(end, textOf(day));
    const range = new Intl.DateTimeFormat(langOf(box), { timeZone: "UTC", calendar: "gregory", dateStyle: "long" });
    announce(range.formatRange(from, day));
  } else {
    if (end) fill(end, "");
    fill(start, textOf(day));
  }
  drawDates(box);
  if (closes || !end) box.closest(":popover-open")?.hidePopover();
}

function dayKey(e, button) {
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const box = button.closest("[data-dates]");
  const day = dayOf(button.dataset.day);
  const week = [...button.closest("tr").querySelectorAll("[data-day]")];
  const on = getComputedStyle(box).direction === "rtl" ? -1 : 1;
  const years = e.shiftKey ? 12 : 1;
  const to = {
    ArrowLeft: () => day - on * DAY_MS,
    ArrowRight: () => day + on * DAY_MS,
    ArrowUp: () => day - 7 * DAY_MS,
    ArrowDown: () => day + 7 * DAY_MS,
    Home: () => dayOf(week[0].dataset.day),
    End: () => dayOf(week.at(-1).dataset.day),
    PageUp: () => addMonths(day, -years),
    PageDown: () => addMonths(day, years),
  }[e.key];
  if (!to) return;
  e.preventDefault();
  shownDay.set(box, held(to(), datesOf(box)));
  drawDates(box);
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

function refresh(fresh) {
  syncTabs(fresh);
  syncBars();
  syncChoices();
  syncChosen();
  syncToasts();
  syncDates(fresh);
  syncTags();
  syncSlides();
  syncAlls();
  syncTrees();
  spy();
}

if (typeof document !== "undefined") {
  document.addEventListener("input", (e) => {
    const box = e.target.matches('[type="date"]') && [...document.querySelectorAll("[data-dates]")].find((b) => [b.dataset.dates, b.dataset.until].includes(e.target.id));
    if (box) {
      const day = dayOf(e.target.value);
      if (!Number.isNaN(day)) shownDay.set(box, day);
      checkDates(box);
      drawDates(box);
    }
    if (e.target.matches("[data-tags]") && e.target.value.includes(",")) addTags(e.target);
    if (e.target.matches('[data-tree] > [type="search"]')) filterTree(e.target.parentElement, e.target.value);
    if (!e.target.matches("[data-filter]")) return;
    const shown = filter(e.target);
    if (e.target.dataset.count) announce(e.target.dataset.count.replace("#", shown));
  });
  document.addEventListener("change", (e) => {
    if (e.target.matches("input") && filteredBy(e.target)) syncChosen();
    if (e.target.matches("[data-all]")) checkAll(e.target);
    else if (e.target.matches('[type="checkbox"]') && !telling) syncAlls();
  });
  // The controls hold their first values only after the event.
  document.addEventListener("reset", () => setTimeout(() => (syncChosen(), syncDates(), syncTags(), syncAlls())));
  // An item that is off keeps the focus and does nothing: no handler below hears of it.
  document.addEventListener("click", (e) => {
    if (!e.target.closest?.('[role="menuitem"][aria-disabled="true"]')) return;
    e.preventDefault();
    e.stopImmediatePropagation();
  }, true);
  document.addEventListener("click", (e) => {
    // A radio that is picked already sends no change event, and closes its panel all the same.
    if (e.target.matches('[type="radio"]') && filteredBy(e.target)) e.target.closest(":popover-open")?.hidePopover();
    const day = e.target.closest("[data-dates] [data-day]");
    if (day) return pickDay(day.closest("[data-dates]"), dayOf(day.dataset.day));
    const turn = e.target.closest("[data-dates] [data-step]");
    if (turn) {
      const box = turn.closest("[data-dates]");
      shownDay.set(box, addMonths(shownDay.get(box), Number(turn.dataset.step)));
      drawDates(box);
      return announce(box.querySelector("h2").textContent);
    }
    const turned = e.target.closest("[data-slide]");
    if (turned) return slide(turned);
    const tag = e.target.closest("[data-tag]");
    if (tag) return removeTag(tag);
    const tab = e.target.closest('[role="tab"][aria-controls]');
    if (tab) return tabClick(e, tab);
    const btn = e.target.closest("[data-copy]");
    if (btn) return copy(btn);
    const step = e.target.closest("[data-cycle]");
    if (step) return cycle(step);
    const item = e.target.closest('[role="menuitem"]');
    const list = item?.popoverTargetElement;
    // The pointer has opened the list by resting here, so its click does not close it again.
    if (list && e.detail > 0 && item.closest('[role="menu"]') && list.matches(":popover-open")) e.preventDefault();
    else if (item && !list && item.closest('[role="menu"]')) closeMenus(item.closest('[role="menu"]'));
    const chosen = e.target.closest("a[href], button");
    if (chosen && !modified(e) && filteredBy(chosen)) chosen.closest("dialog[open]")?.close();
    if (chosen?.matches("a") && !modified(e)) chosen.closest('[popover="auto"]:popover-open')?.hidePopover();
  });
  // A toggle event does not bubble, so the document hears it on the way down.
  document.addEventListener(
    "toggle",
    (e) => {
      if (e.target.matches("[data-tree] details")) syncTrees(e.target.closest("[data-tree]").parentElement);
      if (e.newState === "open" && e.target.matches('[role="menu"]')) itemsOf(e.target)[0]?.focus();
      if (e.newState === "open") e.target.querySelector('[data-dates] [data-day][tabindex="0"]')?.focus();
    },
    true
  );
  // The toggle event comes in a task of its own, after the panel has shown the old search.
  document.addEventListener(
    "beforetoggle",
    (e) => {
      // Only the outermost popover gives the focus back by itself.
      if (e.newState === "closed" && e.target.matches('[role="menu"] [role="menu"]') && e.target.contains(document.activeElement)) openerOf(e.target)?.focus();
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
    if (pressShortcut(e)) return;
    const day = e.target.closest?.("[data-dates] [data-day]");
    if (day) return dayKey(e, day);
    if (e.target.matches?.(BAR)) return barKey(e, e.target);
    if (e.target.matches?.("[data-tag], [data-tags]")) return tagKey(e, e.target);
    if (e.target.matches?.("[data-filter]")) return filterKey(e, e.target);
    const row = e.target.closest?.(TREE_ROW);
    if (row) return treeKey(e, row);
    if (e.target.matches?.('[data-tree] > [type="search"]')) return treeFieldKey(e, e.target);
    const field = e.target.matches?.(CONTROL) && filteredBy(e.target);
    if (field) return rowKey(e, e.target, field);
    const tab = e.target.closest?.('[role="tab"][aria-controls]');
    if (tab) return tabKey(e, tab);
    const item = e.target.closest?.('[role="menuitem"]');
    if (item?.closest(MENU)) return menuKey(e, item);
    const opener = e.target.closest?.('[aria-haspopup="menu"][popovertarget]');
    if (opener) openMenu(e, opener);
  });
  document.addEventListener("pointerover", reopenTips);
  document.addEventListener("pointerover", restOn);
  document.addEventListener("contextmenu", (e) => {
    const area = e.target.closest?.("[data-menu]");
    if (area) menuAt(e, area);
  });
  document.addEventListener("pointerdown", () => (pressing = true), true);
  for (const name of ["pointerup", "pointercancel"]) {
    document.addEventListener(name, () => ((pressing = false), answer()), true);
  }
  document.addEventListener("focusin", reopenTips);
  document.addEventListener("focusin", (e) => {
    const bar = e.target.matches('[role="menuitem"]') ? e.target.closest(MENU) : null;
    if (isBar(bar)) stopAt(bar, e.target);
  });
  document.addEventListener("focusin", (e) => {
    const row = e.target.closest(TREE_ROW);
    if (row) syncTrees(row.closest("[data-tree]").parentElement);
    if (e.target.closest("[data-toasts]") && !e.relatedTarget?.closest("[data-toasts]")) before = e.relatedTarget;
  });
  // What is typed and not yet a tag would be lost with the form.
  document.addEventListener("focusout", (e) => {
    if (e.target.matches("[data-tags]")) addTags(e.target);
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
  addEventListener("resize", syncSlides, { passive: true });
  // A scroll of an element does not bubble.
  document.addEventListener("scroll", (e) => e.target.matches?.("[data-slides]") && drawSlides(e.target), { capture: true, passive: true });
  document.addEventListener("pointerdown", (e) => {
    const bar = !e.button && e.target.closest?.(BAR);
    if (bar) bar.setPointerCapture(e.pointerId);
  });
  document.addEventListener("pointermove", (e) => {
    if (e.target.matches?.(BAR) && e.target.hasPointerCapture(e.pointerId)) dragBar(e, e.target);
  });
  addEventListener("hashchange", () => syncTabs());
  document.addEventListener("vyrn:nav-end", () => refresh(false));
  document.addEventListener("vyrn:view", () => refresh(true));
  refresh();
}
