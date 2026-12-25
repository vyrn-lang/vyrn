#!/usr/bin/env python3
"""Rewrites each `enum` declaration as a union of declared records.

    type Tree<T> = enum { Leaf, Node(T, Tree<T>) }

becomes a record for each case and the union that joins them:

    type Leaf = {}
    type Node<T> = { value: T, rest: Tree<T> }
    type Tree<T> = Leaf | Node<T>

and each module that imports the enum and names a case imports the case too. A
case with one value names it `value`; the names of any other come from
enum-fields.tsv, a line for each case: its file, its name, and the field names.
A `let` that starts as a case gets its union written, because the case alone is a
type of its own.
A run changes only what is still an enum, so it can be repeated after a merge.

    scripts/enums-to-unions.py [--list] [FILE..]     default: every tracked .vyrn

`--list` prints a row for each case that enum-fields.tsv does not name yet.
Exits 1 when a file holds such a case, and leaves that file as it was.
"""
import os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIELDS = os.path.join(ROOT, "scripts", "enum-fields.tsv")
# The compiler reads these as enums until the form goes (`crate::sums`).
KEPT = {"std/option.vyrn", "std/result.vyrn", "compiler/vyrn-frontend/src/prelude.vyrn"}

TOKEN = re.compile(r"""//[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\[^']+|\\'|[^'\\])'|\w+|->|=>|\s+|.""", re.S)
DECL = re.compile(r"^([ \t]*)((?:export )?)type (\w+)((?:<[^=\n]*>)?) *= *enum\s*\{", re.M)


def tokens(text, at):
    """The tokens of `text` from `at`: words, strings, comments, blanks, marks."""
    while at < len(text):
        m = TOKEN.match(text, at)
        yield m.group(), at
        at = m.end()


def split(text, at, close):
    """The parts of `text` from `at` that commas part, up to the `close` that
    ends them, and the offset after it."""
    depth, parts, part = 0, [], ""
    for tok, i in tokens(text, at):
        if tok == close and depth == 0:
            return parts + [part], i + 1
        depth += (tok in "([{<") - (tok in ")]}>") if len(tok) == 1 else 0
        if tok == "," and depth == 0:
            parts.append(part)
            part = ""
        else:
            part += tok
    raise ValueError(f"no `{close}`")


def case(text):
    """A case's comments and annotations, name, and payload types."""
    m = re.match(r"((?:\s*(?://[^\n]*\n|@[\w.]+(?: *\{[^}]*\})?))*)\s*(\w+)\s*", text)
    if not m:
        raise ValueError(f"a case this script cannot read: {text.strip()!r}")
    head = [l.strip() for l in m[1].splitlines() if l.strip()]
    if not text.startswith("(", m.end()):
        return head, m[2], [], text[m.end():].strip()
    parts, end = split(text, m.end() + 1, ")")
    return head, m[2], [" ".join(p.split()) for p in parts if p.strip()], text[end:].strip()


def names_in(text):
    """The words of `text` outside its strings and comments, holes included."""
    out = set()
    for tok, _ in tokens(text, 0):
        if tok.startswith('"'):
            for hole in re.findall(r"\\\{((?:[^{}]|\{[^{}]*\})*)\}", tok):
                out |= names_in(hole)
        elif tok[:2] != "//" and tok[0] != "'":
            out |= set(re.findall(r"\w+", tok))
    return out


