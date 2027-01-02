// vyrn-dom.js — the client runtime for the Vyrn UI layer.
//
// Plain, dependency-free JavaScript beside wasi-min.js. It talks to ORDINARY
// wasm exports — nothing here is privileged, and a third party could write a
// competing runtime against the same exports.
//
// The Elm Architecture, host-side. The app exports what `std/web/dom` answers:
//   - `vyrnPatch() -> String`: the ops from the view last returned to the current
//     one, starting from `Empty`. We call it at mount and after every event, and
//     apply the ops to the DOM.
//   - `vyrnView() -> String`: the whole view, for `remount` to build under a new
//     element.
//   - `vyrnEvent(report: String) -> Bool`: runs the handlers of one event
//     from the report `std/html/events` describes. Events are
//     delegated, one listener per event type on the mount root, and the view tree in
//     the program holds the handlers: we say which element the event met, as its
//     place in that view, and the program climbs from there. `true` asks for
//     `preventDefault()`, which a `submit` always gets.
//   - `vyrnSubs() -> String`, optional: the names of the timers and page-wide keys
//     the view listens to. An event of one is reported under its name.
//   - Imperative effects (`data-effect`) are declared in the view and reconciled
//     after each render.
//
// Usage:
//   import { mount } from "./vyrn-dom.js";
//   const app = await mount(wasmBytes, document.getElementById("app"), {
//     effects: { mountChart: (el) => { /* … */ return () => {/* cleanup */}; } },
//     onStdout: (s) => console.log(s),
//   });
//   // app.exports — the raw wasm exports; app.rerender(); app.destroy();
//   // app.effect(name, fn) — register an imperative effect after mount.

import { LONGEST_TIMER, runVyrn } from "./wasi-min.js";

// The HTML void-element set — mirrors std/html's `isVoid`, so the DOM builder
// never tries to give these children (createElement + no kids).
const VOID = new Set([
  "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
  "source", "track", "wbr",
]);

// SVG elements must be created in the SVG namespace. `document.createElement`
// gives an inert `HTMLUnknownElement` for `<svg>` and `<circle>`, which lays out
// at 0x0 and paints nothing, so every chart on a page would be invisible.
const SVG_NS = "http://www.w3.org/2000/svg";

/// The namespace of what stands in an element `tag` of the namespace `ns`, null for
/// HTML's: `<foreignObject>` holds HTML in a drawing.
const nsInside = (tag, ns) => (ns === SVG_NS && tag !== "foreignObject" ? SVG_NS : null);

/// The `ns` a child of `parent` is parsed in.
const nsOf = (parent) => nsInside(parent.localName, parent.namespaceURI);

/// Create an element in `ns`, or in the document's default namespace when null.
function createEl(tag, ns) {
  return ns ? document.createElementNS(ns, tag) : document.createElement(tag);
}

// ---------------------------------------------------------------------------
// Parse the JSON `Html` tree (the wire form of std/html's `Html`)
// into normalized vnodes. Encoding recap:
//   Empty                 -> "Empty"
//   Text(s)               -> {"Text": s}
//   Raw(m)                -> {"Raw": s}, the markup's text
//   El(tag, attrs, kids)  -> {"El": [tag, [attr…], [html…]]}
//   Cls/Id/Key(v)         -> {"Cls": v} …            A(n,v) -> {"A": [n, v]}
//   On(event, handler)    -> {"On": event}
// ---------------------------------------------------------------------------
function parseHtml(j, ns) {
  if (j === "Empty") return { kind: "empty", key: null };
  if (j && typeof j === "object") {
    if ("Text" in j) return { kind: "text", text: String(j.Text), key: null };
    if ("Raw" in j) return { kind: "raw", html: String(j.Raw), ns: ns || null, key: null };
    if ("El" in j) {
      const [tag, attrsJson, kidsJson] = j.El;
      const { attrs, events, key } = parseAttrs(attrsJson || []);
      // An `<svg>` opens the SVG namespace for itself and everything under it.
      // The namespace is recorded on the vnode at PARSE time, so every builder
      // and every rebuild during a patch reads it without threading a parameter.
      const tagName = String(tag);
      const elNs = tagName === "svg" ? SVG_NS : ns || null;
      return {
        kind: "el",
        tag: tagName,
        ns: elNs,
        attrs,
        events,
        key,
        kids: (kidsJson || []).map((k) => parseHtml(k, nsInside(tagName, elNs))),
      };
    }
  }
  // Unknown shape: render nothing rather than throw (stay total, like SSR).
  return { kind: "empty", key: null };
}

