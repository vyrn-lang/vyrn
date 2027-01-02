// The components of `std/components`, `std/uikit` and `std/codekit` in headless Chrome, on the page that
// `web/test/components/page.vyrn` prints: what assistive technology reads, what the keyboard reaches, contrast in
// both colour schemes, and what works without `vyrn-ui.js`.
//
// Needs the release `vyrn` (`cargo build --release -p vyrn-cli`) and Chrome, at `$CHROME` or its usual place.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { readFile, readdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";

const web = new URL("../", import.meta.url);
const exe = process.platform === "win32" ? "vyrn.exe" : "vyrn";
const html = execFileSync(fileURLToPath(new URL(`../compiler/target/release/${exe}`, web)), [
  "run", fileURLToPath(new URL("test/components/page.vyrn", web)),
], { encoding: "utf8" });

// What assistive technology reads of each section, one row per node of a role in `READ`.
const READ = new Set([
  "ColorWell", "Date", "InputTime", "alert", "button", "checkbox", "columnheader", "combobox", "dialog", "grid", "image", "link", "list", "listbox", "menu", "menubar", "menuitem",
  "navigation", "note", "option", "progressbar", "radio", "region", "rowheader", "separator", "slider", "spinbutton", "status",
  "switch", "tab", "table", "tablist", "tabpanel", "textbox",
]);
// A field the browser builds out of parts of its own, which differ between languages and versions, and a month, which
// has a node per day.
const WHOLE = new Set(["ColorWell", "Date", "InputTime", "grid"]);
const STATES = ["checked", "disabled", "expanded", "invalid", "pressed", "required", "selected"];

const expected = {
  components: {
    "Breadcrumb": ["navigation Breadcrumb", "list", "link Docs"],
    "NavTree NavLabel": ["navigation Site", "list", "list", "link Install", "link Blog"],
    "Toc": ["navigation On this page", "list", "link First", "link Second"],
    "Pager": ["navigation Pages", "link Previous Welcome", "link Next Usage"],
    "Tabs TabPane": ["tablist Package manager", "tab npm selected", "tab Bun", "tab pnpm", "tabpanel npm"],
    "Menu MenuItem": ["button Page"],
    "Menubar": ["menubar Editor", "menuitem Files", "menuitem Edit", "menuitem Help"],
    "NavMenu NavMenuLink NavMenuPanel": ["navigation Main", "list", "button Docs", "link News"],
    "HoverCard": ["link Ada"],
    "Carousel": ["button Previous slide disabled", "button Next slide"],
    "Splitter": ["separator Files"],
    "CheckTree CheckRows": ["list", "checkbox Europe", "list", "checkbox Estonia checked", "checkbox Latvia", "checkbox At sea",
      "checkbox Americas", "list", "checkbox Canada", "checkbox United States", "checkbox Mexico", "checkbox South", "list", "checkbox Brazil", "checkbox Peru"],
    "Submenu": ["button File"],
    "ContextMenu": ["link Invoice 12"],
    "CommandPalette CommandGroup CommandItem": ["button Find"],
    "Dialog DialogButton": ["button Read the terms"],
    "Collapsible": [],
    "RadioGroup": ["radio Free", "radio Pro checked"],
    "Calendar": ["Date Day", "button Previous month disabled", "button Next month", "grid December 2026"],
    "Picker": ["button Country None"],
    "Toasts Toast": ["button Send"],
    "CheckboxGroup": ["checkbox Art", "checkbox Books checked"],
    "TipButton": ["button Store (Keeps a draft)"],
    "CodeBlock CopyButton": ["button Copy"],
    "TagsInput": ["list Labels", "button Remove art", "button Remove books", "textbox Labels"],
    "ThemeButton": ["button Theme: System"],
  },
  uikit: {
    "Accordion Collapsible": [],
    "Alert": ["note Saved"],
    "Avatar": ["image Ada Lovelace"],
    "Badge": [],
    "Button": ["button Save", "link Cancel", "button Delete disabled"],
    "Card": [],
    "Checkbox": ["checkbox News checked (Monthly)", "switch Beta"],
    "CheckboxGroup Group Notes": ["checkbox Art", "checkbox Books checked"],
    "ColorInput": ["ColorWell Accent"],
    "Combobox": ["combobox City"],
    "DateInput": ["Date Start"],
    "DatePicker Calendar": ["Date Due", "button Calendar"],
    "DateRange": ["Date From", "Date Until", "button Calendar"],
    "Dialog DialogButton": ["button Read the terms"],
    "Drawer": ["button Cart"],
    "Empty": [],
    "Input Field": ["textbox Email invalid (Not an address Used to sign in)"],
    "FileInput": ["button Photo"],
    "Kbd": [],
    "Listbox": ["listbox Regions", "option Estonia", "option Latvia selected", "option Norway", "option Åland"],
    "Menu MenuItem MenuLook": ["button Page"],
    "Menubar": ["menubar Editor", "menuitem Files", "menuitem Edit", "menuitem Help"],
    "NavMenu NavMenuLink NavMenuPanel": ["navigation Main", "list", "button Docs", "link News"],
    "HoverCard": ["link Ada"],
    "Carousel": ["button Previous slide disabled", "button Next slide"],
    "Splitter": ["separator Files"],
    "CheckTree": ["list", "checkbox Europe", "list", "checkbox Estonia checked", "checkbox Latvia", "checkbox At sea",
      "checkbox Americas", "list", "checkbox Canada", "checkbox United States", "checkbox Mexico", "checkbox South", "list", "checkbox Brazil", "checkbox Peru"],
    "Submenu": ["button File"],
    "ContextMenu": ["link Invoice 12"],
    "CommandPalette CommandGroup CommandItem": ["button Find"],
    "Pagination": ["navigation Posts", "list", "link 1", "link 4", "link 5", "link 6", "link 10"],
    "NumberInput": ["spinbutton Seats"],
    "Picker": ["button Countries Norway"],
    "PinInput": ["textbox Code (From the message.)"],
    "Rating": ["radio 1 star", "radio 2 stars", "radio 3 stars checked", "radio 4 stars", "radio 5 stars"],
    "TagsInput": ["list Labels", "button Remove art", "button Remove books", "textbox Labels (A comma ends one.)"],
    "Popover": ["button Share"],
    "Progress": ["progressbar Upload"],
    "RadioGroup": ["radio Art", "radio Books checked"],
    "Select": ["combobox Size", "option Small selected", "option Large"],
    "Separator": ["separator"],
    "Skeleton": ["status"],
    "Slider": ["slider Volume"],
    "Steps": ["list Checkout"],
    "Table": ["region Releases", "table Releases", "columnheader Version", "columnheader Date", "rowheader 1.0"],
    "Tabs TabPane": ["tablist Package manager", "tab npm selected", "tab Bun", "tab pnpm", "tabpanel npm"],
    "Textarea": ["textbox Message required"],
    "Timeline": ["list"],
    "TimeInput": ["InputTime At"],
    "Toasts Toast": ["button Save it"],
    "TipButton": ["button Store (Keeps a draft)"],
    "User": [],
  },
  codekit: {
    "Code Inks": ["button Copy"],
    "Diff": ["button Restore these lines"],
    "FileTree FileRows": ["navigation Files", "list", "list", "list", "button app.ts", "button main.rs added", "button README.md"],
    "FileIcon": [],
    "Markdown": ["link link", "list", "checkbox Done checked disabled"],
    "Patch": ["navigation Files changed", "list", "list", "link x.py modified"],
  },
};
// The kits with a menu, a dialog and tabs.
const FULL = ["components", "uikit"];

