// The Tests and Proof panes: what `vyrn test` and `vyrn why` print, over the text in the editor.
import { proseHtml } from "./play-intel.js";

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

// A line of a pane that puts the caret on `line`.
function lineRow(cls, line, pick) {
  const row = el("button", "whyrow " + cls);
  row.type = "button";
  row.append(el("span", "at", line || ""));
  row.addEventListener("click", () => pick(line));
  return row;
}

// Each test with its state: undefined before it ran, null when it passed, else why it failed.
export function showTests(pane, tests, states, pick) {
  pane.textContent = "";
  if (!tests.length) {
    const none = el("p", "cap dim");
    none.innerHTML = proseHtml('This file has no `test "name" { ... }` block.');
    pane.append(none);
    return;
  }
  tests.forEach((t, k) => {
    const state = states[k];
    const row = lineRow(state === undefined ? "waiting" : state === null ? "good" : "bad", t.line, pick);
    row.append(el("span", "verb", state === undefined ? "not run" : state === null ? "ok" : "failed"), el("span", "what", t.name));
    if (state) row.append(el("span", "note", state));
    pane.append(row);
  });
  const failed = states.filter((s) => typeof s === "string").length;
  if (states.length) pane.append(el("p", "cap", `${states.filter((s) => s === null).length} passed, ${failed} failed`));
}

// The innermost tactic or arm that holds the 1-based (line, col): of those that hold it, the one that starts last.
export function goalAt(goals, line, col) {
  const before = (a, b) => a[0] < b[0] || (a[0] === b[0] && a[1] <= b[1]);
  const at = [line, col];
  return goals.filter((g) => before(g.from, at) && before(at, g.to)).reduce((best, g) => (best && !before(best.from, g.from) ? best : g), null);
}

function goalBox(title, goals) {
  const box = el("div", "goal");
  box.append(el("p", "eyebrow", title));
  for (const g of goals) {
    const pre = el("pre");
    for (const h of g.hyps) pre.append(el("span", "hyp", h + "\n"));
    pre.append(el("b", "", "\u22a2 "), document.createTextNode(g.target));
    box.append(pre);
  }
  return box;
}

// The goals at the caret of a file that proves theorems.
export function showGoals(box, why, line, col) {
  box.textContent = "";
  if (!why || !why.goals.length) return;
  const g = goalAt(why.goals, line, col);
  if (!g) {
    box.append(el("p", "cap dim", "Put the cursor on a step of a proof to see its goal."));
    return;
  }
  box.append(goalBox(g.case, g.before));
  if (g.after) box.append(g.after.length ? goalBox("after this step", g.after) : el("p", "cap", "This step closes the goal."));
}

// Each function's rows, a removed check with its proof under it.
export function showWhy(pane, why, pick) {
  pane.textContent = "";
  if (!why) return;
  if (!why.functions.length && !why.goals.length) {
    pane.append(el("p", "cap dim", "Nothing here copies, allocates or needs a check, or the file does not compile yet."));
    return;
  }
  for (const f of why.functions) {
    const head = lineRow("head", f.line, pick);
    head.append(el("span", "what", f.name));
    pane.append(head);
    for (const r of f.rows) {
      const row = lineRow(r.verb.replace(/ /g, "-"), r.line, pick);
      row.append(el("span", "verb", r.verb));
      row.insertAdjacentHTML("beforeend", `<span class="what">${proseHtml(r.text)}</span>`);
      pane.append(row);
      const proofs = r.verb === "check proved" ? why.proofs.filter(([line]) => line === r.line) : [];
      if (proofs.length) pane.append(el("pre", "proof", proofs.map(([, text]) => text).join("\n")));
    }
  }
}

// Brings the rows of `line` in the pane into view and marks them.
export function showRows(pane, line) {
  const rows = [...pane.querySelectorAll(".whyrow:not(.head)")];
  const here = rows.filter((row) => Number(row.firstChild.textContent) === line);
  for (const row of rows) row.classList.toggle("on", here.includes(row));
  here[0]?.scrollIntoView({ block: "start" });
}