function parseAttrs(list) {
  // Final DOM attribute name -> value. The first of a name counts, as in HTML.
  const attrs = {};
  const put = (name, value) => (attrs[name] ??= String(value));
  const events = []; // the event types the view handles on this element
  let key = null;
  for (const at of list) {
    if ("Cls" in at) put("class", at.Cls);
    else if ("Id" in at) put("id", at.Id);
    else if ("A" in at) {
      put(...at.A);
    } else if ("On" in at) events.push(String(at.On));
    else if ("Key" in at) {
      key = String(at.Key);
      put("data-key", key);
    }
  }
  return { attrs, events, key };
}

// ---------------------------------------------------------------------------
// Tree → DOM, for a mounted view and for a page `vyrn-nav.js` paints.
// ---------------------------------------------------------------------------

/// The nodes the view put in an element, in the view's order. Browser extensions, translators
/// and scripts add and take nodes too, so a place in `childNodes` is no place in the view.
const KIDS = Symbol("the view's children");

/// The first node at or after `at` of the view's children `kids` that is still in `parent`,
/// which a node for the place `at` goes before, or null for the end.
function standing(parent, kids, at) {
  while (at < kids.length && kids[at].parentNode !== parent) at++;
  return kids[at] ?? null;
}

/// Build `v`, whose `dom` is then its node. `onEvent` hears the type of every event
/// the view handles.
function build(v, onEvent) {
  let dom;
  if (v.kind === "empty") {
    dom = document.createComment("");
  } else if (v.kind === "text") {
    dom = document.createTextNode(v.text);
  } else if (v.kind === "raw") {
    // A single wrapper (display:contents, invisible to layout) keeps the
    // vnode↔DOM mapping 1:1. Its namespace is the one `innerHTML` reads the
    // markup in.
    dom = createEl(v.ns ? "g" : "span", v.ns);
    dom.style.display = "contents";
    dom.setAttribute("data-vyrn-raw", "");
    dom.innerHTML = v.html;
  } else {
    dom = createEl(v.tag, v.ns);
    if (!VOID.has(v.tag)) {
      dom[KIDS] = v.kids.map((kid) => dom.appendChild(build(kid, onEvent)));
    }
    // After the children: a `<select>` takes its value from its options.
    patchAttrs(dom, {}, v.attrs);
    v.events.forEach(onEvent);
  }
  v.dom = dom;
  return dom;
}

/// Whether the user can move the property `name` away from its attribute, which
/// HTML then calls its default: `value` has `defaultValue`, `checked` has
/// `defaultChecked`. A `<select>` has no `value` attribute in HTML, so a view's
/// is read the same way.
function isLive(dom, name) {
  return `default${name[0].toUpperCase()}${name.slice(1)}` in dom ||
    (name === "value" && dom.tagName === "SELECT");
}

/// Write what differs between two attribute lists of the view and nothing else,
/// so what the user or a script put on the element stays: typed text, `open` on
/// a dialog, an effect's own attributes.
function patchAttrs(dom, old, next) {
  const live = [];
  for (const name of Object.keys(old)) {
    if (name in next) continue;
    dom.removeAttribute(name);
    if (isLive(dom, name)) live.push(name);
  }
  for (const name of Object.keys(next)) {
    if (old[name] === next[name]) continue;
    dom.setAttribute(name, next[name]);
    if (isLive(dom, name)) live.push(name);
  }
  // Last, because `type`, `min` and `max` decide which value an input accepts.
  // An unchanged property is not written, which would move the caret.
  for (const name of live) {
    const want = typeof dom[name] === "boolean" ? name in next : next[name] ?? "";
    if (dom[name] !== want) dom[name] = want;
  }
}

/// Give a `<select>` the value its view declares when new options moved it off
/// `before`. A choice the user made stays while its option does.
function keepChoice(select, before) {
  const declared = select.getAttribute("value");
  if (declared !== null && select.value !== before) select.value = declared;
}

/// A page is pure over its props: its interactivity lives in islands, which mount
/// themselves, and in links the navigator listens for at the document.
const noEvents = () => {};

