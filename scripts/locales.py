#!/usr/bin/env python3
"""Writes std/locales: what std/i18n reads of the Unicode CLDR, one file a locale.

Usage: python scripts/locales.py <cldr-dir>

<cldr-dir> holds four npm packages of one CLDR version, each unpacked in a folder
of its name: cldr-core, cldr-numbers-full, cldr-dates-full, cldr-misc-full. The
script fetches nothing.

A locale is written if CLDR covers its language at the modern level. Its file
holds what differs from the locale it falls back to, its `parent`, so `en-GB`
is a few lines. A generator reads the files of a program's locales at compile
time, and a program holds only the patterns and names its messages use.

Each date is the pattern of a semantic skeleton (UTS 35, part 4), matched here,
so no program matches one. `scripts/locales-check.mjs` compares what std/i18n
writes with Node's Intl.
"""

import json
import pathlib
import re
import sys
import unicodedata

OUT = pathlib.Path(__file__).resolve().parent.parent / "std" / "locales"

# The fields a date shows, by the name MessageFormat gives them, as the letters
# of a skeleton. `y`, `M` and `d` take the widths of the locale's own dates.
FIELDS = {
    "weekday": "E",
    "day-weekday": "dE",
    "month-day": "Md",
    "month-day-weekday": "MdE",
    "year-month-day": "yMd",
    "year-month-day-weekday": "yMdE",
}
LENGTHS = ["long", "medium", "short"]
PRECISIONS = {"hour": "", "minute": "m", "second": "ms"}
DAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]
ORDER = "GyYuUrQqMLlwWdDFgEecabBhHkKmsSAzZOvVXx"


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


class Cldr:
    def __init__(self, root):
        self.root = root
        supp = lambda name: load(root / "cldr-core" / "supplemental" / f"{name}.json")["supplemental"]
        self.version = supp("plurals")["version"]["_cldrVersion"]
        self.plurals = supp("plurals")["plurals-type-cardinal"]
        self.ordinals = supp("ordinals")["plurals-type-ordinal"]
        self.parents = supp("parentLocales")["parentLocales"]["parentLocale"]
        self.likely = supp("likelySubtags")["likelySubtags"]
        self.digits = {k: v["_digits"] for k, v in supp("numberingSystems")["numberingSystems"].items() if v["_type"] == "numeric"}
        self.fractions = supp("currencyData")["currencyData"]["fractions"]
        self.periods = supp("dayPeriods")["dayPeriodRuleSet"]
        self.aliases = supp("aliases")["metadata"]["alias"]["languageAlias"]
        levels = load(root / "cldr-core" / "coverageLevels.json")["effectiveCoverageLevels"]
        full = load(root / "cldr-core" / "availableLocales.json")["availableLocales"]["full"]
        self.tags = sorted(t for t in full if t != "und" and levels.get(t) == "modern")

    def part(self, package, tag, name):
        path = self.root / f"cldr-{package}-full" / "main" / tag / f"{name}.json"
        return load(path)["main"][tag]


def parent(cldr, tag):
    """The locale `tag` falls back to, or "" at the root."""
    if tag in cldr.parents:
        up = cldr.parents[tag]
        return "" if up == "und" else up
    return tag.rpartition("-")[0]


def runs(pattern):
    """A skeleton as its letters and how often each stands."""
    out = {}
    for c in pattern:
        out[c] = out.get(c, 0) + 1
    return out


def pieces(pattern):
    """A pattern as (letters, None) and (None, text) pieces."""
    out, i = [], 0
    while i < len(pattern):
        c = pattern[i]
        if c == "'":
            j, text = i + 1, ""
            if pattern[j : j + 1] == "'":
                out.append((None, "'"))
                i = j + 1
                continue
            while j < len(pattern):
                if pattern[j] == "'" and pattern[j + 1 : j + 2] == "'":
                    text += "'"
                    j += 2
                elif pattern[j] == "'":
                    break
                else:
                    text += pattern[j]
                    j += 1
            out.append((None, text))
            i = j + 1
        elif c.isascii() and c.isalpha():
            j = i
            while j < len(pattern) and pattern[j] == c:
                j += 1
            out.append((pattern[i:j], None))
            i = j
        else:
            out.append((None, c))
            i += 1
    return out


