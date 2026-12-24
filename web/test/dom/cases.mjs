// The cases of `web/test/dom.test.mjs`. Node imports their names; the page runs
// them.
//
// Each case runs in the page on a mount of its own and answers `[got, want]`
// pairs by name. In scope: `h(tag, attrs, ...kids)` builds a node (`key` is its
// key, `@event` its handler and payload), `show(tree)` renders, `$` queries the
// mount, `noted()` reads the handler log, `effect(name, fn)` registers an effect.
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

  "a new mount takes the whole view and the next patch fits it"({ h, show, app, root, $ }) {
    show(h("p", {}, "one"));
    app.exports.show(JSON.stringify(h("ul", {}, h("li", {}, "a"))));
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

  "an event that does not bubble reaches its own element alone"({ h, show, noted, $ }) {
    show(h("div", { "@focus": ["note", "outer"], "@click": ["note", "div"] },
      h("button", { "@focus": ["note", "focus"], "@mouseenter": ["note", "enter"] }),
      h("a", {})));
    $("button").focus();
    $("button").dispatchEvent(new MouseEvent("mouseenter"));
    $("button").click();
    $("a").dispatchEvent(new FocusEvent("focus"));
    return { log: [noted(), "focus;enter;div;"] };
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

  "a handler waits for the patch its event comes from"({ h, show, app, noted, effect, $ }) {
    // The browser fires `blur` while the focused input is being removed.
    const rows = (...keys) => h("ul", {}, ...keys.map((k) =>
      h("li", { key: k }, h("input", { id: k, "@blur": ["note", k], "@focus": ["note", k] }))));
    show(rows("a", "b", "c"));
    $("#a").focus();
    effect("grab", (el) => el.focus());
    app.exports.show(JSON.stringify(h("ul", {},
      h("li", { key: "c" }, h("input", { id: "c", "@focus": ["note", "c"], "data-effect": "grab" })))));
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
};

// Runs in the page: every case in turn, then the results back to the server.
async function drive() {
  const { mount } = await import("/vyrn-dom.js");
  const wasm = await (await fetch("/app.wasm")).arrayBuffer();
  const h = (tag, attrs, ...kids) => ({
    El: [
      tag,
      Object.entries(attrs).map(([n, v]) =>
        n === "key" ? { Key: v } : n[0] === "@" ? { On: [n.slice(1), ...v] } : { A: [n, v] }),
      kids.map((k) => (typeof k === "string" ? { Text: k } : k)),
    ],
  });
  const results = {};
  for (const [name, run] of Object.entries(cases)) {
    const root = document.body.appendChild(document.createElement("div"));
    try {
      const app = await mount(wasm.slice(0), root);
      const show = (tree) => {
        app.exports.show(JSON.stringify(tree));
        app.rerender();
      };
      results[name] = await run({
        h, show, app, root,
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
  await fetch("/results", { method: "POST", body: JSON.stringify(results) });
}

if (globalThis.document) await drive();
