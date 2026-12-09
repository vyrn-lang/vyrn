"""Writes the Unicode tables at the end of std/strings.vyrn.

Usage: python scripts/ucd.py <ucd-dir>
       python scripts/ucd.py --python

The script replaces std/strings.vyrn from the line that starts with MARKER to
the end of the file, and keeps every line before it.

<ucd-dir> holds UnicodeData.txt, PropList.txt and SpecialCasing.txt of one
Unicode version, as https://www.unicode.org/Public/<version>/ucd/ serves them.
With --python the script reads the UCD compiled into this Python instead:
str.upper and str.lower of a scalar give its simple mapping where they give one
scalar and its full mapping where they give more. Python exposes no
White_Space, so that mode takes WHITE_SPACE below. The script fetches nothing.

It writes White_Space as a predicate, and each case direction as two tables:
runs of the simple mapping (UnicodeData.txt fields 12 and 13) and the
unconditional full mappings of SpecialCasing.txt, which take precedence. Before
it writes, it replays the run lookup of std/strings over every scalar and exits
1 where the replay disagrees with its input.
"""

import sys
from pathlib import Path

TARGET = Path(__file__).resolve().parent.parent / "std" / "strings.vyrn"
MARKER = "// From here to the end of the file, scripts/ucd.py"

RUN = 18  # "SSSSS NN T +DDDDD\n": start, count, stride, signed delta, in hex
FULL = 24  # "SSSSS AAAAA BBBBB CCCCC\n": a scalar and its up to three images

# PropList.txt's White_Space, unchanged since Unicode 6.3; str.isspace differs
# from it, because it also takes U+001C..U+001F.
WHITE_SPACE = [(0x9, 0xD), (0x20, 0x20), (0x85, 0x85), (0xA0, 0xA0), (0x1680, 0x1680), (0x2000, 0x200A),
               (0x2028, 0x2029), (0x202F, 0x202F), (0x205F, 0x205F), (0x3000, 0x3000)]


def fields(path):
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            yield [f.strip() for f in line.split(";")]


def readFiles(ucd):
    upper, lower = {}, {}
    for f in fields(ucd / "UnicodeData.txt"):
        c = int(f[0], 16)
        if f[12]:
            upper[c] = int(f[12], 16)
        if f[13]:
            lower[c] = int(f[13], 16)
    space = []
    for f in fields(ucd / "PropList.txt"):
        if f[1] == "White_Space":
            lo, _, hi = f[0].partition("..")
            space.append((int(lo, 16), int(hi or lo, 16)))
    fullUpper, fullLower = {}, {}
    for f in fields(ucd / "SpecialCasing.txt"):
        # A fifth field is a condition: Final_Sigma or a language. std/strings
        # states Final_Sigma itself and applies no language's mapping.
        if len(f) > 4 and f[4]:
            continue
        c = int(f[0], 16)
        for img, simple, full in ((f[1], lower, fullLower), (f[3], upper, fullUpper)):
            cps = [int(h, 16) for h in img.split()]
            if len(cps) > 1:
                full[c] = cps
            elif cps != [simple.get(c, c)]:
                sys.exit(f"SpecialCasing.txt maps {c:04X} to one scalar other than its simple mapping")
    head = (ucd / "SpecialCasing.txt").read_text(encoding="utf-8").split("\n", 1)[0]
    version = head.lstrip("# ").removeprefix("SpecialCasing-").removesuffix(".txt")
    return f"{version}, read from its files", sorted(space), upper, lower, fullUpper, fullLower


def readPython():
    import unicodedata
    upper, lower, fullUpper, fullLower = {}, {}, {}, {}
    for c in range(0x110000):
        if 0xD800 <= c < 0xE000:
            continue
        for img, simple, full in ((chr(c).upper(), upper, fullUpper), (chr(c).lower(), lower, fullLower)):
            if len(img) > 1:
                full[c] = [ord(x) for x in img]
            elif img != chr(c):
                simple[c] = ord(img)
    version = f"{unicodedata.unidata_version}, as Python {sys.version.split()[0]}'s unicodedata compiles it"
    return version, WHITE_SPACE, upper, lower, fullUpper, fullLower


