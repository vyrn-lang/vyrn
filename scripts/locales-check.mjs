// Compares what std/i18n writes with what this Node's `Intl` writes, for each locale of
// std/locales:
//
//     node scripts/locales-check.mjs compiler/target/release/vyrn [locale ...]
//
// Each difference is printed. Node has the CLDR release of its own ICU (shown first), so
// an older Node differs where CLDR changed. The exit code is 1 if anything differs.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const vyrn = resolve(process.argv[2]);
const locales = join(dirname(fileURLToPath(import.meta.url)), "../std/locales");
const asked = process.argv.slice(3);
const all = readdirSync(locales)
  .flatMap((f) => Object.keys(JSON.parse(readFileSync(join(locales, f), "utf8"))))
  .filter((t) => t !== "und" && (asked.length ? asked.includes(t) : true))
  .filter((t) => Intl.NumberFormat.supportedLocalesOf(t).length);

const numbers = [0, 1, 2, 3, 5, 11, 21, 1.5, 0.256, 1234.5, -1234567.891];
const dates = ["2027-01-05 00:07:09", "2026-08-16 14:30:00", "2026-10-31 11:59:59"];
const number = (o) => [`{$x :${o.style ?? "number"}${o.text ?? ""}}`, (t, x) => new Intl.NumberFormat(t, { style: o.as, ...o.intl }).format(x), "number"];
const date = (text, intl) => [`{$x ${text}}`, (t, x) => new Intl.DateTimeFormat(t, { calendar: "gregory", timeZone: "UTC", ...intl }).format(new Date(x.replace(" ", "T") + "Z")), "date"];
const messages = {
  plain: number({}),
  sig: number({ text: " maximumSignificantDigits=3 signDisplay=exceptZero", intl: { maximumSignificantDigits: 3, signDisplay: "exceptZero" } }),
  percent: number({ style: "percent", as: "percent" }),
  ...Object.fromEntries(["USD", "EUR", "JPY", "UAH"].map((c) => [c.toLowerCase(), number({ style: "currency", text: ` currency=${c}`, as: "currency", intl: { currency: c } })])),
  narrow: number({ style: "currency", text: " currency=UAH currencyDisplay=narrowSymbol currencySign=accounting", as: "currency", intl: { currency: "UAH", currencyDisplay: "narrowSymbol", currencySign: "accounting" } }),
  code: number({ style: "currency", text: " currency=CHF currencyDisplay=code", as: "currency", intl: { currency: "CHF", currencyDisplay: "code" } }),
  long: date(":date length=long", { dateStyle: "long" }),
  full: date(":date fields=year-month-day-weekday length=long", { dateStyle: "full" }),
  medium: date(":date", { dateStyle: "medium" }),
  day: date(":date fields=month-day length=long", { month: "long", day: "numeric" }),
  time: date(":time", { timeStyle: "short" }),
  both: date(":datetime dateLength=long", { dateStyle: "long", timeStyle: "short" }),
};
const categories = ["zero", "one", "two", "few", "many"];
const match = (select) => `.input {$x :number${select}}\n.match $x\n${categories.map((c) => `${c} {{${c}}}`).join("\n")}\n* {{other}}`;
messages.plural = [match(""), (t, x) => new Intl.PluralRules(t).select(x), "number"];
messages.ordinal = [match(" select=ordinal"), (t, x) => new Intl.PluralRules(t, { type: "ordinal" }).select(x), "number"];
const lists = [["a"], ["a", "b"], ["a", "b", "c", "d"], ["a", "Irene"], ["a", "b", "hierba"]];
messages.list = ["{$x :list}", (t, x) => new Intl.ListFormat(t).format(x), "list"];

// V8 writes a plain space where CLDR has a narrow or a no-break one.
const spaces = (s) => s?.replace(/[\u00a0\u202f]/g, " ");
const typeName = (t) => t.split("-").map((p) => p[0].toUpperCase() + p.slice(1)).join("");
const values = { number: numbers, date: dates, list: lists };
const spelled = { number: (x) => (Number.isInteger(x) ? `${x}.0` : `${x}`), date: (x) => `at(${JSON.stringify(x)})`, list: (x) => JSON.stringify(x) };

console.log(`Node ${process.version}, CLDR ${process.versions.cldr}`);
let same = 0;
const differ = [];
for (let i = 0; i < all.length; i += 30) {
  const tags = all.slice(i, i + 30);
  const dir = mkdtempSync(join(tmpdir(), "locales-"));
  mkdirSync(join(dir, "locales"));
  const file = JSON.stringify(Object.fromEntries(Object.entries(messages).map(([k, m]) => [k, m[0]])));
  for (const t of tags) writeFileSync(join(dir, "locales", `${t}.json`), file);
  const prints = Object.entries(messages).flatMap(([k, m]) => values[m[2]].map((x) => `    print(t.${k}(${spelled[m[2]](x)}))`));
  writeFileSync(
    join(dir, "main.vyrn"),
    `import { i18n } from "std/i18n"
import * as t from i18n("./locales")
import { print } from "std/io"
import { DateTime, parseDateTime } from "std/time"
import { panic } from "std/assert"

fn at(s: String) -> DateTime {
    return parseDateTime(s) ?? panic(s)
}

fn show(l: t.Locale) {
    t.setLocale(l)
${prints.join("\n")}
}

fn main() -> Int64 {
${tags.map((t) => `    show(t.${typeName(t)})`).join("\n")}
    return 0
}
`,
  );
  // Every file names each category, so stderr holds a warning for those its language lacks.
  // A run that fails throws with it.
  const lines = execFileSync(vyrn, ["run", join(dir, "main.vyrn")], { encoding: "utf8", maxBuffer: 1 << 28, stdio: "pipe" }).split("\n");
  rmSync(dir, { recursive: true });
  let n = 0;
  for (const t of tags)
    for (const [k, m] of Object.entries(messages))
      for (const x of values[m[2]]) {
        const ours = lines[n++];
        const theirs = m[1](t, x);
        if (spaces(ours) === spaces(theirs)) same++;
        else differ.push([t, k, JSON.stringify(x), JSON.stringify(ours), JSON.stringify(theirs)].join("\t"));
      }
}
for (const d of differ) console.log(d);
console.log(`${same} the same, ${differ.length} different, in ${all.length} locales`);
process.exitCode = differ.length ? 1 : 0;