def convert(path, text, fields, missing):
    """`text` with its enums as unions, and each enum's cases."""
    out, last, made = "", 0, {}
    for m in DECL.finditer(text):
        indent, export, name, params = m.groups()
        parts, end = split(text, m.end(), "}")
        letters = re.findall(r"(\w+)", re.sub(r":[^,>]*", "", params))
        kinds = dict(zip(letters, [p.strip() for p in params[1:-1].split(",")]))
        lines, members, cases = [], [], []
        parts = [p for p in parts]
        tail = parts[-1].strip()
        for i, part in enumerate(parts):
            if not part.strip():
                continue
            # A comment after a case's comma stands at the head of the next part.
            m2 = re.match(r"[ \t]*(//[^\n]*)\n", part) if i else None
            if m2 and lines:
                lines[-1] += " " + m2[1]
                part = part[m2.end():]
                if not part.strip():
                    continue
            head, c, payload, rest = case(part)
            if rest and not rest.startswith("//"):
                raise ValueError(f"{path}: {c}: cannot read {rest!r}")
            names = ["value"] if len(payload) == 1 else fields.get((path, c), [])
            if len(names) != len(payload):
                missing.append(f"{path}\t{c}\t{', '.join(payload)}")
                names = ["value"] * len(payload)
            used = [p for p in letters if any(re.search(rf"\b{p}\b", t) for t in payload)]
            of = f"<{', '.join(kinds[p] for p in used)}>" if used else ""
            body = ", ".join(f"{export}{n}: {t}" for n, t in zip(names, payload))
            lines += [indent + h for h in head]
            lines.append(f"{indent}{export}type {c}{of} = {{ {body} }}" if body
                         else f"{indent}{export}type {c} = {{}}")
            if rest:
                lines[-1] += " " + rest
            members.append(c + (f"<{', '.join(used)}>" if used else ""))
            cases.append(c)
        # The enum's own comment stays above it: the cases go before that comment.
        start = m.start()
        while start:
            prev = text.rfind("\n", 0, start - 1) + 1
            if not re.match(r"[ \t]*(//|@)", text[prev:start]):
                break
            start = prev
        doc = text[start:m.start()]
        union = f"{indent}{export}type {name}{params} = "
        joined = " | ".join(members)
        if len(union + joined) > 100:
            joined = f"\n{indent}    | ".join(members)
        out += text[last:start] + "\n\n".join(lines) + "\n\n" + doc + union + joined
        last = end
        made[name] = cases
    return out + text[last:], made


def add_imports(path, text, exports, specs):
    """`text` with each case it names imported beside its union."""
    words = None

    def one(m):
        nonlocal words
        spec = m[3]
        home = specs(path, spec)
        if home not in exports:
            return m[0]
        have = [n.strip() for n in m[2].split(",") if n.strip()]
        plain = {re.sub(r"^type ", "", n).split(" as ")[0] for n in have}
        if words is None:
            words = names_in(re.sub(r"^import .*$", "", text, flags=re.M))
        for cases in exports[home].values():
            have += [c for c in cases if c in words and c not in plain]
        return f"{m[1]}{{ {', '.join(have)} }} from \"{spec}\""

    return re.sub(r'^(import )\{([^}]*)\} from "([^"]+)"', one, text, flags=re.M)


def annotate(text, unions):
    """`text` with the union written on each `let` that starts as a case."""
    def one(m):
        of = unions.get(m[2])
        return f"{m[1]}: {of} = {m[2]}" if of else m[0]

    return re.sub(r"(\blet (?:mut )?\w+) = (\w+)\b(?=\(|\s*\n)", one, text)


def spec_file(path, spec):
    if spec.startswith("std/"):
        return spec + ".vyrn"
    if spec.startswith("."):
        return os.path.normpath(os.path.join(os.path.dirname(path), spec)) + ".vyrn"
    return spec


def main():
    args = sys.argv[1:]
    listing = "--list" in args
    files = [a for a in args if a != "--list"] or subprocess.run(
        ["git", "-C", ROOT, "ls-files", "-z", "*.vyrn"],
        check=True, stdout=subprocess.PIPE, text=True).stdout.strip("\0").split("\0")
    fields = {}
    if os.path.exists(FIELDS):
        for line in open(FIELDS, encoding="utf-8"):
            if line.strip() and not line.startswith("#"):
                path, c, names = line.rstrip("\n").split("\t")
                fields[path, c] = names.split(", ")
    texts, exports, refused, count = {}, {}, [], 0
    unions = {}
    for f in files:
        texts[f] = old = open(os.path.join(ROOT, f), encoding="utf-8", newline="").read()
        if f in KEPT:
            continue
        missing = []
        try:
            new, made = convert(f, old, fields, missing)
        except ValueError as e:
            missing.append(str(e))
        refused += missing
        if missing or not made:
            continue
        texts[f], exports[f] = new, made
        count += len(made)
        unions[f] = {c: u for u, cs in made.items() for c in cs if not re.search(rf"\btype {u}<", new)}
        if not listing:
            open(os.path.join(ROOT, f), "w", encoding="utf-8", newline="").write(new)
    for f, old in texts.items():
        homes = [f] + [spec_file(f, s) for s in re.findall(r'^import .* from "([^"]+)"', old, re.M)]
        new = add_imports(f, old, exports, spec_file)
        for home in homes:
            new = annotate(new, unions.get(home, {}))
        if new != old and not listing:
            open(os.path.join(ROOT, f), "w", encoding="utf-8", newline="").write(new)
    print("\n".join(refused))
    print(f"{count} enums rewritten, {len(refused)} cases without field names", file=sys.stderr)
    sys.exit(bool(refused))


main()