def spell(parts):
    """Pieces as a pattern, its text quoted where it holds a letter or a quote."""
    out, text = "", ""
    for letters, t in parts + [("", None)]:
        if letters is None:
            text += t
            continue
        if re.search("[A-Za-z']", text):
            text = "'" + text.replace("'", "''") + "'"
        out += text + letters
        text = ""
    return out


def numeric(letter, n):
    return letter not in "MLEecabBG" or (letter in "ML" and n <= 2)


def match(formats, want):
    """The pattern of the closest skeleton to `want`, its fields widened to it, as
    UTS 35 matches skeletons, or None when no skeleton has the same fields."""
    target = runs(want)
    best = None
    for skeleton, pattern in formats.items():
        if "-count-" in skeleton or "-alt-" in skeleton:
            continue
        have = runs(skeleton)
        if set(have) != set(target):
            continue
        away = 0
        for letter, n in target.items():
            away += abs(have[letter] - n) + (100 if numeric(letter, have[letter]) != numeric(letter, n) else 0)
        if best is None or away < best[0]:
            best = (away, have, pattern)
    if best is None:
        return None
    _, have, pattern = best
    # Nor does that day change its digits.
    named = target.get("M", 0) > 2
    out = []
    for letters, text in pieces(pattern):
        if letters is not None:
            c, n = letters[0], len(letters)
            field = {"L": "M", "c": "E", "e": "E"}.get(c, c)
            if named and field in "yd":
                out.append((letters, text))
                continue
            if have.get(field) != target.get(field) and numeric(field, have.get(field, 1)) == numeric(c, n):
                letters = c * (n if field == "E" and target[field] <= 3 else target[field])
        out.append((letters, text))
    return spell(out)


def dates(greg):
    """Every date pattern std/i18n can ask for, by its fields and length. The locale's
    own dates are those with a year."""
    available = dict(greg["dateTimeFormats"]["availableFormats"])
    for length in ["full", "short", "medium", "long"]:
        available[greg["dateSkeletons"][length]] = greg["dateFormats"][length]

    def own(pattern):
        # An era is the same for every date a program shows, so it is text.
        parts = [(None, greg["eras"]["eraAbbr"]["1"]) if (letters or "")[:1] == "G" else (letters, text) for letters, text in pieces(pattern)]
        return spell([("E" if letters in ("EE", "EEE") else letters, text) for letters, text in parts])

    out = {}
    for name, fields in FIELDS.items():
        for length in LENGTHS:
            widths = runs(greg["dateSkeletons"][length])
            widths["E"] = {"long": 4, "medium": 1, "short": 5 if fields == "E" else 1}[length]
            # Beside a month's name a day has the digits its pattern gives it.
            if widths["M"] > 2:
                widths["d"] = 1
            if name == "year-month-day":
                found = greg["dateFormats"][length]
            elif name == "year-month-day-weekday" and length == "long":
                found = greg["dateFormats"]["full"]
            else:
                found = match(available, "".join(f * widths[f] for f in fields))
            if found is None:
                raise SystemExit(f"no pattern for {name} {length}")
            out[f"{name} {length}"] = own(found)
    return out


def twelve(pattern):
    return any(letters and letters[0] in "hK" for letters, _ in pieces(pattern))


def times(greg):
    """The clock's patterns, by the smallest field and, for 12 hours, `12`. The locale's
    own short and medium times are those to the minute and to the second."""
    available = greg["dateTimeFormats"]["availableFormats"]
    out = {}
    for name, rest in PRECISIONS.items():
        out[name] = available["H" + rest]
        out[name + " 12"] = available["h" + rest]
    for name, length in [("minute", "short"), ("second", "medium")]:
        own = greg["timeFormats"][length]
        out[name + (" 12" if twelve(own) else "")] = own
    return out


def halves(greg, rules):
    """The name of the part of the day each of the 24 hours is in."""
    words = greg["dayPeriods"]["format"]["abbreviated"]
    out = []
    for hour in range(24):
        for name, span in rules.items():
            if "_from" in span and int(span["_from"][:2]) <= hour < int(span["_before"][:2]):
                out.append(words[name])
    return out