/// Parse a JSON `Html` tree (a `renderPage` result) into a detached DOM node.
export function renderTree(json) {
  return build(parseHtml(json), noEvents);
}

// ---------------------------------------------------------------------------
// Static page-view patching — the lazy skeleton→data transition. A
// lazy page first paints its `Loading` tree, then re-renders `Ready(props)` once
// the payload arrives; diffing the two trees patches ONLY the region that changed
// (the data region), leaving the shell — and the island mount inside it — exactly
// where it was, so the form never repaints and the wasm instance is never touched.
// No events/effects here: pages are pure (see noEvents). The tree comes
// from the server as JSON, so this one differ runs here and not in wasm.
// ---------------------------------------------------------------------------
function sameStatic(a, b) {
  if (a.kind !== b.kind) return false;
  if (a.kind === "el") return a.tag === b.tag;
  return true;
}

function patchStatic(oldV, newV) {
  if (!sameStatic(oldV, newV)) {
    const dom = build(newV, noEvents);
    if (oldV.dom && oldV.dom.parentNode) oldV.dom.parentNode.replaceChild(dom, oldV.dom);
    return;
  }
  newV.dom = oldV.dom;
  if (newV.kind === "text") {
    if (oldV.text !== newV.text) newV.dom.textContent = newV.text;
  } else if (newV.kind === "raw") {
    if (oldV.html !== newV.html) newV.dom.innerHTML = newV.html;
  } else if (newV.kind === "el") {
    const before = newV.dom.value;
    if (!VOID.has(newV.tag)) patchStaticChildren(newV.dom, oldV.kids, newV.kids);
    patchAttrs(newV.dom, oldV.attrs, newV.attrs);
    if (newV.tag === "select") keepChoice(newV.dom, before);
  }
  // empty: nothing to do
}

/// Put `node`, a child of `parent` or a new node, before `next`. A child keeps the focus
/// inside it: `moveBefore` never takes it, and `insertBefore` does, so it is given back.
function place(parent, node, next) {
  const moves = node.parentNode === parent;
  if (moves && parent.moveBefore) return parent.moveBefore(node, next);
  const focused = moves && document.activeElement;
  const held = focused && node.contains(focused);
  parent.insertBefore(node, next);
  if (held) focused.focus({ preventScroll: true });
}

/// Pair children by key, the nth child without one with the nth without one.
function patchStaticChildren(parent, oldK, newK) {
  const left = new Map();
  for (const v of oldK) {
    if (!left.has(v.key)) left.set(v.key, []);
    left.get(v.key).push(v);
  }
  for (const nv of newK) {
    const ov = left.get(nv.key)?.shift();
    if (ov) patchStatic(ov, nv);
    else build(nv, noEvents);
  }
  for (const rest of left.values()) for (const v of rest) v.dom.remove();
  // `at` goes past each child in its place, and past the nodes of others.
  const own = new Set(newK.map((v) => v.dom));
  let at = parent.firstChild;
  for (const { dom } of newK) {
    while (at && !own.has(at)) at = at.nextSibling;
    if (at === dom) at = at.nextSibling;
    else place(parent, dom, at);
  }
}

/// Build a page view from a JSON `Html` tree, RETAINING the vnode so a later
/// `patchPageView` can diff against it. Returns `{ vnode, dom }` — the caller puts
/// `dom` in the document (e.g. as `<main>`), then hands the view back to patch.
export function makePageView(json) {
  // Callers pass a `renderPage` result STRING; parseHtml consumes a parsed tree
  // (renderTree is handed `JSON.parse(...)`). Parse here so both entry points
  // share one contract — a raw string otherwise fell through parseHtml to an
  // empty comment node, and replaceWith then deleted the live `<main>`.
  const tree = typeof json === "string" ? JSON.parse(json) : json;
  const v = parseHtml(tree);
  return { vnode: v, dom: build(v, noEvents) };
}

/// Patch a retained page view to a new JSON `Html` tree, in place — only the
/// changed nodes touch the DOM. The view's root DOM node (already in the document)
/// is reused; `view.vnode` is advanced to the new tree. Returns the same `view`.
export function patchPageView(view, json) {
  const tree = typeof json === "string" ? JSON.parse(json) : json;
  const next = parseHtml(tree);
  patchStatic(view.vnode, next);
  view.vnode = next;
  return view;
}