def runs(mapping):
    """Maximal runs of scalars at a fixed stride (1 or 2) that share a delta."""
    out = []
    for c in sorted(mapping):
        d = mapping[c] - c
        if out:
            s, n, st, dd = out[-1]
            if dd == d and n < 255:
                if n == 1 and c - s in (1, 2):
                    out[-1] = [s, 2, c - s, d]
                    continue
                if n > 1 and c == s + n * st:
                    out[-1][1] += 1
                    continue
        out.append([c, 1, 1, d])
    return out


def runRows(rs):
    return "".join(f"{s:05X} {n:02X} {st} {'-' if d < 0 else '+'}{abs(d):05X}\n" for s, n, st, d in rs)


def fullRows(full):
    return "".join(f"{c:05X} " + " ".join(f"{x:05X}" for x in (full[c] + [0, 0])[:3]) + "\n" for c in sorted(full))


def replay(rows, c):
    """The lookup std/strings' mapRun performs."""
    lo, hi = 0, len(rows) // RUN
    while lo < hi:
        mid = (lo + hi) // 2
        if int(rows[mid * RUN : mid * RUN + 5], 16) <= c:
            lo = mid + 1
        else:
            hi = mid
    if lo == 0:
        return c
    r = rows[(lo - 1) * RUN : lo * RUN]
    off = c - int(r[0:5], 16)
    st = int(r[9])
    if off % st != 0 or off // st >= int(r[6:8], 16):
        return c
    d = int(r[12:17], 16)
    return c - d if r[11] == "-" else c + d


def check(rows, simple, full):
    for c in range(0x110000):
        if 0xD800 <= c < 0xE000 or c in full:
            continue
        if replay(rows, c) != simple.get(c, c):
            sys.exit(f"the run table maps {c:04X} to {replay(rows, c):04X}, the input to {simple.get(c, c):04X}")


def spaceTest(space):
    terms = [f"c == {lo}" if lo == hi else f"(c >= {lo} && c <= {hi})" for lo, hi in space]
    return " ||\n    ".join(terms)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    if sys.argv[1] == "--python":
        version, space, upper, lower, fullUpper, fullLower = readPython()
    else:
        version, space, upper, lower, fullUpper, fullLower = readFiles(Path(sys.argv[1]))
    upRows, loRows = runRows(runs(upper)), runRows(runs(lower))
    check(upRows, upper, fullUpper)
    check(loRows, lower, fullLower)
    text = TARGET.read_text(encoding="utf-8")
    at = text.find("\n" + MARKER)
    if at < 0:
        sys.exit(f"{TARGET} has no line that starts with {MARKER!r}")
    TARGET.write_text(text[: at + 1] + TEMPLATE.format(
        version=version,
        space=spaceTest(space),
        runWidth=RUN,
        fullWidth=FULL,
        upRuns=upRows,
        loRuns=loRows,
        upFull=fullRows(fullUpper),
        loFull=fullRows(fullLower),
    ), encoding="utf-8", newline="\n")


TEMPLATE = '''// From here to the end of the file, scripts/ucd.py writes the Unicode
// tables the methods above read, from the Unicode Character Database
// {version}.
// Run the script; do not edit.
//
// White_Space is PropList.txt's. A case mapping is UnicodeData.txt's simple
// one, unless SpecialCasing.txt maps the scalar, with no condition, to more
// than one scalar. A table is a String literal, so it sits in the data
// segment and a lookup allocates nothing. Its records are fixed-width lines of
// upper-case hex, sorted by their first scalar. A run record, {runWidth} bytes,
// is SSSSS NN T +DDDDD: the run's first scalar, its length, its stride (1 or
// 2) and the delta its scalars move by. A full record, {fullWidth} bytes, is a
// scalar and the up to three scalars it maps to, padded with 00000.

/// Whether the scalar `c` has the White_Space property.
fn isWhiteSpace(c: Int64) -> Bool {{
    return {space}
}}

/// The simple uppercase mapping, as runs.
fn upperRuns() -> String {{
    return "{upRuns}"
}}

/// The simple lowercase mapping, as runs.
fn lowerRuns() -> String {{
    return "{loRuns}"
}}

/// The uppercase mappings to more than one scalar, as full records.
fn upperFull() -> String {{
    return "{upFull}"
}}

/// The lowercase mappings to more than one scalar, as full records.
fn lowerFull() -> String {{
    return "{loFull}"
}}
'''

if __name__ == "__main__":
    main()
