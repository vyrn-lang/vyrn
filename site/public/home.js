// The moving parts of the main page. Without this file the page shows its first states.
import { $, $$ } from "./dom.js";

// Calls `stop` at the reader's first touch of `root`.
function untilUsed(root, stop) {
  for (const kind of ["pointerdown", "keydown", "focusin"]) root.addEventListener(kind, stop, { once: true });
}

// Runs a program step by step: the line it stands at, the tag that moves along its lines,
// and what it printed so far. A step is an item of the list of notes.
function player(pane, onView) {
  const box = $(".player", pane);
  const steps = $$("li", box);
  const line = $(".at", pane);
  const tag = $(".tag", pane);
  const printed = $$(".out .ol", pane);
  const [go, next] = $$("button", box);
  let at = 0;
  let timer = 0;
  const show = (to) => {
    at = to;
    const now = steps[at];
    steps.forEach((s, i) => s.toggleAttribute("data-now", i === at));
    line.style.setProperty("--at", now.dataset.at);
    tag.classList.toggle("gone", !now.dataset.tag);
    // A tag that goes keeps its last words and place.
    if (now.dataset.tag) {
      tag.textContent = now.dataset.tag;
      tag.style.setProperty("--at", now.dataset.by);
      tag.style.setProperty("--col", now.dataset.col);
    }
    printed.forEach((p, i) => p.classList.toggle("later", i >= Number(now.dataset.printed)));
  };
  const stop = () => {
    clearInterval(timer);
    timer = 0;
    go.textContent = "Run";
  };
  const run = () => {
    show(0);
    go.textContent = "Stop";
    timer = setInterval(() => {
      if (!pane.isConnected || at + 1 >= steps.length) return stop();
      show(at + 1);
    }, 1700);
  };
  go.addEventListener("click", () => (timer ? stop() : run()));
  const to = (step) => {
    stop();
    show(step);
  };
  next.addEventListener("click", () => to((at + 1) % steps.length));
  steps.forEach((s, i) => s.addEventListener("click", () => to(i)));
  show(0);
  // A closed tab is not in view, so its program waits until it is opened.
  onView(box, (animate) => { if (animate) run(); });
}

// A mark in the code shows its reason under it. Until a reader points at one, each has a turn.
function tips(pane, onView) {
  const marks = $$(".glyph", pane);
  const reasons = $$(".tips p", pane);
  const show = (at) => {
    marks.forEach((m, i) => m.toggleAttribute("data-now", i === at));
    reasons.forEach((r, i) => r.toggleAttribute("data-now", i === at));
  };
  marks.forEach((m, i) => {
    for (const kind of ["pointerenter", "focus", "click"]) m.addEventListener(kind, () => show(i));
  });
  reasons.forEach((r, i) => r.addEventListener("click", () => show(i)));
  show(0);
  onView(pane, (animate) => {
    if (!animate) return;
    let at = 0;
    const timer = setInterval(() => {
      at += 1;
      if (!pane.isConnected || at >= marks.length) return clearInterval(timer);
      show(at);
    }, 1700);
    for (const kind of ["pointerover", "focusin"]) pane.addEventListener(kind, () => clearInterval(timer), { once: true });
  });
}

// The recorded refusal is for one number. Each number under the rule's gets the same
// refusal, and the others get none.
function ageBox(root, onView) {
  const input = $("input", root);
  const [rule, number] = $$(".code .n", root);
  const least = Number(rule.textContent);
  const out = $(".out", root);
  const verdict = $(".no", root);
  const refusal = out.textContent;
  const refused = verdict.textContent;
  const first = number.textContent;
  const show = () => {
    const bad = Number(input.value) < least;
    number.textContent = input.value;
    root.toggleAttribute("data-good", !bad);
    verdict.textContent = bad ? refused : "compiles";
    out.textContent = bad ? refusal.replace(` ${first} does`, ` ${input.value} does`) : "The rule is proved, and the program has no check.";
  };
  input.disabled = false;
  input.addEventListener("input", show);
  root.style.setProperty("--gate", least / Number(input.max));
  show();
  onView(root, (animate) => {
    if (!animate) return;
    let used = false;
    untilUsed(root, () => { used = true; });
    const [from, to, t0] = [Number(first), least * 1.5, performance.now() + 900];
    const step = (now) => {
      if (used || !root.isConnected) return;
      const t = Math.min(Math.max((now - t0) / 2400, 0), 1);
      const value = String(Math.round(from + (to - from) * t));
      if (value !== input.value) {
        input.value = value;
        show();
      }
      if (t < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  });
}

// What the program shows has one turn each, until a reader uses the list.
function turns(box, onView) {
  const names = $$('[name="claim"]', box);
  onView(box, (animate) => {
    if (!animate) return;
    let at = 0;
    const timer = setInterval(() => {
      if (!box.isConnected || at > names.length) return clearInterval(timer);
      names.forEach((n, i) => { n.checked = i === at; });
      at += 1;
    }, 2600);
    const stop = () => clearInterval(timer);
    untilUsed(box, stop);
    $(".claims", box).addEventListener("pointerover", stop, { once: true });
  });
}

// A click of a mouse on a name opens its group. A finger and the keyboard only choose it.
function opens(claim) {
  $("label", claim).addEventListener("click", (e) => {
    if (e.detail && matchMedia("(hover: hover)").matches) $("a", claim).click();
  });
}

export function homeWidgets(root, onView) {
  for (const box of $$(".ager", root)) ageBox(box.closest(".stage"), onView);
  for (const box of $$(".top", root)) turns(box, onView);
  for (const claim of $$(".claim", root)) opens(claim);
  for (const box of $$(".player", root)) player(box.closest('[role="tabpanel"]'), onView);
  for (const box of $$(".tips", root)) tips(box.closest('[role="tabpanel"]'), onView);
  for (const stage of $$(".stage", root)) {
    onView(stage, (animate) => { if (animate) stage.classList.add("seen"); });
  }
}
