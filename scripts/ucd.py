"""Writes the case tables of std/strings.vyrn's caseOf.

Usage: python scripts/ucd.py <ucd-dir>
       python scripts/ucd.py --python

The script replaces the lines of std/strings.vyrn between the line that ends
with BEGIN and the line that ends with END, and keeps every other line.

<ucd-dir> holds UnicodeData.txt and SpecialCasing.txt of one Unicode version,
as https://www.unicode.org/Public/<version>/ucd/ serves them. With --python the
script reads the UCD compiled into this Python instead: str.upper and str.lower
of a scalar give its simple mapping where they give one scalar and its full
mapping where they give more. The script fetches nothing.

It writes each case direction as two tables: the unconditional full mappings
of SpecialCasing.txt, which take precedence, and runs of the simple mapping
(UnicodeData.txt fields 12 and 13). Before it writes, it replays the lookup of
caseOf over every scalar and exits 1 where the replay
disagrees with its input.
"""

import sys
from pathlib import Path

TARGET = Path(__file__).resolve().parent.parent / "std" / "strings.vyrn"
BEGIN = 'From here to "End of the case tables", scripts/ucd.py writes the tables.'
END = "End of the case tables."

# A record is four fields and a newline. A field is the scalar U+10000 plus its
# value, so each is four bytes of UTF-8 and a record is 17.
RECORD = 17
BIAS = 0x10000
# A run's delta field holds the delta plus DELTA, so it is never negative.
DELTA = 0x80000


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
    return f"{version}, read from its files", upper, lower, fullUpper, fullLower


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
    return version, upper, lower, fullUpper, fullLower


def runs(mapping):
    """Maximal runs of scalars at a fixed stride (1 or 2) that share a delta."""
    out = []
    for c in sorted(mapping):
        d = mapping[c] - c
        if out:
            s, n, st, dd = out[-1]
            if dd == d:
                if n == 1 and c - s in (1, 2):
                    out[-1] = [s, 2, c - s, d]
                    continue
                if n > 1 and c == s + n * st:
                    out[-1][1] += 1
                    continue
        out.append([c, 1, 1, d])
    return [(s, n, st, d + DELTA) for s, n, st, d in out]


def fulls(full):
    return [tuple([c] + (full[c] + [0, 0])[:3]) for c in sorted(full)]


def replay(full, rows, c):
    """The lookup std/strings' caseOf performs: a full record's images, or
    the scalar under the run that holds it."""
    for pass_, t in enumerate((full, rows)):
        lo, hi = 0, len(t)
        while lo < hi:
            mid = (lo + hi) // 2
            if t[mid][0] <= c:
                lo = mid + 1
            else:
                hi = mid
        if lo == 0:
            continue
        s, n, st, d = t[lo - 1]
        off = c - s
        if pass_ == 0 and off == 0:
            return [x for x in (n, st, d) if x]
        two = st == 2
        if pass_ == 1 and not (two and off % 2) and (off // 2 if two else off) < n:
            return [c + d - DELTA]
    return [c]


def check(full, rows, simple, fullIn):
    for c in range(0x110000):
        if 0xD800 <= c < 0xE000:
            continue
        want = fullIn.get(c, [simple.get(c, c)])
        if replay(full, rows, c) != want:
            sys.exit(f"the tables map {c:04X} to {replay(full, rows, c)}, the input to {want}")


def literal(records):
    return "".join("".join(f"\\u{{{v + BIAS:05X}}}" for v in r) + "\n" for r in records)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    if sys.argv[1] == "--python":
        version, upper, lower, fullUpper, fullLower = readPython()
    else:
        version, upper, lower, fullUpper, fullLower = readFiles(Path(sys.argv[1]))
    tables = []
    for simple, fullIn in ((upper, fullUpper), (lower, fullLower)):
        full, rows = fulls(fullIn), runs(simple)
        if max(v for r in full + rows for v in r) + BIAS > 0x10FFFF:
            sys.exit("a field passes U+10FFFF")
        check(full, rows, simple, fullIn)
        tables += [full, rows]
    lines = TARGET.read_text(encoding="utf-8").split("\n")
    try:
        a = next(i for i, x in enumerate(lines) if x.endswith(BEGIN))
        b = next(i for i, x in enumerate(lines) if x.endswith(END))
    except StopIteration:
        sys.exit(f"{TARGET} has no line that ends with {BEGIN!r} or {END!r}")
    names = ("upperFull", "upperRuns", "lowerFull", "lowerRuns")
    body = TEMPLATE.format(version=version, bias=BIAS, delta=DELTA).split("\n")
    body += [f'    let {n} = "{literal(t)}"' for n, t in zip(names, tables)]
    TARGET.write_text("\n".join(lines[: a + 1] + "\n".join(body).split("\n") + lines[b:]), encoding="utf-8", newline="\n")


TEMPLATE = '''    // The Unicode Character Database {version}.
    // Run the script; do not edit.
    //
    // A case mapping is UnicodeData.txt's simple one, unless SpecialCasing.txt
    // maps the scalar, with no condition, to more than one scalar. A table is a
    // String literal, so it sits in the data segment and a lookup allocates
    // nothing. A record is four fields and a newline, sorted by its first
    // field. A field is the scalar {bias} plus its value, so each is four bytes
    // of UTF-8. A full record is a scalar and the up to three scalars it maps
    // to, the unused ones 0. A run record is the run's first scalar, its
    // length, its stride (1 or 2) and the delta its scalars move by, plus
    // {delta}.'''

if __name__ == "__main__":
    main()
