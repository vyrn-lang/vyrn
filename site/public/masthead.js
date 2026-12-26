import { $, $$ } from "./dom.js";

// Whether the masthead link to `href` speaks for the page at `path`. `owns` holds the
// paths it speaks for, its own first; what stands before that in `href` is the mount point.
export function navOwns(href, path, owns) {
  const stem = href.replace(/\.html$/, "");
  const root = stem.slice(0, stem.length - owns[0].length);
  return owns.some((area) => path === `${root}${area}.html` || path.startsWith(`${root}${area}/`));
}

export function anchorShell() {
  for (const a of $$(".masthead a[href], .foot a[href]")) {
    if (!a.getAttribute("href").startsWith("#")) a.setAttribute("href", a.href);
  }
}

export function markNav() {
  const path = location.pathname;
  for (const link of $$(".masthead .nav a")) {
    const href = new URL(link.getAttribute("href"), location.href).pathname;
    if (navOwns(href, path, link.dataset.owns.split(" "))) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
}

export function markEditorChrome() {
  const editor = Boolean($(".page.play.ide"));
  const root = document.documentElement;
  try {
    sessionStorage.setItem("vyrn.mast", editor ? "compact" : "full");
  } catch (err) {}
  const settle = () => root.classList.toggle("idecompact", editor);
  if (document.visibilityState === "hidden") settle();
  // Two frames: the class lands after the first paint, so the masthead animates into it.
  else requestAnimationFrame(() => requestAnimationFrame(settle));
}
