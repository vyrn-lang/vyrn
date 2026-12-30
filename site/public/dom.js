export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

// The address of the site's root. This file is in `assets/<version>/`, or at the root where nothing is exported.
export const ROOT = new URL(import.meta.url.replace(/(assets\/[^/]+\/)?[^/]*$/, ""));

// A part of the page did not load. `site/boot.js` finds out if the page is of an older version of the site.
export const missing = () => dispatchEvent(new Event("vyrn:missing"));

export function pinWidth(btn) {
  btn.style.minWidth = Math.ceil(btn.getBoundingClientRect().width) + "px";
}
