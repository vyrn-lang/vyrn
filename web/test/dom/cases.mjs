// The cases of `web/test/dom.test.mjs`. Node imports their names; the page runs
// them.
//
// Each case runs in the page on a mount of its own and answers `[got, want]`
// pairs by name. In scope: `h(tag, attrs, ...kids)` builds a node (`key` is its
// key, `@event` what its handler notes), `set(tree)` makes it the view, `show(tree)`
// also renders it, `$` queries the mount, `noted()` reads what the handlers noted,
// `effect(name, fn)` registers an effect.
export const cases = {
  "an input beside a keyed list keeps focus and text"({ h, show, $ }) {
    const view = (...keys) =>
      h("div", {}, h("input", {}), ...keys.map((k) => h("p", { key: k }, k)));
    show(view("a", "b"));
    const input = $("input");
    input.focus();
    input.value = "typed";
    show(view("c", "b", "a"));
    return {
      "the same element": [$("input") === input, true],
      focus: [document.activeElement === input, true],
      text: [$("input").value, "typed"],
      list: [$("div").textContent, "cba"],
    };
  },

  "a keyed row keeps its element across a move"({ h, show, $ }) {
    const view = (...keys) => h("ul", {}, ...keys.map((k) => h("li", { key: k }, k)));
    show(view("a", "b", "c", "d"));
    const [a, b, c, d] = $("ul").children;
    show(view("d", "b", "x", "a"));
    const after = [...$("ul").children];
    return {
      order: [$("ul").textContent, "dbxa"],
      elements: [after[0] === d && after[1] === b && after[3] === a, true],
      gone: [c.isConnected, false],
    };
  },

  "an element that moves keeps the focus inside it"({ h, show, $, noted }) {
    const view = (...keys) => h("ul", {}, ...keys.map((k) =>
      h("li", { key: k }, h("input", { id: k, "@blur": "blur" }))));
    const kept = (what) => {
      show(view("a", "b", "c", "d"));
      $("#a").focus();
      $("#a").value = "typed";
      $("#a").setSelectionRange(1, 3);
      const at = [];
      for (const keys of ["bcda", "dabc", "cbad"]) {
        show(view(...keys));
        const { id, value, selectionStart, selectionEnd } = document.activeElement;
        at.push(`${[...$("ul").children].map((li) => li.firstChild.id).join("")} ${id} ${value} ${selectionStart}-${selectionEnd}`);
      }
      return { [what]: [at.join(), "bcda a typed 1-3,dabc a typed 1-3,cbad a typed 1-3"] };
    };
    const results = { ...kept("moved in place"), "no blur": [noted(), ""] };
    // A browser without `moveBefore`.
    const native = Element.prototype.moveBefore;
    delete Element.prototype.moveBefore;
    try {
      return { ...results, "the browser moves in place": [typeof native, "function"], ...kept("taken out and put back") };
    } finally {
      Element.prototype.moveBefore = native;
    }
  },

  "a new mount takes the whole view and the next patch fits it"({ h, set, show, app, root, $ }) {
    show(h("p", {}, "one"));
    set(h("ul", {}, h("li", {}, "a")));
    const next = root.appendChild(document.createElement("section"));
    app.remount(next);
    const built = next.innerHTML;
    show(h("ul", {}, h("li", {}, "a"), h("li", {}, "b")));
    return {
      built: [built, "<ul><li>a</li></ul>"],
      patched: [next.innerHTML, "<ul><li>a</li><li>b</li></ul>"],
    };
  },

  "an attribute change leaves what the user did"({ h, show, $ }) {
    const view = (c) =>
      h("div", {},
        h("input", { id: "text", value: "initial", class: c }),
        h("input", { id: "box", type: "checkbox", class: c }),
        h("details", { class: c }, h("summary", {}, "more")),
        h("dialog", { class: c }, "hello"));
    show(view("a"));
    $("#text").value = "typed";
    $("#box").checked = true;
    $("details").open = true;
    $("dialog").showModal();
    $("dialog").setAttribute("aria-label", "set by an effect");
    show(view("b"));
    return {
      class: [$("#text").className, "b"],
      text: [$("#text").value, "typed"],
      box: [$("#box").checked, true],
      details: [$("details").open, true],
      dialog: [$("dialog").open, true],
      label: [$("dialog").getAttribute("aria-label"), "set by an effect"],
    };
  },

  "a control follows the view that names its state"({ h, show, $ }) {
    const view = (text, on) =>
      h("div", {},
        h("input", { id: "text", value: text }),
        h("input", { id: "box", type: "checkbox", ...(on ? { checked: "" } : {}) }),
        h("input", { id: "range", value: "150", max: "200", type: "range" }));
    show(view("one", true));
    const first = [$("#text").value, $("#box").checked];
    $("#text").value = "typed";
    show(view("two", false));
    return {
      first: [first, ["one", true]],
      then: [[$("#text").value, $("#box").checked], ["two", false]],
      "a value past the default max": [$("#range").value, "150"],
    };
  },

  "a select shows the declared option"({ h, show, $ }) {
    const view = (value, ...options) =>
      h("select", { value }, ...options.map((o) => h("option", { key: o, value: o }, o)));
    show(view("b", "a", "b"));
    const first = $("select").value;
    show(view("c", "a", "b", "c"));
    const added = $("select").value;
    show(view("c"));
    show(view("c", "a", "b", "c"));
    const filled = $("select").value;
    $("select").value = "a";
    show(view("c", "a", "b"));
    return {
      first: [first, "b"],
      "with its option": [added, "c"],
      "when its options arrive": [filled, "c"],
      "the user's choice": [$("select").value, "a"],
    };
  },

  "a click runs the handler of its own button beside a node of an extension"({ h, show, $, noted }) {
    show(h("div", {}, h("button", { id: "edit", "@click": "edit" }), h("button", { "@click": "delete" })));
    $("#edit").before(document.createElement("ext-icon"));
    $("#edit").click();
    return { heard: [noted(), "edit;"] };
  },

  // A browser extension puts an icon beside a button, a translator wraps an element.
  "nodes that others add move no handler and no patch"({ h, show, $, noted }) {
    const row = (k) => h("li", { key: k }, h("button", { id: k, "@click": k }, k));
    const view = (text, ...keys) =>
      h("div", { "@click": "div" }, ...keys.map(row), h("p", {}, text), h("i", {}, "end"));
    const icon = () => document.createElement("ext-icon");
    show(view("one", "a", "b"));
    const [root, a] = [$("div"), $("#a")];
    root.prepend(icon());
    a.before(icon());
    $("p").before(icon());
    root.append(icon());
    const wrapper = document.createElement("span");
    const b = $("#b");
    b.replaceWith(wrapper);
    wrapper.append(b, icon());
    show(view("one", "a", "b"));
    a.click();
    a.append(icon());
    a.lastChild.click();
    root.firstChild.click();
    const heard = noted();
    show(view("two", "b", "c", "a"));
    const order = [...$("div").children].map((el) => el.textContent).join("");
    show(view("three", "c"));
    $("#c").click();
    return {
      heard: [heard, "a;div;a;div;div;"],
      patched: [order, "bcatwoend"],
      "the same element": [a.isConnected, false],
      then: [$("div").textContent, "cthreeend"],
      "the last click": [noted().slice(heard.length), "c;div;"],
      "theirs stay": [$("div").querySelectorAll(":scope > ext-icon").length, 3],
    };
  },

  "a patch goes on where others took a node away"({ h, show, $ }) {
    const view = (tag, text, ...keys) =>
      h("div", {}, h(tag, {}, text), ...keys.map((k) => h("b", { key: k }, k)), text);
    show(view("p", "one", "a", "b"));
    $("p").remove();
    const font = document.createElement("font");
    font.textContent = "eins";
    $("div").lastChild.replaceWith(font);
    show(view("p", "two", "a", "b"));
    show(view("h1", "two", "c", "b", "a"));
    const then = $("div").innerHTML;
    show(h("p", {}, "done"));
    return {
      then: [then, "<h1>two</h1><b data-key=\"c\">c</b><b data-key=\"b\">b</b><b data-key=\"a\">a</b><font>eins</font>"],
      root: [$("p").textContent, "done"],
    };
  },

  async "a page patch leaves the nodes of others in their place"({ root }) {
    const { makePageView, patchPageView } = await import("/vyrn-dom.js");
    const page = (...words) => JSON.stringify({ El: ["main", [], words.map((w) => ({ El: ["p", [{ Key: w }], [{ Text: w }]] }))] });
    const view = makePageView(page("a", "b"));
    root.append(view.dom);
    const [a] = view.dom.children;
    a.before(document.createElement("ext-icon"));
    const moved = [];
    const watch = new MutationObserver(() => {});
    watch.observe(view.dom, { childList: true });
    patchPageView(view, page("a", "b"));
    moved.push(watch.takeRecords().length);
    patchPageView(view, page("b", "c", "a"));
    return {
      "no node moved": [moved[0], 0],
      order: [view.dom.textContent, "bca"],
    };
  },

  "a field shows what the program holds once the user is done"({ app, h, show, $ }) {
    const type = (text) => {
      $("input").value = text;
      $("input").dispatchEvent(new InputEvent("input", { bubbles: true }));
      return $("input").value;
    };
    const leave = () => {
      $("input").dispatchEvent(new Event("change", { bubbles: true }));
      return $("input").value;
    };
    show(h("input", { value: "first", "@input": "heard" }));
    const own = [type("first and more"), leave()];
    app.exports.showDigits();
    app.rerender();
    const field = [type("12"), type("12x"), leave(), type("123"), leave()];
    return {
      "a field with a first value": [own, ["first and more", "first and more"]],
      "a field the program follows": [field, ["12", "12x", "12", "123", "123"]],
    };
  },

  async "a timer longer than a browser takes is waited for in parts"({ app, noted }) {
    const native = [window.setTimeout, window.setInterval];
    const LONGEST = 2 ** 31 - 1;
    const set = { timeout: [], interval: [] };
    window.setTimeout = (run, ms) => set.timeout.push([run, ms]);
    window.setInterval = (run, ms) => set.interval.push([run, ms]);
    try {
      app.exports.nap();
      set.timeout[0][0]();
      app.exports.listenLong();
      app.rerender();
      const [[tick, ms]] = set.interval;
      tick();
      tick();
      const early = noted();
      tick();
      return {
        "each wait": [set.timeout.map(([, ms]) => ms), [LONGEST, LONGEST]],
        "each part of the timer": [[ms <= LONGEST, ms * 3], [true, 60 * 86400000]],
        early: [early, ""],
        "after three parts": [noted(), "long;"],
      };
    } finally {
      [window.setTimeout, window.setInterval] = native;
    }
  },

  async "a page patch follows the same rules"({ h, root }) {
    const { makePageView, patchPageView } = await import("/vyrn-dom.js");
    const page = (c, ...options) =>
      h("main", {},
        ...options.map((o) => h("p", { key: o }, o)),
        h("input", { class: c, value: "initial" }),
        h("select", { value: "b" }, ...options.map((o) => h("option", {}, o))));
    const view = makePageView(page("a"));
    root.append(view.dom);
    const [input, select] = view.dom.children;
    input.value = "typed";
    patchPageView(view, page("b", "a", "b"));
    return {
      class: [root.querySelector("input").className, "b"],
      "the same element": [root.querySelector("input") === input, true],
      text: [input.value, "typed"],
      select: [select.value, "b"],
    };
  },

  "a shape a patch adds is an SVG element"({ h, show, $ }) {
    show(h("svg", {}, h("g", {})));
    show(h("svg", {}, h("g", {}, h("circle", {})), h("path", {})));
    show(h("svg", {}, h("g", {}, h("rect", {})), h("path", {})));
    return {
      inserted: [$("path") instanceof SVGPathElement, true],
      replaced: [$("rect") instanceof SVGRectElement, true],
    };
  },

  "markup in a drawing is drawn, mounted and patched"({ h, show, $ }) {
    const mark = (d) => ({ Raw: `<g><path d="${d}"/></g>` });
    const view = (d) => h("svg", { viewBox: "0 0 24 24", width: "24", height: "24" }, mark(d));
    const size = () => {
      const { width, height } = $("path").getBoundingClientRect();
      return `${width} by ${height}`;
    };
    const results = {};
    show(view("M0 0h12v6z"));
    results.mounted = [size(), "12 by 6"];
    show(view("M0 0h6v3z"));
    results.patched = [size(), "6 by 3"];
    show(h("svg", {}, h("g", {}), mark("M0 0h4v2z")));
    results.added = [size(), "4 by 2"];
    return results;
  },

  "markup in a page's drawing is drawn, and HTML in it is HTML"({ h, root }) {
    return import("/vyrn-dom.js").then(({ renderTree }) => {
      const view = renderTree(h("svg", {},
        { Raw: "<path d='M0 0h12v6z'/>" },
        h("foreignObject", { width: "40", height: "40" }, { Raw: "<p>a</p>" }, h("b", {}, "c"))));
      root.replaceChildren(view);
      return {
        path: [view.querySelector("path").getBoundingClientRect().width, 12],
        "markup in a foreignObject": [view.querySelector("p") instanceof HTMLParagraphElement, true],
        "an element in it": [view.querySelector("b") instanceof HTMLElement, true],
      };
    });
  },

  "an event that does not bubble reaches its own element alone"({ h, show, noted, $ }) {
    show(h("div", { "@focus": "outer", "@click": "div" },
      h("button", { "@focus": "focus", "@blur": "blur" }),
      h("a", {})));
    $("button").focus();
    $("button").dispatchEvent(new FocusEvent("blur"));
    $("button").click();
    $("a").dispatchEvent(new FocusEvent("focus"));
    return { log: [noted(), "focus;blur;div;"] };
  },

  "an event says what it carries"({ h, show, noted, $ }) {
    show(h("form", { "@submit": "sent" },
      h("input", { name: "name", "@input": "typed", "@keydown": "key" }),
      h("input", { type: "checkbox", name: "box", "@change": "box" }),
      h("details", { "@toggle": "details" }, h("summary", {})),
      h("button", { name: "how", value: "fast" })));
    const [name, box] = $("form").elements;
    name.dispatchEvent(new KeyboardEvent("keydown", { key: "a", ctrlKey: true, bubbles: true }));
    name.value = "Ada";
    name.dispatchEvent(new InputEvent("input", { bubbles: true }));
    box.click();
    $("details").dispatchEvent(new ToggleEvent("toggle", { newState: "open", oldState: "closed" }));
    $("button").click();
    return { log: [noted(), "key a true;typed Ada false;box on true;details true;sent Ada 3;"] };
  },

  "an event climbs, and a handler can end that or keep the browser out"({ h, show, noted, $ }) {
    show(h("div", { "@click": "outer" },
      h("p", { "@click": "inner" }, h("a", { href: "#kept", "@click": "link prevent" })),
      h("b", { "@click": "stop" }, h("i", {}))));
    const click = (s) => $(s).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    return {
      "the link's default is off": [click("a"), false],
      "nothing prevents the other": [click("i"), true],
      log: [noted(), "link prevent;inner;outer;stop;"],
    };
  },

  "a component hands its events to its caller"({ app, noted, $ }) {
    app.exports.showList("a b");
    app.rerender();
    $("p:last-child button").focus();
    $("p:last-child button").blur();
    $("p:last-child button").click();
    app.exports.showList("b a");
    app.rerender();
    $("p:last-child button").click();
    return { log: [noted(), "in;out;picked b;b;picked a;a;"] };
  },

  async "a subscription runs while the view asks for it"({ app, noted }) {
    const press = () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    app.exports.listen("on");
    app.rerender();
    press();
    const start = performance.now();
    while (!noted().includes("tick") && performance.now() - start < 5000) await new Promise((go) => setTimeout(go, 5));
    app.exports.listen("");
    app.rerender();
    const heard = noted();
    press();
    await new Promise((go) => setTimeout(go, 30));
    return {
      heard: [heard.replace(/(tick;)+/, "tick;"), "Escape;tick;"],
      ended: [noted(), heard],
    };
  },

  "an effect follows its name"({ h, show, effect }) {
    const log = [];
    for (const name of ["one", "two"]) {
      effect(name, () => (log.push(`+${name}`), () => log.push(`-${name}`)));
    }
    for (const name of ["one", "one", "two"]) show(h("p", { "data-effect": name }));
    show(h("p", {}));
    return { log: [log, ["+one", "-one", "+two", "-two"]] };
  },

  "a handler waits for the patch its event comes from"({ h, set, show, app, noted, effect, $ }) {
    // The browser fires `blur` while the focused input is being removed.
    const rows = (...keys) => h("ul", {}, ...keys.map((k) =>
      h("li", { key: k }, h("input", { id: k, "@blur": `blur ${k}`, "@focus": k }))));
    show(rows("a", "b", "c"));
    $("#a").focus();
    effect("grab", (el) => el.focus());
    set(h("ul", {},
      h("li", { key: "c" }, h("input", { id: "c", "@focus": "c", "data-effect": "grab" }))));
    app.rerender();
    return {
      rows: [$("ul").innerHTML.match(/id="./g), ['id="c']],
      last: [noted().endsWith("c;"), true],
      settled: [app.exports.vyrnPatch(), "[]"],
    };
  },

  "a view that traps throws where it was rendered"({ app }) {
    app.exports.breakView("");
    let thrown = null;
    try {
      app.rerender();
    } catch (e) {
      thrown = e;
    }
    return { thrown: [String(thrown), "Error: the module exited with code 1"] };
  },

  "each copy of a component keeps its own state"({ app, $, noted }) {
    const show = (words) => {
      app.exports.showCounters(words);
      app.rerender();
      return $("div").textContent.replace(/\s+/g, " ");
    };
    const first = show("a b");
    const [, b] = $("div").children;
    b.querySelector("button").click();
    b.querySelector("button").click();
    b.querySelector("section section button").click();
    app.rerender();
    const pressed = $("div").textContent;
    const input = b.querySelector("input");
    input.value = "typed";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    b.querySelector("button").dispatchEvent(new Event("blur"));
    app.rerender();
    const typed = $("div").textContent;
    const moved = show("b c a");
    const gone = show("a");
    return {
      first: [first, "ainner0binner0"],
      "each handler on the way up sees what the one before it did": [pressed, "ainner0b5inner2"],
      typed: [[typed, noted()], ["ainner0typed5inner2", "5;"]],
      "a row that moves keeps its state": [moved, "typed5inner2cinner0ainner0"],
      "a row that goes loses it": [[gone, show("a b")], ["ainner0", "ainner0binner0"]],
    };
  },
  async "a patched view is the view built anew, over random trees"({ app, h, show, $ }) {
    const { makePageView, patchPageView, renderTree } = await import("/vyrn-dom.js");
    let state = 20270102;
    const upTo = (n) => {
      state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff;
      return (state >> 8) % n;
    };
    const pick = (list) => list[upTo(list.length)];
    // Two children of a node may have one key.
    const tree = (deep, inside) => {
      if (inside === "select") return h("option", { ...(upTo(2) && { key: pick("abc") }), value: pick("xyz") }, pick("pq"));
      const kind = upTo(10);
      if (kind === 0) return pick(["", "one", "<&two"]);
      if (kind === 1 && inside !== "svg") return { Raw: pick(["<b>r</b>", "s", ""]) };
      const tag = inside === "svg" ? pick(["g", "circle"]) : pick(["div", "div", "p", "span", "input", "select", "svg", "textarea"]);
      const attrs = {};
      if (upTo(3) === 0) attrs.key = pick("abcd");
      for (const name of ["class", "title", "value", "checked", "disabled", "data-x"]) {
        if (upTo(4) === 0) attrs[name] = pick("xyz");
      }
      const count = tag === "input" || tag === "textarea" || deep === 0 ? 0 : upTo(6);
      return h(tag, attrs, ...Array.from({ length: count }, () => tree(deep - 1, tag === "g" ? "svg" : tag)));
    };
    // What `dom` shows, without the nodes of others. A select whose view names no value is the browser's.
    const plain = (dom) => {
      const held = [...(dom.querySelectorAll?.("input,select[value],textarea") ?? [])].map((f) => `${f.value}/${f.checked}`);
      const copy = dom.cloneNode(true);
      copy.querySelectorAll?.("i").forEach((i) => i.remove());
      for (const el of [copy, ...copy.querySelectorAll("*")]) {
        const attrs = [...el.attributes].map((a) => [a.name, a.value]).sort();
        for (const [name] of attrs) el.removeAttribute(name);
        for (const [name, value] of attrs) el.setAttribute(name, value);
      }
      return `${copy.outerHTML} ${held}`;
    };
    const bad = [];
    let page = null;
    for (let round = 0; round < 300; round++) {
      const t = h("main", {}, ...Array.from({ length: upTo(5) }, () => tree(3)));
      try { show(t); } catch (e) { bad.push(`${round} ${e.message}`); break; }
      const json = app.exports.vyrnView();
      const fresh = renderTree(JSON.parse(json));
      const live = $("main");
      if (plain(live) !== plain(fresh)) bad.push(`${round} ${plain(live)}\n  ${plain(fresh)}`);
      if (page) patchPageView(page, json); else page = makePageView(json);
      if (plain(page.dom) !== plain(fresh)) bad.push(`page ${round} ${plain(page.dom)}\n  ${plain(fresh)}`);
      const all = [live, ...live.querySelectorAll("*")];
      for (const view of [all, [page.dom, ...page.dom.querySelectorAll("*")]]) {
        const at = pick(view);
        if (at.closest("i,svg,textarea,select")) continue;
        at.insertBefore(document.createElement("i"), pick([...at.childNodes, null]));
      }
      if (bad.length > 3) break;
    }
    return { differ: [bad, []] };
  },

  "what follows a v-if keeps its element when it switches"({ app, $ }) {
    app.exports.showForm("");
    app.rerender();
    const input = $("input");
    app.exports.showForm("refused");
    app.rerender();
    const shown = [$("form").textContent, $("input") === input];
    app.exports.showForm("");
    app.rerender();
    return {
      shown: [shown, ["refused", true]],
      hidden: [[$("form").textContent, $("input") === input], ["", true]],
    };
  },

  // Last, because vyrn-ui.js listens to the document from here on.
  async "components that a view shows are ready without a navigation"({ app, root, h, show, $ }) {
    await import("/vyrn-ui.js");
    const all = (s) => [...root.querySelectorAll(s)];
    const ready = () => ({
      days: all("[data-day]").length,
      tags: all("[data-tag]").map((tag) => tag.dataset.tag).join(),
      toast: $("[data-toasts]").matches(":popover-open"),
      slide: $("[data-place]").textContent,
      "half checked": $("[data-all]").indeterminate,
      "stops of the bar": all('[role="menubar"] [role="menuitem"]').map((item) => item.tabIndex).join(),
      "stops of the tabs": all('[role="tab"]').map((tab) => tab.tabIndex).join(),
    });
    const render = (day) => (app.exports.showParts(day), app.rerender());
    render("2026-12-24");
    const first = ready();
    $("#two-tab").click();
    $('[data-tag="books"]').focus();
    $('[data-step="1"]').click();
    const month = $("h2").textContent;
    render("2026-12-24");
    const again = [ready()["stops of the tabs"], document.activeElement.dataset.tag, $("h2").textContent === month];
    render("2026-02-03");
    const moved = all("[data-day]").length;
    const next = root.appendChild(document.createElement("section"));
    app.remount(next);
    return {
      first: [first, {
        days: 31, tags: "art,books", toast: true, slide: "1 of 2", "half checked": true,
        "stops of the bar": "0,-1", "stops of the tabs": "0,-1",
      }],
      "a render leaves what the user chose": [again, ["-1,0", "books", true]],
      "another date in the view": [moved, 28],
      "a new mount": [next.querySelectorAll("[data-day]").length, 28],
    };
  },
};

// Runs in the page: every case in turn, and answers what each found.
export async function drive() {
  const { mount } = await import("/vyrn-dom.js");
  const wasm = await (await fetch("/app.wasm")).arrayBuffer();
  const h = (tag, attrs, ...kids) => ({
    El: [
      tag,
      Object.entries(attrs).map(([n, v]) =>
        n === "key" ? { Key: v } : n[0] === "@" ? { On: [n.slice(1), v] } : { A: [n, v] }),
      kids.map((k) => (typeof k === "string" ? { Text: k } : k)),
    ],
  });
  // The view tree as the JSON of `Node` in `app.vyrn`: each case under its name there, with its
  // fields by theirs.
  const names = {
    El: ["Tag", "name", "attrs", "kids"],
    Text: ["Words", "value"],
    Raw: ["Written", "markup"],
    A: ["Named", "name", "value"],
    Key: ["Keyed", "value"],
    On: ["Hears", "event", "what"],
  };
  const written = (tree) => JSON.stringify(tree, (_, v) => {
    const [[kind, of] = []] = v && typeof v === "object" && !Array.isArray(v) ? Object.entries(v) : [];
    if (!(kind in names)) return v;
    const [name, ...fields] = names[kind];
    const values = fields.length === 1 ? [of] : of;
    return { [name]: Object.fromEntries(fields.map((f, i) => [f, values[i]])) };
  });
  const results = {};
  for (const [name, run] of Object.entries(cases)) {
    const root = document.body.appendChild(document.createElement("div"));
    try {
      const app = await mount(wasm.slice(0), root);
      const set = (tree) => app.exports.show(written(tree));
      const show = (tree) => {
        set(tree);
        app.rerender();
      };
      results[name] = await run({
        h, set, show, app, root,
        effect: app.effect,
        $: (s) => root.querySelector(s),
        noted: () => app.exports.noted(),
      });
      app.destroy();
    } catch (e) {
      results[name] = { "runs to its end": [String(e), "no error"] };
    }
    root.remove();
  }
  return results;
}