// ---------------------------------------------------------------------------
// The report of an event, which `std/html/events` reads: `name=value` parts, encoded as a
// form's are. A field that is absent, false or empty is left out.
// ---------------------------------------------------------------------------
function encode(entries) {
  // `std/encoding` reads `%20`, and a `+` is a plus.
  return new URLSearchParams(entries).toString().replaceAll("+", "%20");
}

const EVENT_FIELDS = [
  "button", "clientX", "clientY", "deltaX", "deltaY", "key", "code", "repeat",
  "altKey", "ctrlKey", "metaKey", "shiftKey",
];

function eventFields(ev) {
  const at = ev.target ?? {};
  const fields = EVENT_FIELDS.map((name) => [name, ev[name]]);
  // `<li>` has a numeric `value`, and an editable element has none.
  fields.push(["value", at.value ?? (at.isContentEditable ? at.textContent : "")]);
  fields.push(["checked", at.checked], ["open", ev.newState === "open"]);
  if (ev.type === "submit") {
    for (const [name, value] of new FormData(at, ev.submitter)) {
      if (typeof value === "string") fields.push(["field", encode([["name", name], ["value", value]])]);
    }
  }
  return fields
    .filter(([, value]) => value)
    .map(([name, value]) => [name, typeof value === "number" ? Math.round(value) : value]);
}