def names(greg, patterns, rules):
    """The month, weekday and half-day names `patterns` shows, by the letters that
    ask for them."""
    months, days, periods = greg["months"], greg["days"], greg["dayPeriods"]
    noon = periods["format"]["abbreviated"]
    table = {
        "MMM": months["format"]["abbreviated"],
        "MMMM": months["format"]["wide"],
        "MMMMM": months["format"]["narrow"],
        "LLL": months["stand-alone"]["abbreviated"],
        "LLLL": months["stand-alone"]["wide"],
        "E": days["format"]["abbreviated"],
        "EEEE": days["format"]["wide"],
        "EEEEE": days["format"]["narrow"],
        "ccc": days["stand-alone"]["abbreviated"],
        "cccc": days["stand-alone"]["wide"],
        "ccccc": days["stand-alone"]["narrow"],
        "a": {"am": noon["am"], "pm": noon["pm"]},
    }
    used = {letters for p in patterns for letters, _ in pieces(p) if letters}
    out = {}
    for letters in sorted(used):
        if letters in table:
            n = table[letters]
            keys = DAYS if "sun" in n else list(n) if "am" in n else [str(i) for i in range(1, 13)]
            out[letters] = [n[k] for k in keys]
        elif letters == "B":
            out[letters] = halves(greg, rules)
        elif letters == "cccccc":
            out[letters] = [days["stand-alone"]["short"][k] for k in DAYS]
        elif not re.fullmatch("y|yy|MM?|LL?|dd?|HH?|hh?|KK?|mm?|ss?", letters):
            raise SystemExit(f"std/i18n has no field {letters}")
    return out


def numbers(cldr, n):
    """How a locale writes a number, a percentage and a price."""
    system = n["defaultNumberingSystem"]
    sym = n[f"symbols-numberSystem-{system}"]
    money = n[f"currencyFormats-numberSystem-{system}"]
    return {
        "digits": "" if system == "latn" else cldr.digits[system],
        "decimal": sym["decimal"],
        "group": sym["group"],
        "currency decimal": sym.get("currencyDecimal", sym["decimal"]),
        "currency group": sym.get("currencyGroup", sym["group"]),
        "minus": sym["minusSign"],
        "plus": sym["plusSign"],
        "percent sign": sym["percentSign"],
        "grouped from": n["minimumGroupingDigits"],
        "plain": n[f"decimalFormats-numberSystem-{system}"]["standard"],
        "percent": n[f"percentFormats-numberSystem-{system}"]["standard"],
        "currency": money["standard"],
        "currency by letters": money.get("standard-alphaNextToNumber", money["standard"]),
        "accounting": money["accounting"],
        "accounting by letters": money.get("accounting-alphaNextToNumber", money["accounting"]),
    }


def nearest(table, tag):
    """The row of `tag`, or of the tag cut at its last `-`, and so on."""
    while tag and tag not in table:
        tag = tag.rpartition("-")[0]
    return table.get(tag, {})


def rules(table, tag):
    """The plural rules of `tag` but `other`, as CLDR states them, without samples."""
    out = {}
    for name, rule in nearest(table, tag).items():
        category = name.rpartition("-")[2]
        if category != "other":
            out[category] = rule.split("@")[0].strip()
    return out


def clock(greg):
    """`12` if the locale's own times have a 12-hour clock, else ``."""
    return "12" if twelve(greg["timeFormats"]["short"]) else ""


def locale(cldr, tag):
    """All std/i18n reads of `tag`."""
    greg = cldr.part("dates", tag, "ca-gregorian")["dates"]["calendars"]["gregorian"]
    n = cldr.part("numbers", tag, "numbers")["numbers"]
    money = cldr.part("numbers", tag, "currencies")["numbers"]["currencies"]
    lists = cldr.part("misc", tag, "listPatterns")["listPatterns"]["listPattern-type-standard"]
    date, time = dates(greg), times(greg)
    glue = greg["dateTimeFormats-atTime"]["standard"]
    return {
        "plural": rules(cldr.plurals, tag),
        "ordinal": rules(cldr.ordinals, tag),
        "list": {k: v for k, v in lists.items()},
        "number": numbers(cldr, n),
        "symbol": {c: v["symbol"] for c, v in money.items() if v.get("symbol", c) != c},
        "narrow": {c: v["symbol-alt-narrow"] for c, v in money.items() if v.get("symbol-alt-narrow", v.get("symbol", c)) != v.get("symbol", c)},
        "clock": {"hours": clock(greg)},
        "date": date,
        "time": time,
        "joined": {k: glue[k] for k in LENGTHS},
        "names": names(greg, [*date.values(), *time.values()], nearest(cldr.periods, tag)),
    }


