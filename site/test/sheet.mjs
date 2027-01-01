// The stylesheet sources joined in name order, as `stylesheet()` in
// `site/export.vyrn` joins them.
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const dir = fileURLToPath(new URL("../public/css/", import.meta.url));

// What every page reads, and what only the playground and the main page do.
export const site = readdirSync(dir).sort().map((name) => readFileSync(dir + name, "utf8")).join("");
export const play = readFileSync(dir + "../play.css", "utf8");
export const home = readFileSync(dir + "../home.css", "utf8");
export const sheet = site + play + home;