// ---------------------------------------------------------------------------
// The runtime instance.
// ---------------------------------------------------------------------------
export async function mount(wasmBytes, mountEl, opts = {}) {
  const { effects = {}, onStderr = (text) => console.error(text), ...runHooks } = opts;
  const result = await runVyrn(wasmBytes, { onStderr, ...runHooks });
  const exports = result.exports;
  for (const name of ["vyrnPatch", "vyrnView", "vyrnEvent"]) {
    if (typeof exports[name] !== "function") {
      throw new Error(`vyrn-dom: the module does not export \`${name}\`, see web/README.md`);
    }
  }

  const effectRegistry = { ...effects };
  const activeEffects = new Map(); // domNode -> { name, cleanup }
  const activeSubs = new Map(); // subscription name -> teardown fn
  const wiredEvents = new Map(); // event type -> teardown of its listeners
  let rootDom = null; // the single mounted DOM node, which path [] resolves to
  let destroyed = false;

  // --- the render loop ----------------------------------------------------
  // One job at a time. A patch and an effect can make the browser fire an event
  // (`blur` when the focused element goes, `focus` from an effect), and its
  // handler waits until the DOM holds the whole view it belongs to.
  const jobs = [];
  let busy = false;
  function run(job) {
    if (destroyed) return;
    jobs.push(job);
    if (busy) return;
    busy = true;
    try {
      while (jobs.length > 0) jobs.shift()();
    } finally {
      busy = false;
      jobs.length = 0;
    }
  }

  function render() {
    if (destroyed) return;
    patchTick();
    runEffects();
    syncSubs();
  }

  function rerender() {
    run(render);
  }

  // The fields whose text the program took over as the user typed.
  const mirrored = new WeakSet();

  // After an `input` of `field` whose view named `said` before, or after its `change`. A text that
  // the program refuses stays while the user types, because `1.` may become `1.5`. Once the user is
  // done, a field whose text the program has followed shows what the program holds. A field whose
  // view names only a first value keeps the user's text.
  function settleField(type, field, said) {
    const held = field.getAttribute("value");
    if (type === "input" && held !== said) mirrored.add(field);
    if (type === "change" && held !== null && mirrored.has(field) && field.value !== held) field.value = held;
  }

  // Report the event `type` of `target`, or of a subscription when null, and answer
  // whether the program asked to prevent it. An event that waits finds its element
  // where the DOM has it by then, or is dropped with it.
  function report(type, bubbles, data, target = null) {
    let prevented = false;
    run(() => {
      const path = target ? pathOf(target) : [];
      if (!path) return;
      const said = target?.getAttribute("value");
      prevented = Boolean(exports.vyrnEvent(encode([["event", type], ["path", path.join(".")], ["bubbles", bubbles], ...data])));
      render();
      if (target) settleField(type, target, said);
    });
    return prevented;
  }

  // The places in the view from the root to `node`, or null when it is not under it.
  // A node that is none of the view's ends the path with -1: what happens in it
  // belongs to the elements of the view around it.
  function pathOf(node) {
    const nodes = [];
    for (let n = node; n !== rootDom; n = n.parentNode) {
      if (!n) return null;
      nodes.push(n);
    }
    const path = [];
    let inside = rootDom;
    for (const n of nodes.reverse()) {
      const at = inside[KIDS]?.indexOf(n) ?? -1;
      if (at < 0) continue;
      path.push(at);
      inside = n;
    }
    if (inside !== node) path.push(-1);
    return path;
  }

  // --- delegated events ---------------------------------------------------
  // One listener per event type on the mount root. It listens on the way down
  // for an event that does not bubble (`focus`, `mouseenter`, `load`), which
  // belongs to its target alone, and on the way up for the rest.
  function ensureDelegated(type) {
    if (wiredEvents.has(type)) return;
    // `settleField` needs the end of what an `input` began.
    if (type === "input") ensureDelegated("change");
    const hear = (ev) => {
      // The mount element itself is no part of the view.
      if (ev.target === mountEl) return;
      if (type === "submit") ev.preventDefault();
      if (report(type, ev.bubbles, eventFields(ev), ev.target)) ev.preventDefault();
    };
    const down = (ev) => ev.bubbles || hear(ev);
    const up = (ev) => ev.bubbles && hear(ev);
    mountEl.addEventListener(type, down, true);
    mountEl.addEventListener(type, up);
    wiredEvents.set(type, () => {
      mountEl.removeEventListener(type, down, true);
      mountEl.removeEventListener(type, up);
    });
  }

  // --- the patch protocol -------------------------------------------------
  // `vyrnPatch()` returns a `PatchOp` stream (std/html/diff's `diff`). Paths are
  // child-index vectors from the mount root; each vnode is exactly one DOM node,
  // which `KIDS` of its parent holds at its index. Ops apply strictly in order — the
  // differ emits them so each op's path/index is valid at its turn (see
  // std/html's emission-order docs), so this applier is deliberately naive.

  // Each `<select>` a patch reached into, with its value before.
  const choices = new Map();

  // Resolve a child-index path against the live subtree. `[]` is the root node.
  function nodeAt(path) {
    let n = rootDom;
    for (const idx of path) {
      n = n[KIDS][idx];
    }
    return n;
  }

  function applyOp(op) {
    const [[kind, [path, ...args]]] = Object.entries(op);
    const n = nodeAt(path);
    const kids = n[KIDS];
    const select = (n.nodeType === 1 ? n : n.parentElement)?.closest("select");
    if (select && !choices.has(select)) choices.set(select, select.value);
    if (kind === "OpSetText") {
      n.textContent = args[0];
    } else if (kind === "OpSetAttrs") {
      const [old, next] = args.map(parseAttrs);
      patchAttrs(n, old.attrs, next.attrs);
      next.events.forEach(ensureDelegated);
    } else if (kind === "OpReplace") {
      const parent = n === rootDom ? n.parentNode : nodeAt(path.slice(0, -1));
      const dom = build(parseHtml(args[0], nsOf(parent)), ensureDelegated);
      if (n === rootDom) {
        n.replaceWith(dom);
        rootDom = dom;
        return;
      }
      const at = path.at(-1);
      parent.insertBefore(dom, standing(parent, parent[KIDS], at));
      parent[KIDS][at] = dom;
      n.remove();
    } else if (kind === "OpInsert") {
      const [at, tree] = args;
      const dom = build(parseHtml(tree, nsOf(n)), ensureDelegated);
      n.insertBefore(dom, standing(n, kids, at));
      kids.splice(at, 0, dom);
    } else if (kind === "OpRemove") {
      kids.splice(args[0], 1)[0].remove();
    } else if (kind === "OpMove") {
      const [from, to] = args;
      const [dom] = kids.splice(from, 1);
      place(n, dom, standing(n, kids, to));
      kids.splice(to, 0, dom);
    }
  }

  function patchTick() {
    choices.clear();
    const ops = JSON.parse(exports.vyrnPatch());
    for (const op of ops) applyOp(op);
    for (const [select, before] of choices) keepChoice(select, before);
    if (ops.length > 0) tellView();
  }

  // `vyrn-ui.js` draws what a component needs beside its markup when it hears this.
  function tellView() {
    document.dispatchEvent(new Event("vyrn:view"));
  }

  // --- effects (imperative escape hatch) ----------------------------------
  // The view tree never reaches JS (only ops do), so effects are keyed off the
  // LIVE DOM — inserts, removes, and replaces that add/drop a `data-effect`
  // element fire the registry both ways by construction. A changed name ends the
  // old effect and starts the new one.
  function runEffects() {
    const seen = new Map();
    for (const el of mountEl.querySelectorAll("[data-effect]")) {
      seen.set(el, el.getAttribute("data-effect"));
    }
    for (const [dom, { name, cleanup }] of [...activeEffects]) {
      if (seen.get(dom) === name) continue;
      activeEffects.delete(dom);
      if (typeof cleanup === "function") cleanup(dom);
    }
    for (const [dom, name] of seen) {
      if (activeEffects.has(dom)) continue;
      const effect = effectRegistry[name];
      activeEffects.set(dom, { name, cleanup: typeof effect === "function" ? effect(dom) : null });
    }
  }

  // --- subscriptions ------------------------------------------------------
  // A name is what to listen to and its detail: `every:1000`, `keydown:Escape`.
  function wireSub(name) {
    const colon = name.indexOf(":");
    const detail = name.slice(colon + 1);
    if (name.slice(0, colon) === "every") {
      const parts = Math.ceil(Number(detail) / LONGEST_TIMER) || 1;
      let gone = 0;
      const id = setInterval(() => {
        if (++gone % parts === 0) report(name, false, eventFields({}));
      }, Number(detail) / parts);
      return () => clearInterval(id);
    }
    const listener = (ev) => {
      if (ev.key === detail && report(name, false, eventFields(ev))) ev.preventDefault();
    };
    document.addEventListener("keydown", listener);
    return () => document.removeEventListener("keydown", listener);
  }
  function syncSubs() {
    if (typeof exports.vyrnSubs !== "function") return;
    const next = new Set(JSON.parse(exports.vyrnSubs()));
    for (const name of next) {
      if (!activeSubs.has(name)) activeSubs.set(name, wireSub(name));
    }
    for (const [name, teardown] of [...activeSubs]) {
      if (next.has(name)) continue;
      teardown();
      activeSubs.delete(name);
    }
  }

  // Re-attach this instance's view to a NEW mount element after a soft nav. The
  // wasm instance and all of its module state are untouched; the per-mount DOM,
  // effects and delegated listeners are rebuilt. The new element is empty, so it
  // takes the whole view. `vyrnPatch` runs first and its ops are dropped, so that
  // the tree it diffs from next is the one built here.
  function remount(newEl) {
    if (destroyed) return;
    // Tear down the OLD mount's DOM-bound state (its element is being discarded).
    for (const [dom, info] of activeEffects) {
      if (typeof info.cleanup === "function") info.cleanup(dom);
    }
    activeEffects.clear();
    for (const [, teardown] of wiredEvents) teardown();
    wiredEvents.clear();
    mountEl = newEl;
    mountEl.textContent = "";
    exports.vyrnPatch();
    rootDom = build(parseHtml(JSON.parse(exports.vyrnView())), ensureDelegated);
    mountEl.appendChild(rootDom);
    tellView();
    rerender();
  }

  // The first patch, from `Empty`, replaces this comment with the view.
  mountEl.textContent = "";
  rootDom = document.createComment("");
  mountEl.appendChild(rootDom);
  rerender();

  return {
    exports,
    rerender,
    // Re-attach the view to a new mount node across a soft nav, keeping this
    // wasm instance (and its module state) alive.
    remount,
    // Register an imperative effect after mount (also settable via opts.effects).
    effect(name, fn) {
      effectRegistry[name] = fn;
    },
    destroy() {
      destroyed = true;
      for (const [, teardown] of activeSubs) teardown();
      activeSubs.clear();
      for (const [dom, info] of activeEffects) {
        if (typeof info.cleanup === "function") info.cleanup(dom);
      }
      activeEffects.clear();
      // The delegated listeners pin this instance's exports (and its live
      // wasm memory) and would dispatch into the dead instance — or double
      // into a fresh mount on the same element. Take them back off.
      for (const [, teardown] of wiredEvents) teardown();
      wiredEvents.clear();
      mountEl.textContent = "";
    },
  };
}
