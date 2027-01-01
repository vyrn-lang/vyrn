// The moving parts of the main page. Without this file the page shows its first states.
import { $, $$ } from "./dom.js";

// Calls `stop` at the reader's first touch of `root`.
function untilUsed(root, stop) {
  for (const kind of ["pointerdown", "keydown", "focusin"]) root.addEventListener(kind, stop, { once: true });
}

// Opens the tabs one after another, once.
function walk(root) {
  const tabs = $$('[role="tab"]', root);
  let at = 0;
  const timer = setInterval(() => {
    at += 1;
    if (!root.isConnected || at >= tabs.length) return clearInterval(timer);
    tabs[at].click();
  }, 2200);
  untilUsed(root, () => clearInterval(timer));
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

export function homeWidgets(root, onView) {
  for (const box of $$("[data-age]", root)) ageBox(box, onView);
  for (const stage of $$(".stage", root)) {
    onView(stage, (animate) => {
      if (!animate) return;
      stage.classList.add("seen");
      for (const tabs of $$('[data-walk="true"]', stage)) walk(tabs);
    });
  }
}
