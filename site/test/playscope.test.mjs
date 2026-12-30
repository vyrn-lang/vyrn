import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { play } from "./sheet.mjs";

const out = fileURLToPath(new URL("../../out/", import.meta.url));
const editor = readFileSync(new URL("../public/css/10-play.css", import.meta.url), "utf8").split("/* The editor of play-editor.js.")[1];

// The classes and attributes of every page but the playground. A visit to the playground leaves its sheet in the page.
const used = new Set();
for (const name of readdirSync(out, { recursive: true })) {
  if (!name.endsWith(".html") || ["play.html", "cards.html"].includes(name)) continue;
  for (const [, tag, attributes] of readFileSync(out + name, "utf8").matchAll(/<([a-z][\w-]*)((?:\s+[\w:-]+(?:="[^"]*")?)*)\s*\/?>/g)) {
    used.add(tag);
    for (const [, key, value = ""] of attributes.matchAll(/([\w:-]+)(?:="([^"]*)")?/g)) {
      used.add(`[${key}]`);
      if (key === "class") for (const c of value.split(/\s+/)) used.add("." + c);
    }
  }
}

function selectorsOf(css) {
  const bare = css.replace(/^[^]*?\*\//, "").replace(/\/\*[^]*?\*\//g, "").replace(/"[^"]*"|'[^']*'/g, '""').replace(/@keyframes[^{]*\{(?:[^{}]*\{[^{}]*\})*[^{}]*\}/g, "");
  return [...bare.matchAll(/([^{};]+)\{/g)].map(([, s]) => s.trim()).filter((s) => !s.startsWith("@"));
}

test("no rule of the editor or of the playground reaches another page", () => {
  assert.ok(used.size > 100, `${used.size} names in the export`);
  const reach = [];
  for (const list of [...selectorsOf(editor), ...selectorsOf("/**/" + play)]) {
    for (const one of list.split(/,(?![^(]*\))/)) {
      // A program in the docs is a `.play`, so its rules are meant for them.
      if (/^(\.play\b|\.plate\.block\.play|(#root|body):has\(\.page\.play)/.test(one.trim())) continue;
      const names = (text) => (text.match(/\.[\w-]+|\[[\w-]+/g) ?? []).map((n) => used.has(n[0] === "[" ? n + "]" : n));
      const own = names(one.replace(/:[\w-]+\([^)]*\)/g, ""));
      // `:is(a, b)` needs one of its names.
      const any = [...one.matchAll(/:is\(([^)]*)\)/g)].map(([, inside]) => names(inside));
      const outside = /code-editor/.test(one) || own.includes(false) || any.some((list) => list.length && !list.includes(true));
      if (!outside) reach.push(one.trim());
    }
  }
  assert.deepEqual(reach, []);
});
