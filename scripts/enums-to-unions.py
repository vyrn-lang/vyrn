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
A run changes only what is still an enum, so it can be repeated after a merge. It
leaves the files of enum-kept.tsv, and a proposition defined by its rules.

    scripts/enums-to-unions.py [--list] [FILE..]     default: every tracked .vyrn

`--list` prints a row for each case that enum-fields.tsv does not name yet.
Exits 1 when a file holds such a case, and leaves that file as it was.
"""
import os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIELDS = os.path.join(ROOT, "scripts", "enum-fields.tsv")
KEPT = {l.split("\t")[0] for l in open(os.path.join(ROOT, "scripts", "enum-kept.tsv"), encoding="utf-8")}

TOKEN = re.compile(r"""//[^\n]*|\"{3}(?:\\.|[^\\])*?\"{3}|"(?:\\.|[^"\\])*"|'(?:\\[^']+|\\'|[^'\\])'|\w+|->|=>|\s+|.""", re.S)
DECL = re.compile(r"(^[ \t]*|(?<=[ \t]))((?:export )?)type (\w+)((?:<[^=\n]*>)?) *= *enum\s*\{", re.M)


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


def names_quoted(text):
    """The words of the Vyrn a generator quotes in `text`, comments left out."""
    out, last = set(), ""
    for tok, _ in tokens(text, 0):
        if last == "vyrn" and tok.startswith('"'):
            out |= set(re.findall(r"\w+", re.sub(r"//[^\n]*", "", tok)))
        last = tok
    return out


def convert(path, text, fields, missing):
    """`text` with its enums as unions, and by enum its cases, the words of
    their payloads, and whether it is the file's own: an indented one stands in
    a generator's quote."""
    out, last, made = "", 0, {}
    for m in DECL.finditer(text):
        indent, export, name, params = m.groups()
        # A declaration may follow another on its line; then so do its cases.
        before = text[text.rfind("\n", 0, m.start()) + 1:m.start()]
        inline = bool(before.strip())
        if inline and "//" in before or before.count('"') % 2:
            continue
        parts, end = split(text, m.end(), "}")
        letters = re.findall(r"(\w+)", re.sub(r":[^,>]*", "", params))
        kinds = dict(zip(letters, [p.strip() for p in params[1:-1].split(",")]))
        lines, members, cases, reads = [], [], [], set()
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
            # A case's own comment and annotations stay on the lines above it.
            lines.append("".join(f"{indent}{h}\n" for h in head)
                         + f"{indent}{export}type {c}{of} = " + (f"{{ {body} }}" if body else "{}"))
            if rest:
                lines[-1] += " " + rest
            members.append(c + (f"<{', '.join(used)}>" if used else ""))
            cases.append(c)
            reads |= names_in(" ".join(payload))
        # The enum's own comment stays above it: the cases go before that comment.
        start = m.start()
        while start and not inline:
            prev = text.rfind("\n", 0, start - 1) + 1
            if not re.match(r"[ \t]*(//|@)", text[prev:start]):
                break
            start = prev
        doc = text[start:m.start()]
        union = f"{indent}{export}type {name}{params} = "
        joined = " | ".join(members)
        if len(union + joined) > 100 and not inline:
            joined = f"\n{indent}    | ".join(members)
        gap = " " if inline else "\n\n"
        out += text[last:start] + gap.join(lines) + gap + doc + union + joined
        last = end
        made[name] = cases, reads, not indent
    return out + text[last:], made


def add_imports(path, text, exports, specs):
    """`text` with each case it names imported beside its union, and `ns.Case`
    for each `ns.Union.Case` of a module it imports as `ns`. An import that
    does not start its line stands in a generator's quote: it takes a case
    where it names the union, or one whose payload holds it, and a quote of the
    file names the case."""
    body = re.sub(r'^[ \t]*import [^"\n]*"[^"\n]*"', "", text, flags=re.M)
    words, quoted = names_in(body), names_quoted(body)
    # A function of the file's own with a case's name is the one a call reaches.
    words -= set(re.findall(r"^\s*(?:export )?(?:gen )?fn (\w+)", text, re.M))

    def one(m):
        home = exports.get(specs(path, m[5]))
        if home is None:
            return m[0]
        have = [n.strip() for n in m[3].split(",") if n.strip()]
        plain = {re.sub(r"^type ", "", n).split(" as ")[0] for n in have}
        held = set(home) if not m[1] else plain & set(home)
        while more := {u for h in held for u in home[h][1] if u in home} - held:
            held |= more
        for union, (cases, _) in home.items():
            if union in held:
                have += [c for c in cases if c in (quoted if m[1] else words) and c not in plain]
        return f"{m[1]}{m[2]}{{ {', '.join(have)} }} from {m[4]}{m[5]}{m[4]}"

    new = re.sub(r'^([ \t]+|(?!//)[^\n]*\bvyrn"|)(import )\{([^}\\]*)\} from (\\?")([^"\\]+)\4', one, text, flags=re.M)
    for ns, spec in re.findall(r'^import \* as (\w+) from "([^"]+)"', text, re.M):
        for union, (cases, _) in exports.get(specs(path, spec), {}).items():
            new = re.sub(rf"\b{ns}\.{union}\.({'|'.join(cases)})\b", rf"{ns}.\1", new)
    return new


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
        count += len(made)
        texts[f], exports[f] = new, {u: (cs, reads) for u, (cs, reads, own) in made.items() if own}
        unions[f] = {c: u for u, (cs, *_) in made.items() for c in cs if not re.search(rf"\btype {u}<", new)}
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
