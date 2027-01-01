"""Writes the time zone table of std/time/zone.vyrn.

Usage: python scripts/zones.py <zoneinfo-dir>

The script replaces the lines of std/time/zone.vyrn between the line that ends with
BEGIN and the line that ends with END, and keeps every other line.

<zoneinfo-dir> is what zic writes from one release of the IANA Time Zone
Database, with the release's tzdata.zi beside the zone files:
/usr/share/zoneinfo on most Unix systems. The script fetches nothing.

A zone file gives the kinds of time a zone kept, the instants it changed from
one to the next, and a rule for the years after the last of them. The script
drops the changes the rule gives itself. Before it writes, it reads its own
lines back and exits 1 where they and Python's zoneinfo disagree beside a
change or in a year the rule gives.
"""

import datetime
import re
import struct
import sys
import zoneinfo
from pathlib import Path

TARGET = Path(__file__).resolve().parent.parent / "std" / "zone.vyrn"
BEGIN = 'From here to "End of the zone table", scripts/zones.py writes the table.'
END = "End of the zone table."

DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"
# No zone changes before this instant, which a line's first change counts from.
BASE = -5_000_000_000
QUARTER = 900
DAY = 86400


def base36(n):
    out = ""
    while n:
        n, d = divmod(n, 36)
        out = DIGITS[d] + out
    return out


def readZone(path):
    """The kind before the first change, the changes, and the rule's text."""
    b = path.read_bytes()

    def counts(o):
        return struct.unpack(">6I", b[o + 20 : o + 44])

    isut, isstd, leap, times, types, chars = counts(0)
    o = 44 + times * 5 + types * 6 + chars + leap * 8 + isstd + isut
    isut, isstd, leap, times, types, chars = counts(o)
    o += 44
    at = struct.unpack(f">{times}q", b[o : o + 8 * times])
    o += 8 * times
    index = b[o : o + times]
    o += times
    raw = [struct.unpack(">iBB", b[o + 6 * i : o + 6 * i + 6]) for i in range(types)]
    o += 6 * types
    names = b[o : o + chars]
    o += chars + 12 * leap + isstd + isut
    kinds = [(names[n : names.index(0, n)].decode(), off, dst) for off, dst, n in raw]
    first, changes = kinds[0], []
    for t, i in zip(at, index):
        # zic marks the start of time by a change before any clock.
        if t < BASE:
            first = kinds[i]
        else:
            changes.append((t, kinds[i]))
    return first, changes, b[o:].decode().strip()


NAME = r"(<[^>]+>|[A-Za-z]+)"
TIME = r"(-?\d+(?::\d+){0,2})"
RULE = re.compile(
    rf"{NAME}{TIME}(?:{NAME}{TIME}?,M(\d+)\.(\d)\.(\d)(?:/{TIME})?,M(\d+)\.(\d)\.(\d)(?:/{TIME})?)?$"
)


def seconds(t):
    sign = -1 if t.startswith("-") else 1
    parts = [int(p) for p in t.lstrip("-").split(":")] + [0, 0]
    return sign * (parts[0] * 3600 + parts[1] * 60 + parts[2])


def readRule(text):
    """The kind a rule keeps, or its two kinds and when each year starts them."""
    m = RULE.match(text)
    if not m:
        sys.exit(f"a rule this script cannot read: {text}")
    std = (m[1].strip("<>"), -seconds(m[2]), 0)
    if not m[3]:
        return std, None, None
    dst = (m[3].strip("<>"), -seconds(m[4]) if m[4] else std[1] + 3600, 1)
    on = (int(m[5]), int(m[6]), int(m[7]), seconds(m[8] or "2"))
    off = (int(m[9]), int(m[10]), int(m[11]), seconds(m[12] or "2"))
    return std, dst, (on, off)


def daysFromEpoch(year, month, day):
    return (datetime.date(year, month, day) - datetime.date(1970, 1, 1)).days