// The text of `document` whose contrast with what is painted behind it is under WCAG's level AA. A disabled control is
// exempt there. The canvas turns any CSS colour into bytes.
function lowContrast() {
  const paint = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
  const over = (...colours) => {
    paint.clearRect(0, 0, 1, 1);
    for (const colour of colours) {
      paint.fillStyle = colour;
      paint.fillRect(0, 0, 1, 1);
    }
    return [...paint.getImageData(0, 0, 1, 1).data.slice(0, 3)];
  };
  const light = (rgb) => {
    const [r, g, b] = rgb.map((c) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  // A canvas does not know the system colours, so an element says what the browser paints under the page.
  document.documentElement.style.backgroundColor ||= "Canvas";
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const low = [];
  while (texts.nextNode()) {
    const holder = texts.currentNode.parentElement;
    if (!texts.currentNode.data.trim() || holder.closest("script, style, :disabled")) continue;
    const { color, fontSize, fontWeight } = getComputedStyle(holder);
    const behind = [];
    for (let at = holder; at; at = at.parentElement) behind.unshift(getComputedStyle(at).backgroundColor);
    const [a, b] = [light(over(...behind, color)), light(over(...behind))].sort((x, y) => y - x);
    const size = parseFloat(fontSize);
    const least = size >= 24 || (size >= 18.66 && Number(fontWeight) >= 700) ? 3 : 4.5;
    const ratio = (a + 0.05) / (b + 0.05);
    if (ratio < least) low.push(`${texts.currentNode.data.trim()}: ${ratio.toFixed(2)}`);
  }
  return low;
}

const served = {
  "/": ["text/html", html],
  "/vyrn-ui.js": ["text/javascript", await readFile(new URL("vyrn-ui.js", web))],
};
const server = createServer((req, res) => {
  const [type, body] = served[req.url] ?? ["text/plain", ""];
  res.writeHead(served[req.url] ? 200 : 404, { "content-type": type }).end(body);
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const url = `http://127.0.0.1:${server.address().port}/`;

const CODES = { Tab: 9, Enter: 13, Escape: 27, F8: 119, PageUp: 33, PageDown: 34, " ": 32, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40 };

try {
  const skip = mayLackChrome();
  if (skip) test("the components in Chrome", { skip });
  else await withPage(async ({ send, on, goto, run }) => {
    const thrown = [];
    on("Runtime.exceptionThrown", ({ exceptionDetails: e }) => thrown.push(e.exception?.description ?? e.text));
    await send("Runtime.enable");
    const press = async (key, modifiers = 0) => {
      const code = CODES[key] ?? key.toUpperCase().charCodeAt(0);
      const text = modifiers ? undefined : key === "Enter" ? "\r" : key.length === 1 ? key : undefined;
      const event = { key, modifiers, code: key.length === 1 && key !== " " ? `Key${key.toUpperCase()}` : key, windowsVirtualKeyCode: code };
      await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", text, ...event });
      await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
    };
    const click = async (selector, scripts = true, button = "left") => {
      // A panel follows its button some frames after a scroll, so the place is read once it holds.
      const at = await run(`(async () => {
        const el = document.querySelector(${JSON.stringify(selector)});
        el.scrollIntoView({ block: "center" });
        const place = async () => {
          if (${scripts}) await new Promise(requestAnimationFrame);
          return el.getBoundingClientRect();
        };
        let [was, is] = [await place(), await place()];
        while (was.x !== is.x || was.y !== is.y) [was, is] = [is, await place()];
        return { x: is.x + is.width / 2, y: is.y + is.height / 2 };
      })()`);
      for (const type of ["mousePressed", "mouseReleased"]) {
        await send("Input.dispatchMouseEvent", { type, ...at, button, clickCount: 1 });
      }
      return at;
    };
    const focus = (selector) => run(`document.querySelector(${JSON.stringify(selector)}).focus()`);
    // A popover tells that it opened in a task of its own, which moves the focus.
    const settled = () => run("new Promise((done) => requestAnimationFrame(() => setTimeout(done)))");
    const focused = () => run("document.activeElement.textContent.trim()");
    const query = (selector) => run(`document.querySelector(${JSON.stringify(selector)}) !== null`);
    const shown = (selector) => run(`document.querySelector(${JSON.stringify(selector)}).checkVisibility()`);
    const prefer = (name, value) => send("Emulation.setEmulatedMedia", { features: [{ name, value }] });

    // The nodes a reader meets under `selector`, or on the whole page, in the order of the page.
    async function read(selector) {
      if (!selector) return (await send("Accessibility.getFullAXTree")).nodes.filter((n) => !n.ignored);
      const { result } = await send("Runtime.evaluate", { expression: `document.querySelector(${JSON.stringify(selector)})` });
      const { nodes } = await send("Accessibility.queryAXTree", { objectId: result.objectId });
      const byId = new Map(nodes.map((n) => [n.nodeId, n]));
      const inField = (n) => {
        const up = byId.get(n.parentId);
        return up !== undefined && (WHOLE.has(up.role?.value) || inField(up));
      };
      return nodes.filter((n) => !n.ignored && !inField(n));
    }
    const stated = (node) => {
      const on = (name) => String(node.properties?.find((p) => p.name === name)?.value.value) === "true";
      const about = node.description?.value;
      return [node.role.value, node.name?.value, ...STATES.filter(on), about && `(${about})`].filter(Boolean).join(" ");
    };

    await goto(url);

    for (const [kit, sections] of Object.entries(expected)) {
      await test(`every component of std/${kit} is on the page`, async () => {
        const files = (await readdir(new URL(`../std/${kit}`, web))).filter((f) => f.endsWith(".vyx")).map((f) => f.slice(0, -4));
        const onPage = await run(`[...document.querySelectorAll("[data-kit=${kit}] [data-of]")].map((s) => s.dataset.of)`);
        assert.deepEqual(onPage.flatMap((of) => of.split(" ")).sort(), files.sort());
        assert.deepEqual(onPage.sort(), Object.keys(sections).sort());
      });
      for (const [of, rows] of Object.entries(sections)) {
        await test(`std/${kit} ${of}: what assistive technology reads`, async () => {
          const nodes = await read(`[data-kit=${kit}] [data-of="${of}"]`);
          assert.deepEqual(nodes.filter((n) => READ.has(n.role.value)).map(stated), rows);
          const nameless = nodes.filter((n) => n.properties?.some((p) => p.name === "focusable" && p.value.value) && !n.name?.value);
          assert.deepEqual(nameless.map(stated), []);
        });
      }
    }

    await test("no rule keeps a word that only std/vyx reads, since a browser drops such a rule", () => {
      assert.equal(html.match(/[^{}]*:global\([^{}]*/g), null);
    });

    await test("a file's own icon is an image that runs nothing", async () => {
      assert.deepEqual(await run(`(() => {
        const inside = (of) => [...document.querySelectorAll('[data-of="' + of + '"] :is(img, .own).icon')].map((el) => el.localName);
        return [inside("FileIcon"), inside("FileTree FileRows"), inside("Patch")];
      })()`), [["img", "span"], ["img"], ["span", "span"]]);
      const { data } = await send("Page.captureScreenshot", { format: "png", clip: await run(`(() => {
        const at = document.querySelector('[data-of="FileIcon"] img').getBoundingClientRect();
        return { x: at.x + scrollX, y: at.y + scrollY, width: 2 * at.width + 8, height: at.height, scale: 1 };
      })()`), captureBeyondViewport: true });
      const [red, ink, text] = await run(`(async () => {
        const image = await createImageBitmap(await (await fetch("data:image/png;base64,${data}")).blob());
        const paint = new OffscreenCanvas(image.width, image.height).getContext("2d");
        paint.drawImage(image, 0, 0);
        const [img, own] = [...document.querySelectorAll('[data-of="FileIcon"] :is(img, .own)')].map((el) => el.getBoundingClientRect());
        const at = (el) => [...paint.getImageData(el.x - img.x + 8, 8, 1, 1).data.slice(0, 3)].join();
        return [at(img), at(own), getComputedStyle(document.querySelector('[data-of="FileIcon"]')).color];
      })()`);
      assert.equal(red, "255,0,0");
      assert.equal(ink, text.match(/\d+/g).join());
      assert.equal(await run("window.ran"), undefined);
    });

    await test("the current page and the current step are marked", async () => {
      assert.deepEqual(await run(`[...document.querySelectorAll("[data-of] [aria-current]:not([data-day])")].map((el) => [el.closest("[data-of]").dataset.of, el.textContent.trim(), el.getAttribute("aria-current")].join())`), [
        "Breadcrumb,Install,page", "NavTree NavLabel,Install,page", "Toc,First,location",
        "NavMenu NavMenuLink NavMenuPanel,News,page", "NavMenu NavMenuLink NavMenuPanel,News,page", "Pagination,5,page", "Steps,Address,step", "FileTree FileRows,README.md,true",
      ]);
    });

    await test("a control of the styled kit is at least 24 pixels wide and high", async () => {
      // What a dialog or a menu holds has no size until it opens. WCAG 2.5.8 leaves out a link in a line of text.
      await run('document.head.append(Object.assign(document.createElement("style"), { id: "all", textContent: "dialog, [popover], [data-lasts], .pane { display: block !important }" }))');
      assert.deepEqual(await run(`[...document.querySelectorAll("[data-kit=uikit] :is(a[href], button, input, select, textarea)")]
        .filter((el) => el.checkVisibility() && !(el.matches("a") && getComputedStyle(el).display === "inline"))
        .map((el) => (el.closest("label") ?? el))
        .filter((el) => el.getBoundingClientRect().width < 24 || el.getBoundingClientRect().height < 24)
        .map((el) => el.outerHTML.slice(0, 80))`), []);
    });

    await test("Tab reaches every control in the order of the page and shows where it is", async () => {
      await goto(url);
      const controls = await run(`(() => {
        window.controls = [...document.querySelectorAll("a[href], button, input, select, textarea, summary, [tabindex]")]
          .filter((el) => !el.disabled && el.tabIndex >= 0 && el.checkVisibility({ visibilityProperty: true }) && !(el.type === "radio" && !el.checked));
        return controls.length;
      })()`);
      const stops = [];
      // A date field has a stop for each of its parts, so a control may take more than one.
      for (let i = 0; i < 2 * controls && stops.length < controls; i += 1) {
        await press("Tab");
        const stop = await run(`(() => {
          const el = document.activeElement;
          const { outlineStyle, outlineWidth } = getComputedStyle(el);
          return { at: controls.indexOf(el), ring: outlineStyle !== "none" && parseFloat(outlineWidth) > 0, what: el.outerHTML.slice(0, 80) };
        })()`);
        if (stop.at !== stops.at(-1)?.at) stops.push(stop);
      }
      assert.equal(stops.length, controls);
      assert.deepEqual(stops.map((s) => s.at), stops.map((_, i) => i));
      assert.deepEqual(stops.filter((s) => !s.ring), []);
    });

    for (const kit of FULL) {
      const root = `[data-kit=${kit}]`;
      await test(`std/${kit}: a menu is worked with the keyboard`, async () => {
        await goto(url);
        await focus(`${root} [aria-haspopup=menu]`);
        await press("ArrowDown");
        await settled();
        assert.deepEqual((await read(`${root} [role=menu]`)).filter((n) => READ.has(n.role.value)).map(stated), [
          "menu Page", "menuitem Copy page", "menuitem Open source", "menuitem Copy link",
        ]);
        const met = [await focused()];
        for (const key of ["ArrowDown", "End", "ArrowDown", "c"]) {
          await press(key);
          met.push(await focused());
        }
        assert.deepEqual(met, ["Copy page", "Open source", "Copy link", "Copy page", "Copy link"]);
        await press("Escape");
        assert.equal(await shown(`${root} [role=menu]`), false);
        assert.equal(await focused(), "Page");
        for (const [key, why] of [["Enter", "a chosen item closes the menu"], ["Tab", "Tab closes the menu"]]) {
          await press("Enter");
          await settled();
          assert.equal(await focused(), "Copy page");
          await press(key);
          assert.equal(await shown(`${root} [role=menu]`), false, why);
        }
        await focus(`${root} [aria-haspopup=menu]`);
        await press("ArrowDown");
        await settled();
        await press("o");
        await press(" ");
        assert.deepEqual([await shown(`${root} [role=menu]`), await run("location.hash")], [false, "#first"], "Space follows a link");
        await run('history.replaceState(null, "", "/")');
      });

      await test(`std/${kit}: a menu item that is off does nothing`, async () => {
        await goto(url);
        await run(`(() => {
          window.ran = 0;
          for (const item of document.querySelectorAll("${root} [role=menu]:first-of-type > [role=menuitem]")) {
            item.setAttribute("aria-disabled", "true");
            item.addEventListener("click", () => (window.ran += 1));
          }
        })()`);
        await focus(`${root} [aria-haspopup=menu]`);
        await press("ArrowDown");
        await settled();
        for (const key of ["Enter", "o", "Enter", " "]) await press(key);
        assert.deepEqual([await shown(`${root} [role=menu]`), await focused(), await run("window.ran"), await run("location.hash")], [true, "Open source", 0, ""]);
      });

      await test(`std/${kit}: a list inside a menu is worked with the keyboard`, async () => {
        await goto(url);
        const [file, share] = kit === "uikit" ? ["#file-menu-2", "#share-menu-2"] : ["#file-menu", "#share-menu"];
        const open = async () => [await shown(file), await shown(share)];
        await focus(`[popovertarget=${file.slice(1)}]`);
        await press("Enter");
        await settled();
        assert.deepEqual((await read(file)).filter((n) => READ.has(n.role.value)).map(stated), ["menu File", "menuitem New", "menuitem Share", "menuitem Print"]);
        await press("s");
        await press("ArrowRight");
        await settled();
        assert.deepEqual([await focused(), await open()], ["By mail", [true, true]]);
        const beside = await run(`(() => { const [a, b] = ["[popovertarget=${share.slice(1)}]", "${share}"].map((s) => document.querySelector(s).getBoundingClientRect()); return b.left >= a.right - 1 && Math.abs(b.top - a.top) < 12; })()`);
        assert.equal(beside, true, "the list stands beside its item");
        await press("ArrowDown");
        await press("ArrowDown");
        assert.equal(await focused(), "By mail", "the arrow keys stay in the list");
        for (const key of ["ArrowLeft", "Escape"]) {
          await press(key);
          assert.deepEqual([await focused(), await open()], ["Share", [true, false]], key);
          await press("Enter");
          await settled();
          assert.equal(await focused(), "By mail");
        }
        await press("Enter");
        assert.deepEqual([await focused(), await open()], ["File", [false, false]], "a chosen item closes both lists");
      });

      await test(`std/${kit}: a list inside a menu opens under a resting pointer`, async () => {
        await goto(url);
        const [file, share] = kit === "uikit" ? ["#file-menu-2", "#share-menu-2"] : ["#file-menu", "#share-menu"];
        const over = async (selector) => {
          const at = await run(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
          await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...at });
          await run("new Promise((done) => setTimeout(done, 300))");
        };
        await click(`[popovertarget=${file.slice(1)}]`);
        await over(`[popovertarget=${share.slice(1)}]`);
        assert.equal(await shown(share), true);
        await click(`[popovertarget=${share.slice(1)}]`);
        assert.equal(await shown(share), true, "a click after the pointer rested leaves it open");
        await over(`${share} [role=menuitem]`);
        assert.equal(await shown(share), true);
        await over(`${file} > [role=menuitem]`);
        assert.deepEqual([await shown(file), await shown(share), await focused()], [true, false, "New"]);
      });

      await test(`std/${kit}: a right click opens the menu of its place`, async () => {
        await goto(url);
        const menu = kit === "uikit" ? "#row-menu-2" : "#row-menu";
        const at = await click(`[data-menu=${menu.slice(1)}] a`, true, "right");
        await run("new Promise((done) => setTimeout(done, 100))");
        assert.deepEqual((await read(menu)).filter((n) => READ.has(n.role.value)).map(stated), ["menu Row", "menuitem Copy", "menuitem Delete"]);
        assert.equal(await focused(), "Copy");
        const off = await run(`(() => { const r = document.querySelector("${menu}").getBoundingClientRect(); return [r.left - ${at.x}, r.top - ${at.y}].map(Math.abs); })()`);
        assert.ok(off.every((d) => d < 2), String(off));
        await press("Escape");
        assert.equal(await shown(menu), false);
        await focus(`[data-menu=${menu.slice(1)}] a`);
        await run(`document.activeElement.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: innerWidth - 2, clientY: innerHeight - 2 }))`);
        await run("new Promise((done) => setTimeout(done, 100))");
        assert.equal(await run(`(() => { const r = document.querySelector("${menu}").getBoundingClientRect(); return r.right <= innerWidth && r.bottom <= innerHeight; })()`), true, "it stays in the window");
        await press("ArrowDown");
        await press("Enter");
        assert.deepEqual([await shown(menu), await focused()], [false, "Invoice 12"]);
      });

      await test(`std/${kit}: a command palette opens by its keys and runs what is found`, async () => {
        await goto(url);
        const [palette, terms, keys] = kit === "uikit" ? ["#palette-2", "#terms-2", 10] : ["#palette", "#terms", 2];
        await press("k", keys);
        assert.deepEqual((await read()).filter((n) => READ.has(n.role.value)).map(stated), [
          "dialog Commands", "button Close", "link First part", "link Second part", "button Read the terms",
        ]);
        assert.equal(await run("document.activeElement.type"), "search");
        await send("Input.insertText", { text: "sec" });
        assert.deepEqual(await run(`[...document.querySelectorAll("${palette}-list :is(a, legend, button)")].filter((el) => el.checkVisibility()).map((el) => el.textContent.trim())`), ["Pages", "Second part"]);
        await press("Enter");
        assert.deepEqual([await query(`${palette}[open]`), await run("location.hash")], [false, "#second"]);
        await press("k", keys);
        assert.equal(await run(`document.querySelector("${palette} [type=search]").value`), "");
        await send("Input.insertText", { text: "terms" });
        await press("ArrowDown");
        assert.equal(await focused(), "Read the terms");
        await press("Enter");
        assert.deepEqual([await query(`${palette}[open]`), await query(`${terms}:modal`)], [false, true]);
        await run('history.replaceState(null, "", "/")');
      });

      await test(`std/${kit}: a menu bar is one stop, and arrow keys go along it and into its lists`, async () => {
        await goto(url);
        const x = kit === "uikit" ? "-2" : "";
        const bar = `${root} [role=menubar]`;
        const lists = () => run(`[...document.querySelectorAll("${bar} :popover-open")].map((m) => m.id).join()`);
        const stops = () => run(`[...document.querySelectorAll("${bar} > [role=menuitem], ${bar} > div > [role=menuitem]")].map((i) => i.tabIndex)`);
        assert.deepEqual(await stops(), [0, -1, -1]);
        await run(`document.querySelector("${bar}").scrollIntoView({ block: "center" })`);
        await focus(`${bar} [role=menuitem]`);
        const met = [];
        for (const key of ["ArrowRight", "ArrowRight", "ArrowRight", "ArrowDown", "ArrowRight", "ArrowLeft", "End", "ArrowRight", "ArrowLeft", "ArrowRight", "ArrowRight", "ArrowRight"]) {
          await press(key);
          await settled();
          met.push([await focused(), await lists()].filter(Boolean).join());
        }
        assert.deepEqual(met, [
          "Edit", "Help", "Files", `New file,bar-file${x}`, `Undo,bar-edit${x}`, `New file,bar-file${x}`, `Recent,bar-file${x}`,
          `One,bar-file${x},bar-recent${x}`, `Recent,bar-file${x}`, `One,bar-file${x},bar-recent${x}`, `Undo,bar-edit${x}`, "Help",
        ]);
        assert.deepEqual(await stops(), [-1, -1, 0]);
        await press("ArrowLeft");
        await press("ArrowDown");
        await settled();
        const under = await run(`(() => { const [a, b] = ["[popovertarget=bar-edit${x}]", "#bar-edit${x}"].map((s) => document.querySelector(s).getBoundingClientRect()); return b.top >= a.bottom - 1 && Math.abs(b.left - a.left) < 2; })()`);
        assert.equal(under, true, "a list stands under its item");
        await press("Escape");
        assert.deepEqual([await focused(), await lists()], ["Edit", ""]);
        await click(`[popovertarget=bar-edit${x}]`);
        await settled();
        assert.equal(await lists(), `bar-edit${x}`);
        await click(`[popovertarget=bar-edit${x}]`);
        assert.equal(await lists(), "", "a second click closes the list");
      });

      await test(`std/${kit}: a panel of links opens from the navigation and closes on a link`, async () => {
        await goto(url);
        const panel = kit === "uikit" ? "#nav-docs-2" : "#nav-docs";
        await focus(`[popovertarget=${panel.slice(1)}]`);
        await press("Enter");
        assert.deepEqual((await read(panel)).filter((n) => READ.has(n.role.value)).map(stated), ["list Docs", "link Guide", "link Library"]);
        await press("Tab");
        assert.equal(await focused(), "Guide");
        await press("Enter");
        assert.deepEqual([await shown(panel), await run("location.hash")], [false, "#first"]);
        await run('history.replaceState(null, "", "/")');
      });

      await test(`std/${kit}: a card shows on focus and under the pointer, holds links and closes on Escape`, async () => {
        await goto(url);
        const card = kit === "uikit" ? "#ada-card-2" : "#ada-card";
        const link = `[aria-details=${card.slice(1)}]`;
        const wait = (ms) => run(`new Promise((done) => setTimeout(done, ${ms}))`);
        const seen = () => run(`getComputedStyle(document.querySelector("${card}")).visibility === "visible"`);
        const over = async (selector) => {
          const at = await run(`(() => { const el = document.querySelector("${selector}"); const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
          await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...at });
          await wait(300);
        };
        assert.equal(await seen(), false);
        await focus(link);
        await wait(300);
        assert.equal(await seen(), true);
        await press("Tab");
        assert.equal(await focused(), "Her posts");
        await press("Escape");
        assert.equal(await seen(), false);
        await focus("[data-cycle]");
        await run(`document.querySelector("${link}").scrollIntoView({ block: "center" })`);
        await over(link);
        assert.equal(await seen(), true);
        await over(`${card} a`);
        assert.equal(await seen(), true, "the pointer may go into the card");
        await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1, y: 1 });
        await wait(300);
        assert.equal(await seen(), false);
      });

      await test(`std/${kit}: slides go by button, by key and by hand`, async () => {
        await goto(url);
        const box = `${root} [data-of=Carousel]`;
        const place = () => run(`document.querySelector("${box} [data-place]").textContent`);
        const rests = () => run("new Promise((done) => setTimeout(done, 700))");
        await run(`document.querySelector("${box}").scrollIntoView({ block: "center" })`);
        assert.equal(await place(), "1 of 3");
        await focus(`${box} [data-slide="1"]`);
        await press("Enter");
        await rests();
        assert.deepEqual([await place(), await run('document.querySelector("body > [role=status]")?.textContent')], ["2 of 3", "2 of 3"]);
        await press("Enter");
        await rests();
        assert.deepEqual([await place(), await run('document.activeElement.getAttribute("aria-disabled")')], ["3 of 3", "true"]);
        await focus(`${box} [data-slides]`);
        await press("ArrowLeft");
        await rests();
        assert.equal(await place(), "2 of 3", "the browser scrolls a row with focus");
      });

      await test(`std/${kit}: the bar between two panes moves by key and by pointer`, async () => {
        await goto(url);
        const bar = `${root} [role=separator][aria-valuenow]`;
        const at = () => run(`Number(document.querySelector("${bar}").getAttribute("aria-valuenow"))`);
        const share = () => run(`(() => { const b = document.querySelector("${bar}"); return Math.round((100 * b.previousElementSibling.getBoundingClientRect().width) / b.parentElement.getBoundingClientRect().width); })()`);
        assert.equal(await at(), 25);
        const met = [];
        await focus(bar);
        for (const key of ["ArrowRight", "ArrowLeft", "ArrowLeft", "ArrowLeft", "End", "Home"]) {
          await press(key);
          met.push(await at());
        }
        assert.deepEqual(met, [30, 25, 20, 20, 90, 20]);
        const from = await run(`(() => { const b = document.querySelector("${bar}"); b.scrollIntoView({ block: "center" }); const r = b.getBoundingClientRect(), p = b.parentElement.getBoundingClientRect(); return { x: r.x + 2, y: r.y + 4, half: p.x + p.width / 2 }; })()`);
        await send("Input.dispatchMouseEvent", { type: "mousePressed", x: from.x, y: from.y, button: "left", clickCount: 1 });
        await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: from.half, y: from.y, button: "left", buttons: 1 });
        await send("Input.dispatchMouseEvent", { type: "mouseReleased", x: from.half, y: from.y, button: "left", clickCount: 1 });
        await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 5, y: from.y });
        assert.equal(await at(), 50, "the bar stays where it was let go");
        assert.ok(Math.abs((await share()) - 50) <= 1);
      });

      await test(`std/${kit}: a group of checkboxes is checked as one`, async () => {
        await goto(url);
        const name = kit === "uikit" ? "where-2" : "where";
        const all = `${root} [data-all]`;
        const sent = () => run(`new FormData(document.querySelector("[name=${name}]").form).getAll("${name}").join()`);
        const state = () => run(`(() => { const a = document.querySelector("${all}"); return [a.checked, a.indeterminate]; })()`);
        assert.deepEqual([await sent(), await state()], ["ee", [false, true]]);
        await focus(all);
        await press(" ");
        assert.deepEqual([await sent(), await state()], ["ee,lv", [true, false]]);
        await press(" ");
        assert.deepEqual([await sent(), await state()], ["", [false, false]]);
        await run(`document.querySelector("${all}").form.reset()`);
        await settled();
        assert.deepEqual([await sent(), await state()], ["ee", [false, true]]);
        const groups = () => run(`[...document.querySelectorAll("${root} [data-all]")].map((a) => (a.indeterminate ? "some" : a.checked ? "all" : "none")).join()`);
        await run(`window.changes = []; document.querySelector("[name=${name}]").form.addEventListener("change", (e) => window.changes.push([e.target.value, e.target.form.querySelectorAll("[name=${name}]:checked").length].join(":")))`);
        await focus(`${root} [data-all][aria-label=Americas]`);
        await press(" ");
        assert.deepEqual([await sent(), await groups()], ["ee,ca,us,mx,br,pe", "some,all,all"]);
        assert.deepEqual(await run("window.changes"), ["on:1", "ca:6", "us:6", "mx:6", "br:6", "pe:6"], "each change is told once all are made");
        await focus(`${root} [data-all][aria-label=South]`);
        await press(" ");
        assert.deepEqual([await sent(), await groups()], ["ee,ca,us,mx", "some,some,none"]);
        await focus(`${root} [data-all][aria-label=Americas]`);
        await press(" ");
        assert.deepEqual([await sent(), await groups()], ["ee,ca,us,mx,br,pe", "some,all,all"]);
        await press(" ");
        assert.deepEqual([await sent(), await groups()], ["ee", "some,none,none"]);
      });

      await test(`std/${kit}: tags are added and removed with the keyboard`, async () => {
        await goto(url);
        const name = kit === "uikit" ? "labels-2" : "labels";
        const held = () => run(`new FormData(document.getElementById("${name}").form).get("${name}")`);
        const tags = () => run(`[...document.querySelectorAll("${root} [data-tag]")].map((b) => b.dataset.tag).join()`);
        const said = () => run(`new Promise((done) => setTimeout(() => done(document.querySelector("body > [role=status]")?.textContent), 200))`);
        assert.deepEqual([await held(), await tags()], ["art, books", "art,books"]);
        await run(`document.getElementById("${name}").form.addEventListener("submit", (e) => { e.preventDefault(); window.sent = true; })`);
        await focus(`#${name}-entry`);
        await send("Input.insertText", { text: "music" });
        await press("Enter");
        assert.deepEqual([await held(), await run("window.sent === true"), await said()], ["art, books, music", false, "Added: music"]);
        await send("Input.insertText", { text: "film, art," });
        assert.equal(await held(), "art, books, music, film");
        await press("Backspace");
        assert.equal(await run("document.activeElement.dataset.tag"), "film");
        await press("Backspace");
        assert.deepEqual([await held(), await said(), await run("document.activeElement.id")], ["art, books, music", "Removed: film", `${name}-entry`]);
        await press("ArrowLeft");
        await press("Home");
        await press("Delete");
        assert.deepEqual([await tags(), await run("document.activeElement.dataset.tag")], ["books,music", "books"]);
        await click(`${root} [data-tag=music]`);
        assert.equal(await held(), "books");
        await send("Input.insertText", { text: "late" });
        await focus("[data-cycle]");
        assert.equal(await held(), "books, late", "what is typed is not lost");
        await run(`document.getElementById("${name}").form.reset()`);
        await settled();
        assert.equal(await tags(), "art,books");
      });

      await test(`std/${kit}: a dialog takes the focus, holds the page still and gives the focus back`, async () => {
        await goto(url);
        await focus(`${root} [command=show-modal]`);
        await press("Enter");
        assert.deepEqual((await read()).filter((n) => READ.has(n.role.value)).map(stated), ["dialog Terms", "button Close"]);
        assert.equal(await run('document.activeElement.closest("dialog") !== null'), true);
        await press("Escape");
        assert.equal(await query(`${root} dialog[open]`), false);
        assert.equal(await focused(), "Read the terms");
        await press("Enter");
        await click(`${root} dialog [command=close]`);
        assert.equal(await query(`${root} dialog[open]`), false);
      });

      await test(`std/${kit}: tabs are worked with the keyboard`, async () => {
        await goto(url);
        await focus(`${root} [role=tab]`);
        const met = [];
        for (const key of ["ArrowRight", "End", "ArrowRight", "ArrowLeft", "Home"]) {
          await press(key);
          met.push(await run(`[document.activeElement.textContent, ...[...document.querySelectorAll("${root} [role=tabpanel]")].filter((p) => p.checkVisibility()).map((p) => p.textContent.trim())].join()`));
        }
        assert.deepEqual(met, ["Bun,bun install", "pnpm,pnpm install", "npm,npm install", "pnpm,pnpm install", "npm,npm install"]);
      });

      await test(`std/${kit}: one collapsible of a group is open at a time`, async () => {
        await goto(url);
        const open = () => run(`[...document.querySelectorAll("${root} details[name]")].map((d) => d.open)`);
        await focus(`${root} details[name] summary`);
        await press("Enter");
        assert.deepEqual(await open(), [true, false]);
        await press("Tab");
        await press(" ");
        assert.deepEqual(await open(), [false, true]);
      });
    }

    for (const [kit, tip] of [["components", "#save-tip"], ["uikit", "#save-tip-2"]]) {
      await test(`std/${kit}: a tip shows on focus and under the pointer, and Escape closes it`, async () => {
        await goto(url);
        const seen = () => run(`getComputedStyle(document.querySelector("${tip}")).visibility === "visible"`);
        assert.equal(await seen(), false);
        await focus(`[aria-describedby="${tip.slice(1)}"]`);
        assert.equal(await seen(), true);
        await press("Escape");
        assert.equal(await seen(), false);
        await focus("[data-cycle]");
        await focus(`[aria-describedby="${tip.slice(1)}"]`);
        assert.equal(await seen(), true);
        const under = await run(`(() => {
          const [b, t] = [document.querySelector('[aria-describedby="${tip.slice(1)}"]'), document.querySelector("${tip}")].map((el) => el.getBoundingClientRect());
          return t.top >= b.bottom - 1 && t.top < b.bottom + 12 && t.left < b.right && t.right > b.left;
        })()`);
        assert.equal(under, true, "the tip stands under its button");
        await focus("[data-cycle]");
        const at = await run(`(() => { const el = document.querySelector('[aria-describedby="${tip.slice(1)}"]'); el.scrollIntoView({ block: "center" }); const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
        await send("Input.dispatchMouseEvent", { type: "mouseMoved", ...at });
        assert.equal(await seen(), true);
        await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1, y: 1 });
        assert.equal(await seen(), false);
      });
    }

    const spoken = () => run(`new Promise((done) => setTimeout(() => done(document.querySelector("body > [role=status]")?.textContent), 200))`);
    const rowsIn = (list) => run(`[...document.querySelectorAll("${list} label")].filter((l) => l.checkVisibility()).map((l) => l.textContent.trim())`);
    const write = (text) => send("Input.insertText", { text });
    const chosen = (name) => run(`document.querySelector("#${name}-chosen").textContent`);
    const sent = (name) => run(`new FormData(document.querySelector("#${name}").closest("form")).getAll("${name}")`);

    await test("a picker of one is searched and answered with the keyboard", async () => {
      await goto(url);
      await focus("#country");
      await press("Enter");
      await settled();
      assert.equal(await run("document.activeElement.type"), "search");
      assert.deepEqual((await read("#country-panel")).filter((n) => READ.has(n.role.value)).map(stated), [
        "dialog Country", "radio Estonia", "radio Latvia", "radio Norway", "radio Åland",
      ]);
      await write("al");
      assert.deepEqual(await rowsIn("#country-list"), ["Åland"]);
      assert.equal(await spoken(), "Matches: 1");
      assert.deepEqual(await run('[...document.querySelectorAll("#country-list fieldset")].map((g) => g.checkVisibility())'), [false, true]);
      await press("Enter");
      assert.equal(await shown("#country-panel"), false);
      assert.equal(await run("document.activeElement.id"), "country");
      assert.equal(await chosen("country"), "Åland");
      assert.deepEqual(await sent("country"), ["ax"]);
      await press("Enter");
      await settled();
      assert.equal((await rowsIn("#country-list")).length, 4, "the search starts empty again");
      await write("zz");
      assert.deepEqual([await rowsIn("#country-list"), await shown("[data-empty=country-list]")], [[], true]);
      await press("Escape");
      if (await shown("#country-panel")) await press("Escape");
      assert.equal(await shown("#country-panel"), false);
      assert.deepEqual(await sent("country"), ["ax"]);
    });

    await test("a picker of several stays open, and arrow keys pick nothing", async () => {
      await goto(url);
      await focus("#countries");
      await press("Enter");
      await settled();
      const met = [];
      for (const key of ["ArrowDown", "ArrowDown", "End", "Home"]) {
        await press(key);
        met.push(await run('document.activeElement.closest("label").textContent.trim()'));
      }
      assert.deepEqual(met, ["Estonia", "Latvia", "Åland", "Estonia"]);
      assert.deepEqual(await sent("countries"), ["no"]);
      await press("Enter");
      assert.equal(await shown("#countries-panel"), true);
      assert.equal(await chosen("countries"), "Estonia, Norway");
      await press("ArrowUp");
      assert.equal(await run("document.activeElement.type"), "search");
      await run('document.querySelector("#countries").closest("form").reset()');
      await settled();
      assert.equal(await chosen("countries"), "Norway");
    });

    const later = (ms) => run(`new Promise((done) => setTimeout(done, ${ms}))`);

    await test("a message is shown, read out, held by the focus and gone after its time", async () => {
      await goto(url);
      await run('document.querySelector("#saved").dataset.lasts = "0.6"');
      await focus("[commandfor=saved][command='--show']");
      await press("Enter");
      assert.equal(await spoken(), "Saved The page is public.");
      assert.equal(await shown("#saved"), true);
      assert.equal(await run("document.activeElement.textContent.trim()"), "Save it", "a message takes no focus");
      await press("F8");
      assert.equal(await run('document.activeElement.getAttribute("aria-label")'), "Notifications");
      await later(1200);
      assert.equal(await shown("#saved"), true, "the time stops while the focus is on it");
      await focus("[commandfor=saved][command='--show']");
      await run('window.closes = 0; document.querySelector("#saved").addEventListener("close", () => (window.closes += 1))');
      await later(1200);
      assert.deepEqual([await shown("#saved"), await run("window.closes")], [false, 1]);
    });

    await test("a message shown over a dialog is read out and is not hidden by it", async () => {
      await goto(url);
      await run('document.querySelector("#failed").hidden = false');
      await later(100);
      await run('document.querySelector("#terms").showModal(); document.querySelector("#saved").hidden = false');
      await later(300);
      assert.equal(await run('document.querySelector("dialog:modal > [role=status]").textContent'), "Saved The page is public.");
      const over = await run(`(() => { const box = document.querySelector("#saved").parentElement; box.style.pointerEvents = "auto"; return box.matches(":popover-open"); })()`);
      assert.equal(over, true);
    });

    await test("a message is closed with the keyboard and gives the focus back", async () => {
      await goto(url);
      await run('document.querySelector("#failed").hidden = false');
      await later(100);
      const inCorner = await run(`(() => { const r = document.querySelector("#failed").getBoundingClientRect(); return innerWidth - r.right < 40 && innerHeight - r.bottom < 40; })()`);
      assert.equal(inCorner, true);
      for (const key of ["Enter", "Escape"]) {
        await run('document.querySelector("#failed").hidden = false');
        await later(50);
        await focus("#mail");
        await press("F8");
        await press("Tab");
        assert.equal(await focused(), "Dismiss");
        await press(key);
        assert.equal(await shown("#failed"), false, key);
        assert.equal(await run("document.activeElement.id"), "mail", key);
      }
    });

    const onDay = () => run("document.activeElement.dataset.day");

    await test("a calendar is worked with the keyboard and holds to its bounds", async () => {
      await goto(url);
      const root = "[data-kit=components] [data-dates]";
      await run('document.documentElement.lang = "en-GB"; document.dispatchEvent(new Event("vyrn:nav-end"))');
      assert.equal(await run(`document.querySelector("${root} th").textContent`), "Mon");
      assert.match(await run(`document.querySelector("${root} [aria-selected=true] button").getAttribute("aria-label")`), /^Thursday,? 24 December 2026$/);
      assert.equal(await run(`document.querySelectorAll("${root} [tabindex='0']").length`), 1);
      await focus(`${root} [tabindex='0']`);
      const met = [];
      for (const key of ["ArrowRight", "ArrowDown", "Home", "End", "PageDown", "ArrowUp", "PageUp", "PageUp"]) {
        await press(key);
        met.push(await onDay());
      }
      assert.deepEqual(met, ["2026-12-25", "2027-01-01", "2027-01-01", "2027-01-03", "2027-02-03", "2027-01-27", "2026-12-27", "2026-12-05"]);
      assert.equal(await run(`document.querySelector("${root} [data-step='-1']").disabled`), true);
      await press("Enter");
      assert.equal(await run('document.querySelector("#day").value'), "2026-12-05");
      await click(`${root} [data-day="2026-12-26"]`);
      assert.equal(await run('document.querySelector("#day").value'), "2026-12-05", "a taken day is not picked");
      await run('document.querySelector("#day").value = "2026-12-26"; document.querySelector("#day").dispatchEvent(new Event("input", { bubbles: true }))');
      assert.equal(await run('document.querySelector("#day").validationMessage'), "This day is taken.");
    });

    await test("a calendar of a page whose lang is no language tag speaks the browser's", async () => {
      await goto(url);
      for (const lang of ["de", "en_US"]) await run(`document.documentElement.lang = "${lang}"; document.dispatchEvent(new Event("vyrn:nav-end"))`);
      assert.equal(await run('document.querySelector("[data-kit=components] [data-dates] h2").textContent'), "December 2026");
    });

    await test("a date picker opens on its day, fills its field and gives the focus back", async () => {
      await goto(url);
      await focus("[popovertarget=due-calendar]");
      await press("Enter");
      await settled();
      assert.equal(await onDay(), "2026-12-24");
      await press("ArrowLeft");
      await press("Enter");
      assert.equal(await run('document.querySelector("#due").value'), "2026-12-23");
      assert.equal(await shown("#due-calendar"), false);
      assert.equal(await focused(), "Calendar");
    });

    await test("a range is picked in two steps and holds no taken day", async () => {
      await goto(url);
      const values = () => run('[...new FormData(document.querySelector("#stay-start").form).values()]');
      const pick = (day) => click(`#stay-calendar [data-day="${day}"]`);
      await click("[popovertarget=stay-calendar]");
      await settled();
      while (await query('#stay-calendar [data-step="-1"]:enabled')) await run(`document.querySelector("#stay-calendar [data-step='-1']").click()`);
      await pick("2026-12-24");
      assert.deepEqual(await values(), ["2026-12-24", ""]);
      await pick("2026-12-28");
      assert.deepEqual(await values(), ["2026-12-28", ""], "a range over a taken day starts again");
      await pick("2026-12-30");
      assert.deepEqual(await values(), ["2026-12-28", "2026-12-30"]);
      assert.equal(await shown("#stay-calendar"), false);
      assert.match(await spoken(), /28.*30/);
      assert.equal(await run('document.querySelectorAll("#stay-calendar [aria-selected=true]").length'), 3);
      assert.equal(await run('document.querySelector("#stay-end").min'), "2026-12-28");
      await run('document.querySelector("#stay-start").value = "2026-12-24"; document.querySelector("#stay-start").dispatchEvent(new Event("input", { bubbles: true }))');
      assert.equal(await run('document.querySelector("#stay-end").validationMessage'), "This day is taken.");
      await run('document.querySelector("#stay-start").form.reset()');
      await settled();
      assert.deepEqual([await values(), await run('document.querySelectorAll("#stay-calendar [aria-selected=true]").length')], [["", ""], 0]);
    });

    await test("a drawer stands at its edge, takes the focus and gives it back", async () => {
      await goto(url);
      await focus("[commandfor=cart]");
      await press("Enter");
      assert.deepEqual((await read()).filter((n) => READ.has(n.role.value)).map(stated), ["dialog Your cart", "button Close"]);
      const { right, top, high, wide } = await run(`(() => { const r = document.querySelector("#cart").getBoundingClientRect(); return { right: r.right, top: r.top, high: r.height === innerHeight, wide: document.documentElement.clientWidth }; })()`);
      assert.deepEqual([right, top, high], [wide, 0, true]);
      await press("Escape");
      assert.equal(await focused(), "Cart");
    });

    await test("the browser holds a number to its bounds and an arrow key moves a bar of answers", async () => {
      await goto(url);
      await run('document.querySelector("#seats").value = "12"');
      assert.equal(await run('document.querySelector("#seats").validity.rangeOverflow'), true);
      await focus("[name=view]:checked");
      await press("ArrowLeft");
      assert.equal(await run('document.querySelector("[name=view]:checked").value'), "a");
    });

    await test("a select whose value is no choice is empty, and a required one is not sent", async () => {
      await goto(url);
      assert.deepEqual(await run('(({ value, validity, selectedOptions: [o] }) => [value, validity.valueMissing, o.hidden])(document.querySelector("#plan-gone"))'), ["", true, true]);
    });

    await test("a code is one field, held to its length and its digits", async () => {
      await goto(url);
      await focus("#code");
      await send("Input.insertText", { text: "1234567" });
      assert.deepEqual(await run('(() => { const c = document.querySelector("#code"); return [c.value, c.validity.valid, c.scrollLeft]; })()'), ["123456", true, 0]);
      await run('document.querySelector("#code").value = "12a"');
      assert.equal(await run('document.querySelector("#code").validity.patternMismatch'), true);
    });

    await test("a rating is a group of radio buttons", async () => {
      await goto(url);
      await focus("[name=stay-rating]:checked");
      await press("ArrowRight");
      assert.equal(await run('new FormData(document.querySelector("[name=stay-rating]").form).get("stay-rating")'), "4");
      const filled = await run(`[...document.querySelectorAll("[data-of=Rating] label")].map((l) => getComputedStyle(l, "::before").content.includes("\u2605"))`);
      assert.deepEqual(filled, [true, true, true, true, false]);
    });

    await test("a popover closes on Escape and gives the focus back", async () => {
      await goto(url);
      await focus("[popovertarget=share]");
      await press("Enter");
      assert.deepEqual((await read("#share")).filter((n) => READ.has(n.role.value)).map(stated), ["dialog Share"]);
      await press("Escape");
      assert.equal(await shown("#share"), false);
      assert.equal(await focused(), "Share");
    });

    await test("the theme choice is said, and kept for the next page", async () => {
      await goto(url);
      await focus("[data-cycle]");
      await press("Enter");
      await press("Enter");
      assert.equal(await run("document.documentElement.dataset.theme"), "dark");
      assert.match(await run('document.querySelector("body > [role=status]").textContent'), /^Theme:\s+Dark$/);
      await goto(url);
      assert.equal(await run("document.documentElement.dataset.theme"), "dark");
      await run("localStorage.clear()");
    });

    await test("a copy button says what came of it", async () => {
      await goto(url);
      await click("[data-copy]");
      const said = await run(`new Promise((done) => {
        const look = () => {
          const region = document.querySelector("body > [role=status]");
          return region?.textContent ? done(region.textContent === document.querySelector("[data-copy]").textContent) : requestAnimationFrame(look);
        };
        look();
      })`);
      assert.equal(said, true);
      await goto(url);
      await run('window.icon = document.querySelector("[data-copy]").appendChild(document.createElement("i"))');
      await click("[data-copy]");
      const back = await run(`new Promise((done) => {
        const button = document.querySelector("[data-copy]");
        let gone = false;
        const look = () => {
          gone ||= !window.icon.isConnected;
          return (gone && !button.dataset.state) ? done(window.icon.isConnected) : requestAnimationFrame(look);
        };
        look();
      })`);
      assert.equal(back, true, "what stood in the button comes back");
    });

    await test("the list of sections marks the one being read", async () => {
      await goto(url);
      const marked = (id) => run(`new Promise((done) => {
        document.getElementById("${id}").scrollIntoView();
        requestAnimationFrame(() => requestAnimationFrame(() => done(document.querySelector("[aria-current=location]")?.textContent)));
      })`);
      assert.deepEqual([await marked("second"), await marked("first")], ["Second", "First"]);
    });

    for (const scheme of ["light", "dark"]) {
      await test(`text has the contrast of level AA in a ${scheme} scheme`, async () => {
        await prefer("prefers-color-scheme", scheme);
        await goto(url);
        assert.deepEqual(await run(`(${lowContrast})()`), []);
      });
    }

    await test("a reader who asks for less motion gets none", async () => {
      await prefer("prefers-reduced-motion", "no-preference");
      assert.notEqual(await run("document.getAnimations().length"), 0);
      await prefer("prefers-reduced-motion", "reduce");
      assert.equal(await run("document.getAnimations().length"), 0);
    });

    await test("a window 320 pixels wide needs no sideways scroll", async () => {
      await send("Emulation.setDeviceMetricsOverride", { width: 320, height: 640, deviceScaleFactor: 1, mobile: false });
      assert.equal(await run("document.documentElement.scrollWidth"), 320);
      await send("Emulation.clearDeviceMetricsOverride");
    });

    await test("no handler threw in all of the above", () => assert.deepEqual([...new Set(thrown)], []));

    await test("a tree of files is one stop of Tab, and the keyboard moves in it and filters it", async () => {
      await goto(url);
      const at = () => run("document.activeElement.dataset.path ?? document.activeElement.type");
      const rows = () => run(`[...document.querySelectorAll("[data-of^=FileTree] [data-path]")].filter((row) => row.checkVisibility()).map((row) => row.dataset.path)`);
      assert.deepEqual(await rows(), ["docs", "src", "src/web", "src/web/app.ts", "src/main.rs", "README.md"]);
      await focus("[data-of^=FileTree] input");
      await press("Tab");
      assert.equal(await at(), "README.md", "Tab stops at the file that is open");
      const met = [];
      for (const key of ["ArrowDown", "Home", "ArrowUp", "ArrowRight", "ArrowRight", "ArrowLeft", "ArrowLeft", "ArrowDown", "ArrowRight", "ArrowRight", "End"]) {
        await press(key);
        met.push(await at());
      }
      assert.deepEqual(met, ["README.md", "docs", "docs", "docs", "docs/a.md", "docs", "docs", "src", "src/web", "src/web/app.ts", "README.md"]);
      await focus("[data-of^=FileTree] input");
      for (const key of "MD") await press(key);
      assert.deepEqual(await rows(), ["docs", "docs/a.md", "README.md"]);
      await press("Escape");
      assert.deepEqual(await rows(), ["docs", "src", "src/web", "src/web/app.ts", "src/main.rs", "README.md"]);
    });

    await test("without a script the menu, the dialog and the tabs work, and what needs one is not shown", async () => {
      await send("Emulation.setScriptExecutionDisabled", { value: true });
      await goto(url);
      assert.deepEqual([await shown("[data-copy]"), await shown("[data-cycle]")], [false, false]);
      await click("[aria-haspopup=menu]", false);
      assert.equal(await shown("#page-menu"), true);
      assert.deepEqual([await shown("#labels"), await shown("#labels-entry")], [true, false]);
      assert.deepEqual([await shown("#country"), await rowsIn("#country-list")], [false, ["Estonia", "Latvia", "Norway", "Åland"]]);
      await press("Escape");
      await click("[command=show-modal]", false);
      assert.equal(await query("#terms:modal"), true);
      await press("Escape");
      assert.deepEqual([await shown("#npm"), await shown("#bun")], [true, false]);
      await click("[role=tab][href='#bun']", false);
      assert.deepEqual([await shown("#npm"), await shown("#bun")], [false, true]);
    });
  });
} finally {
  server.close();
  server.closeAllConnections();
}
