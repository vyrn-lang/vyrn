import { $$, missing } from "./dom.js";
import { announce, copyPageButtons } from "./copy.js";
import { closeLanes, lanesWidget } from "./lanes.js";
import { moduleSearch } from "./search.js";
import { bindFind } from "./find.js";
import { graphWidget } from "./graph.js";
import { demoWidget } from "./demo.js";
import { armHeroEditor } from "./hero.js";
import { anchorShell, markEditorChrome, markNav } from "./masthead.js";

window.__vyrnNavConfig = { staticData: true };

function onView(root, cb) {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
    cb(false);
    return;
  }
  const io = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (e.intersectionRatio >= 0.5 || e.intersectionRect.height >= innerHeight / 2) {
          io.disconnect();
          cb(true);
          return;
        }
      }
    },
    { threshold: [0.1, 0.3, 0.5, 0.75] }
  );
  io.observe(root);
}

function entrance() {
  for (const group of $$(".specs")) {
    onView(group, (animate) => {
      if (!animate) return;
      group.classList.add("staged");
      requestAnimationFrame(() => {
        group.classList.remove("staged");
        group.classList.add("entered");
      });
    });
  }
}

function guessOs(root) {
  const ua = navigator.userAgentData?.platform || navigator.platform || navigator.userAgent || "";
  const radio = root.querySelector(`input[data-os="${/win/i.test(ua) ? "windows" : "unix"}"]`);
  if (radio) radio.checked = true;
}

function boot() {
  markEditorChrome();
  copyPageButtons();
  entrance();
  for (const el of $$(".page.home")) import("./home.js").then((m) => m.homeWidgets(el, onView), missing);
  anchorShell();
  markNav();
  for (const el of $$('[data-widget="demo"]')) demoWidget(el);
  for (const el of $$(".lanebox")) lanesWidget(el);
  for (const el of $$(".picker")) guessOs(el);
  moduleSearch();
  const playgrounds = $$('[data-widget="play"]');
  if (playgrounds.length) {
    import("./play.js").then((m) => playgrounds.forEach((el) => m.mountPlay(el)), (err) => {
      console.error("the playground did not load", err);
      missing();
    });
  }
  for (const el of $$('[data-widget="playhero"]')) armHeroEditor(el);
  for (const el of $$("svg.graph")) graphWidget(el);
}

addEventListener("keydown", (e) => {
  if (e.key === "Escape") closeLanes();
});

boot();
bindFind();

document.addEventListener("vyrn:nav-end", () => {
  boot();
  const main = document.getElementById("main");
  if (main) main.focus({ preventScroll: true });
  announce(document.title);
});

// A failed load leaves hard navigation, which works. A second call loads nothing more.
const loadNavigator = () => import("./vyrn-nav.js").catch(() => {});
// The browser takes Back between entries of the navigator for a move within this page, so
// after a reload the address would change and the page would not.
if (history.state?.vyrnEntry) loadNavigator();
for (const kind of ["pointerover", "touchstart", "focusin"]) {
  document.addEventListener(kind, (e) => {
    if (e.target.closest?.("a[href]")) loadNavigator();
  }, { passive: true });
}