def fires(year, when, offset):
    """The instant of the `week`th `weekday` of `month`, 5 the last one."""
    month, week, weekday, clock = when
    first = daysFromEpoch(year, month, 1)
    day = first + (weekday - (first + 4)) % 7 + 7 * (week - 1)
    after = daysFromEpoch(year + month // 12, month % 12 + 1, 1)
    while day >= after:
        day -= 7
    return day * DAY + clock - offset


def ruleChanges(rule, year):
    std, dst, when = rule
    return [(fires(year, when[0], std[1]), dst), (fires(year, when[1], dst[1]), std)]


def nextChange(rule, t):
    """The first change `rule` gives after the instant `t`."""
    year = 1970 + t // 31556952
    given = [c for y in (year - 1, year, year + 1, year + 2) for c in ruleChanges(rule, y)]
    return min((c for c in given if c[0] > t), key=lambda c: c[0])


def trimmed(changes, rule):
    """`changes` without the last ones that `rule` gives after those before."""
    n = len(changes)
    while rule[2] and n > 1 and nextChange(rule, changes[n - 2][0]) == changes[n - 1]:
        n -= 1
    return changes[:n]


def line(names, first, changes, rule):
    kinds = [first]
    for k in [k for _, k in changes] + [k for k in rule[:2] if k]:
        if k not in kinds:
            kinds.append(k)

    def letter(k):
        return chr(ord("A") + kinds.index(k))

    out, last = letter(first), BASE
    for t, k in changes:
        quarters, rest = divmod(t - last, QUARTER)
        out += letter(k) + base36(quarters) + ("." + base36(rest) if rest else "")
        last = t
    shown = ",".join(f"{n}:{off}:{dst}" for n, off, dst in kinds)
    tail = "-"
    if rule[2]:
        on, off = (".".join(map(str, w)) for w in rule[2])
        tail = f"{letter(rule[0])}{letter(rule[1])},{on},{off}"
    return f"{','.join(names)} {shown} {tail} {out}"


def readBack(text):
    """`line`'s inverse, as std/time/zone reads it: a lookup of an instant."""
    names, shown, tail, moves = text.split(" ")
    kinds = []
    for k in shown.split(","):
        n, off, dst = k.split(":")
        kinds.append((n, int(off), int(dst)))
    first = kinds[ord(moves[0]) - ord("A")]
    changes, last = [], BASE
    for letter, quarters, rest in re.findall(r"([A-Z])([0-9a-z]+)(?:\.([0-9a-z]+))?", moves[1:]):
        last += int(quarters, 36) * QUARTER + int(rest or "0", 36)
        changes.append((last, kinds[ord(letter) - ord("A")]))
    rule = None
    if tail != "-":
        pair, on, off = tail.split(",")
        std, dst = (kinds[ord(c) - ord("A")] for c in pair)
        rule = std, dst, [tuple(map(int, w.split("."))) for w in (on, off)]

    def at(t):
        if rule and (not changes or t >= changes[-1][0]):
            year = datetime.datetime.fromtimestamp(t, datetime.timezone.utc).year
            given = [c for y in (year - 1, year, year + 1) for c in ruleChanges(rule, y)]
            before = [c for c in sorted(given, key=lambda c: c[0]) if c[0] <= t]
            fired = before[-1]
            if not changes or fired[0] > changes[-1][0]:
                return fired[1]
        before = [k for s, k in changes if s <= t]
        return before[-1] if before else first

    return at


def disagreement(name, text, changes, rule, source):
    with open(source, "rb") as f:
        zone = zoneinfo.ZoneInfo.from_file(f, name)
    at = readBack(text)
    tries = [t + d for t, _ in changes for d in (-1, 0)]
    if rule[2]:
        for year in (2026, 2027, 2028, 2038, 2100, 2399):
            tries += [t + d for t, _ in ruleChanges(rule, year) for d in (-1, 0)]
    tries += [4_000_000_000, 10_000_000_000]
    for t in tries:
        want = datetime.datetime.fromtimestamp(t, zone)
        got = at(t)
        if (got[0], got[1]) != (want.tzname(), want.utcoffset().total_seconds()):
            return f"{name} at {t}: {got}, not {want.tzname()} {want.utcoffset()}"
    return None


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = Path(sys.argv[1])
    release, names = None, []
    for row in (root / "tzdata.zi").read_text().splitlines():
        words = row.split()
        if row.startswith("# version "):
            release = words[2]
        elif words and words[0] in "ZL":
            names.append(words[1 if words[0] == "Z" else 2])
    zones = {}
    for name in sorted(names):
        first, changes, rule = readZone(root / name)
        zones.setdefault((first, tuple(changes), rule), []).append(name)
    lines = []
    for (first, changes, text), same in zones.items():
        rule = readRule(text)
        row = line(same, first, trimmed(list(changes), rule), rule)
        wrong = disagreement(same[0], row, changes, rule, root / same[0])
        if wrong:
            sys.exit(wrong)
        lines.append(row)
    kept = TARGET.read_text(encoding="utf-8").splitlines()
    begin = next(i for i, l in enumerate(kept) if l.endswith(BEGIN))
    end = next(i for i, l in enumerate(kept) if l.endswith(END))
    table = [
        f"// The IANA Time Zone Database, release {release}, which is in the public domain.",
        "// Run the script; do not edit.",
        "//",
        "// A line is a zone: its names, its kinds of time (abbreviation, seconds",
        "// ahead of UTC, 1 for daylight time), its yearly rule or `-`, and the kind",
        "// it starts in with each change after it. A kind is a letter, A the first.",
        "// A change is its kind and the time since the change before it in base 36:",
        "// quarter hours, then a dot and the seconds left over where there are any.",
        "// The first counts from -5000000000 seconds. A rule names the standard and",
        "// the daylight kind, then the month, week, weekday and second at which each",
        "// year starts daylight and standard time.",
        "fn zoneTable() -> String {",
        '    return "' + "\n".join(lines) + '"',
        "}",
    ]
    TARGET.write_text("\n".join(kept[: begin + 1] + table + kept[end:]) + "\n", encoding="utf-8")
    print(f"{release}: {len(names)} names, {len(lines)} zones, {sum(map(len, lines))} bytes")


main()