def less(own, up):
    """What `own` holds that differs from `up`. A key only `up` holds is null."""
    out = {}
    for section, table in own.items():
        kept = {k: v for k, v in table.items() if up.get(section, {}).get(k) != v}
        for k in up.get(section, {}):
            if k not in table:
                kept[k] = None
        if kept:
            out[section] = kept
    return out


def climb(cldr, tag, full):
    """The nearest locale above `tag` that has data."""
    up = parent(cldr, tag) or "und"
    while up not in full:
        up = parent(cldr, up) or "und"
    return up


def parents(cldr, full, ups):
    """The tags whose data is not under the tag cut at its last `-`: a parent CLDR
    names, a language code's other spelling, and a region that writes its language
    in another script, such as `zh-TW`."""
    out = {t: up for t, up in ups.items() if up != (t.rpartition("-")[0] or "und")}
    for tag in cldr.tags:
        language, *rest = tag.split("-")
        if len(rest) == 2 and len(rest[0]) == 4:
            short = f"{language}-{rest[1]}"
            if cldr.likely.get(short, "").startswith(f"{language}-{rest[0]}-") or short not in full and short not in cldr.likely:
                likely = cldr.likely.get(short) or cldr.likely.get(language, "")
                if likely.split("-")[1:2] == [rest[0]] and likely.split("-")[1] != cldr.likely[language].split("-")[1]:
                    out[short] = tag
    for short, likely in cldr.likely.items():
        parts = short.split("-")
        if len(parts) == 2 and len(parts[1]) == 2 and parts[0] != "und" and short not in full and short not in out:
            language, script, _ = likely.split("-")
            if f"{language}-{script}" in full and script != cldr.likely[language].split("-")[1]:
                out[short] = f"{language}-{script}"
    for old, v in cldr.aliases.items():
        if re.fullmatch("[a-z]{2}", old) and v["_replacement"] in full and old not in full:
            out.setdefault(old, v["_replacement"])
    return dict(sorted(out.items()))


def signs(full):
    """The characters a currency's symbol starts or ends with that are signs, not
    letters: a number may stand beside one without a space."""
    out = set()
    for own in full.values():
        for symbol in [*own["symbol"].values(), *own["narrow"].values()]:
            out |= {c for c in (symbol[0], symbol[-1]) if unicodedata.category(c)[0] in "SZ"}
    return "".join(sorted(out))


def text(value):
    return json.dumps(value, ensure_ascii=False)


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    cldr = Cldr(pathlib.Path(sys.argv[1]))
    full = {t: locale(cldr, t) for t in ["und", *cldr.tags]}
    ups = {t: climb(cldr, t, full) for t in cldr.tags}
    files = {}
    for tag, own in full.items():
        kept = own if tag == "und" else less(own, full[ups[tag]])
        if kept:
            files.setdefault(tag.split("-")[0], {})[tag] = kept
    root = files["und"]["und"]
    root["fractions"] = {c: v["_digits"] for c, v in cldr.fractions.items() if c != "DEFAULT" and v["_digits"] != cldr.fractions["DEFAULT"]["_digits"]}
    root["signs"] = {"all": signs(full)}
    root["parents"] = parents(cldr, full, ups)
    OUT.mkdir(exist_ok=True)
    for old in OUT.glob("*.json"):
        old.unlink()
    for language, tags in files.items():
        lines = []
        for tag, sections in tags.items():
            rows = ",\n".join(f"    {text(k)}: {text(v)}" for k, v in sections.items())
            lines.append(f"  {text(tag)}: {{\n{rows}\n  }}")
        (OUT / f"{language}.json").write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf-8", newline="\n")
    total = sum(f.stat().st_size for f in OUT.glob("*.json"))
    print(f"CLDR {cldr.version}: {len(cldr.tags)} locales, {len(files)} files, {total} bytes")


if __name__ == "__main__":
    main()
