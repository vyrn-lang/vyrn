// Compiles the two components for rendering on a server, as Vue's bundler
// plugins do. Run it once after `npm ci` in this directory.
import { readFileSync, writeFileSync } from "node:fs";
import { compileScript, parse } from "vue/compiler-sfc";

for (const name of ["ItemRow", "ItemTable"]) {
  const file = new URL(`${name}.vue`, import.meta.url);
  const { descriptor, errors } = parse(readFileSync(file, "utf8"), { filename: `${name}.vue` });
  if (errors.length) throw errors[0];
  const { content } = compileScript(descriptor, {
    id: name,
    isProd: true,
    inlineTemplate: true,
    templateOptions: { ssr: true, ssrCssVars: [] },
  });
  writeFileSync(new URL(`${name}.mjs`, import.meta.url), content.replaceAll('.vue"', '.mjs"'));
}
