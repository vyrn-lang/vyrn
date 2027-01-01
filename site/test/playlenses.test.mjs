// The lenses of the playground's editor in headless Chrome: each is right above its line in a long text, scrolled and
// edited too, a press says what it acts on, and the line under it is where a click there puts the caret.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mayLackChrome, withPage } from "../../scripts/chrome.mjs";
import { ASSETS, serveOut } from "./out.mjs";


const LOOK = `(async () => {
  await import("/${ASSETS}play-editor.js");
  const ed = document.createElement("code-editor");
  const ide = document.createElement("div");
  ide.className = "ide";
  ide.style.cssText = "position: fixed; inset: 0; z-index: 99; display: block";
  ide.append(ed);
  document.body.append(ide);
  ed.value = Array.from({ length: 900 }, (_, i) => "line " + i).join("\\n");
  const at = (n) => ed.value.indexOf("line " + n + "\\n");
  const lens = (n, title) => ({ at: at(n), title, why: title === "b" ? "more of b" : "", act: "test", name: title, to: at(n) + 2 });
  ed.show(ed.value, { lenses: [lens(3, "a"), lens(3, "b"), lens(4, "c"), lens(700, "d")] });
  const pressed = [];
  ed.addEventListener("lens", (e) => pressed.push([e.detail.name, e.detail.to - at(e.detail.name === "d" ? 700 : 3)]));
  const settle = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done, 50)));
  // The text of the line right under each lens.
  const under = async () => {
    await settle();
    return [...ed.querySelectorAll(".ed-lenses button")].map((b) => {
      const y = b.closest("div").getBoundingClientRect().bottom + 4;
      const line = [...ed.querySelectorAll(".ed-lines > div")].find((l) => l.getBoundingClientRect().bottom > y);
      const click = line.getBoundingClientRect().bottom - y;
      return b.textContent + " " + line.textContent + (click > 24 ? " is " + click + " below" : "");
    });
  };
  const top = await under();
  const tips = [...ed.querySelectorAll(".ed-lenses button")].map((b) => b.title);
  const told = [ed.lensOf(at(3) + 2), ed.lensOf(at(4) + 2) ?? "none"];
  ed.querySelector(".ed-lenses button").click();
  ed.edit([{ from: 0, to: 0, put: "one\\ntwo\\n" }]);
  const typed = await under();
  ed.select([{ anchor: at(700), head: at(700) }], true);
  ed.reveal(true);
  const far = await under();
  [...ed.querySelectorAll(".ed-lenses button")].at(-1).click();
  ed.without = new Set(["lens"]);
  await settle();
  const off = ed.querySelectorAll(".ed-lenses button, .tall").length;
  ide.remove();
  return { top, tips, told, typed, far, pressed, off };
})()`;

const skip = mayLackChrome();
if (skip) test("the lenses in Chrome", { skip });
else {
  const { server, root } = await serveOut();
  await withPage(async ({ goto, run }) => {
    await goto(`${root}play.html`);
    const seen = await run(LOOK);
    test("a lens is right above its line, moves with it, and says what a press acts on", () => {
      const near = ["a line 3", "b line 3", "c line 4"];
      assert.deepEqual(seen.top, near);
      assert.deepEqual([seen.tips, seen.told], [["", "more of b", ""], ["more of b", "none"]]);
      assert.deepEqual(seen.typed, near);
      assert.deepEqual(seen.far, ["d line 700"]);
      assert.deepEqual(seen.pressed, [["a", 2], ["d", 2]]);
      assert.equal(seen.off, 0);
    });
  });
  server.close();
}
