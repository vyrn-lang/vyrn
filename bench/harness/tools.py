#!/usr/bin/env python3
"""Times what a developer waits for: a build, a check, the editor, the formatter, a test.

    python tools.py                     # every task, 20 rounds, writes ../timings/<date>.json
    python tools.py --rounds 2 --out /tmp/tools.json
    python tools.py --only check,editor

The programs are the ones `run.py` builds in C, Rust and Vyrn from one task each. Before each
measurement a number in the program changes, as an edit would change it, so no tool can answer
from what it stored for the same text. The contestants take turns, one measurement each, so a
slow minute of the machine falls on all of them. A time is the sum over the programs, and the
record keeps the median and the slowest round.

Tasks:

* **release**: each program with optimizations: `clang -O2`, `rustc -C opt-level=3`,
  `vyrn build`, `vyrn build --target wasm`, and `bun compile`, which is left out if this `bun`
  has no such command. `bun build --compile` is `bun-bundle`: it packs the JavaScript with the
  runtime and makes no machine code. Each of Bun's programs has a file of its own, because on
  Windows a write over an executable made a moment before can fail.
* **quick**: the build for trying a change: `clang -O0`, `rustc` without flags, and
  `vyrn build --quick`, which is left out if this `vyrn` has no such flag.
* **check**: errors only: `clang -fsyntax-only`, `rustc --emit=metadata`, `vyrn check`. Rust
  checks ownership here and C does not. Vyrn also proves the rules of types and functions.
  `bun check` infers the types of the JavaScript, which has none written, with `node.d.ts` for
  the names of node.
* **editor**: from a changed line to the errors that the language server sends back.
  `clangd` is left out if it is not installed. rust-analyzer is not compared, because the errors
  of the compiler come from a separate `cargo check` after a save.
* **format**: all programs in one command: `clang-format`, `rustfmt`, `bun fmt`, `vyrn fmt`.
  They are formatted before the first round, so each tool finds only formatted text. `bun fmt`
  skips what git ignores, so their folder has a `.git` of its own. It is no folder of the
  system, where a virus scanner can take longer than the formatter.
* **test**: the same two tests from source to result: `rustc --test` and the program it
  writes, `node --test`, `bun test`, `vyrn test`.

Not run by CI. The record names the machine, and the site shows one machine only.
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import re
import shutil
import statistics
import subprocess
import tempfile
import threading
import time
from datetime import date
from pathlib import Path

import run

# The ten of the Benchmarks Game, which the site adds up.
PROGRAMS = run.PROGRAMS[:10]
TESTS = run.HARNESS / "tests"


def timed(cmd: list, **kw) -> float:
    start = time.perf_counter()
    run.sh(cmd, **kw)
    return time.perf_counter() - start


def edited(text: str, lang: str, round_: int) -> str:
    """`text` after an edit: another number in it. In Vyrn it is the number `main` returns,
    because a function that nothing calls is not in the program, and the build of an unchanged
    program is answered from the cache. C and Rust have no such cache."""
    if lang == "vyrn":
        changed, count = re.subn(r"(?ms)^(fn main\(\) -> Int64 \{\n.*?^    return )0$", rf"\g<1>{round_}", text, count=1)
        return changed if count else text + f"\nfn edited() -> Int64 {{\n    return {round_}\n}}\n"
    if lang == "c":
        return text + f"\nint edited(void) {{ return {round_}; }}\n"
    if lang == "js":
        return text + f"\nfunction edited() {{\n  return {round_};\n}}\n"
    return text + f"\n#[allow(dead_code)]\nfn edited() -> i64 {{\n    {round_}\n}}\n"


class Work:
    """A folder with one edited copy of each program in each language."""

    def __init__(self, at: Path):
        self.at = at
        self.round = 0
        # Differs from run to run, or the builds of a second run would come from the cache.
        self.first = int(time.time()) % 10_000_000 * 100

    def source(self, lang: str, prog: run.Program) -> Path:
        home, end = {"c": (run.HARNESS / "c", ".c"), "rust": (run.HARNESS / "rust", ".rs"), "js": (run.HARNESS / "js", ".js"), "vyrn": (run.EXAMPLES, ".vyrn")}[lang]
        return self.write(lang, home / f"{prog.name}{end}")

    def write(self, lang: str, original: Path) -> Path:
        out = self.at / lang / original.name
        out.parent.mkdir(exist_ok=True)
        out.write_text(edited(original.read_text(encoding="utf-8"), lang, self.first + self.round), encoding="utf-8", newline="")
        return out

    def exe(self, name: str) -> Path:
        return self.at / (name + "-out" + (".exe" if os.name == "nt" else ""))


def each(work: Work, lang: str, command) -> float:
    """The time of `command(source)` for every program, added up."""
    return sum(timed(command(work.source(lang, p)), cwd=run.ROOT) for p in PROGRAMS)


def commands(vyrn: Path) -> dict:
    """Each task's contestants: a name, and what one round of it takes."""
    def helps(cmd: list, what: str) -> bool:
        return bool(shutil.which(str(cmd[0]))) and what in subprocess.run([str(c) for c in cmd], capture_output=True, text=True).stdout

    def release(w):
        all_ = {
            "c": lambda: each(w, "c", lambda s: ["clang", *run.CFLAGS, "-o", w.exe("c"), s, *run.CLIBS]),
            "rust": lambda: each(w, "rust", lambda s: ["rustc", *run.RUSTFLAGS, "-o", w.exe("rust"), s]),
            "vyrn-native": lambda: each(w, "vyrn", lambda s: [vyrn, "build", s, "-o", w.exe("vyrn")]),
            "vyrn-wasm": lambda: each(w, "vyrn", lambda s: [vyrn, "build", s, "--target", "wasm", "-o", w.at / "vyrn.wasm"]),
        }
        if shutil.which("bun"):
            all_["bun-bundle"] = lambda: each(w, "js", lambda s: ["bun", "build", "--compile", "--minify", s, "--outfile", w.exe(f"bundle-{s.stem}")])
        if helps(["bun", "build", "--help"], "--aot"):
            all_["bun"] = lambda: each(w, "js", lambda s: ["bun", "compile", s, "--outfile", w.exe(f"bun-{s.stem}")])
        return all_

    def quick(w):
        all_ = {
            "c": lambda: each(w, "c", lambda s: ["clang", "-O0", "-std=c11", "-o", w.exe("c"), s, *run.CLIBS]),
            "rust": lambda: each(w, "rust", lambda s: ["rustc", "-o", w.exe("rust"), s]),
        }
        if helps([vyrn, "build", "--help"], "--quick"):
            all_["vyrn-native"] = lambda: each(w, "vyrn", lambda s: [vyrn, "build", "--quick", s, "-o", w.exe("vyrn")])
        return all_

    def check(w):
        all_ = {
            "c": lambda: each(w, "c", lambda s: ["clang", "-fsyntax-only", "-std=c11", s]),
            "rust": lambda: each(w, "rust", lambda s: ["rustc", "--emit=metadata", "-o", w.at / "rust.rmeta", s]),
            "vyrn": lambda: each(w, "vyrn", lambda s: [vyrn, "check", s]),
        }
        if helps(["bun", "--help"], "Type check a TypeScript project"):
            names = ["bun", "check", "--allowJs", "--checkJs", "--noEmit", "--strict", "false", TESTS / "node.d.ts"]
            all_["bun"] = lambda: each(w, "js", lambda s: [*names, s])
        return all_

    def format_(w):
        tools = {"rust": ("rust", ["rustfmt", "--edition", "2021"]), "vyrn": ("vyrn", [vyrn, "fmt"])}
        if shutil.which("clang-format"):
            tools["c"] = ("c", ["clang-format", "-i"])
        if helps(["bun", "--help"], "Format JavaScript and TypeScript"):
            tools["bun"] = ("js", ["bun", "fmt"])
        texts = {}
        for lang, cmd in tools.values():
            files = [w.source(lang, p) for p in PROGRAMS]
            before = files[0].read_text(encoding="utf-8")
            files[0].write_text("\n\n\n\n" + before, encoding="utf-8", newline="")
            run.sh([*cmd, *files], cwd=w.at)
            texts[lang] = {f: f.read_text(encoding="utf-8") for f in files}
            if texts[lang][files[0]].startswith("\n\n\n"):
                run.die(f"{cmd[0]} left {files[0]} as it was")

        def all_of(lang, cmd):
            for file, text in texts[lang].items():
                file.write_text(text.replace(str(w.first), str(w.first + w.round)), encoding="utf-8", newline="")
            return timed([*cmd, *texts[lang]], cwd=w.at)
        return {name: lambda tool=tool: all_of(*tool) for name, tool in tools.items()}

    def test(w):
        def rust():
            s = w.write("rust", TESTS / "clamp.rs")
            return timed(["rustc", "--test", "-o", w.exe("tests"), s], cwd=run.ROOT) + timed([w.exe("tests")])
        all_ = {
            "rust": rust,
            "js": lambda: timed(["node", "--test", w.write("js", TESTS / "clamp.test.js")], cwd=run.ROOT),
            "vyrn": lambda: timed([vyrn, "test", w.write("vyrn", run.ROOT / "site" / "guide" / "tests.vyrn")], cwd=run.ROOT),
        }
        if shutil.which("bun"):
            all_["bun"] = lambda: timed(["bun", "test", w.write("js", TESTS / "clamp.test.js")], cwd=run.ROOT)
        return all_

    return {"release": release, "quick": quick, "check": check, "format": format_, "test": test}


class Server:
    """A language server on its standard input and output."""

    def __init__(self, cmd: list, root: Path):
        self.proc = subprocess.Popen([str(c) for c in cmd], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=root)
        self.inbox: queue.Queue = queue.Queue()
        self.id = 0
        threading.Thread(target=self._read, daemon=True).start()
        self.ask("initialize", {"processId": None, "rootUri": root.as_uri(), "capabilities": {"textDocument": {"publishDiagnostics": {"versionSupport": True}}}})
        self.tell("initialized", {})

    def _read(self):
        out = self.proc.stdout
        while True:
            size = 0
            while (line := out.readline()) not in (b"\r\n", b""):
                if line.lower().startswith(b"content-length:"):
                    size = int(line.split(b":")[1])
            if not size:
                return
            self.inbox.put(json.loads(out.read(size)))

    def _send(self, message: dict):
        body = json.dumps({"jsonrpc": "2.0", **message}).encode()
        self.proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        self.proc.stdin.flush()

    def tell(self, method: str, params: dict):
        self._send({"method": method, "params": params})

    def ask(self, method: str, params: dict | None) -> dict:
        self.id += 1
        self._send({"id": self.id, "method": method, "params": params})
        return self.wait(lambda m: m.get("id") == self.id and "method" not in m)

    def wait(self, wanted) -> dict:
        end = time.monotonic() + 60
        while True:
            message = self.inbox.get(timeout=max(end - time.monotonic(), 0.01))
            if "method" in message and "id" in message:
                self._send({"id": message["id"], "result": None})
            if wanted(message):
                return message

    def close(self):
        self.ask("shutdown", None)
        self.tell("exit", {})
        self.proc.wait(timeout=10)


def editor(work: Work, vyrn: Path, rounds: int) -> dict[str, list[float]]:
    """Every contestant keeps one server, and each round edits every program once. The edit
    writes or repairs a wrong line, so the errors are known to be those of the new text."""
    lsp = vyrn.parent / vyrn.name.replace("vyrn", "vyrn-lsp")
    local = run.ROOT / "compiler" / "vyrn-lsp" / "target" / "release" / lsp.name
    lsp = lsp if lsp.exists() else local
    if not lsp.exists():
        run.die(f"no language server at {lsp}: `cargo build --release --manifest-path compiler/vyrn-lsp/Cargo.toml`")
    wrong = {"vyrn": "\nfn wrong() -> Int64 {\n    return \"no\"\n}\n", "c": "\nint wrong(void) { return nothing; }\n"}
    servers = {"vyrn": Server([lsp], work.at)}
    if shutil.which("clangd"):
        servers["c"] = Server(["clangd"], work.at)
    took: dict[str, list[float]] = {name: [] for name in servers}
    texts = {}
    for name, server in servers.items():
        for p in PROGRAMS:
            path = work.source(name, p)
            texts[name, p.name] = path.read_text(encoding="utf-8")
            uri = path.as_uri()
            server.tell("textDocument/didOpen", {"textDocument": {"uri": uri, "languageId": name, "version": 0, "text": texts[name, p.name]}})
            server.wait(lambda m: answers(m, uri, False))
    for round_ in range(1, rounds + 1):
        for name, server in servers.items():
            total = 0.0
            for p in PROGRAMS:
                uri = (work.at / name / f"{p.name}{'.c' if name == 'c' else '.vyrn'}").as_uri()
                bad = round_ % 2 == 1
                text = texts[name, p.name] + (wrong[name] if bad else "")
                start = time.perf_counter()
                server.tell("textDocument/didChange", {"textDocument": {"uri": uri, "version": round_}, "contentChanges": [{"text": text}]})
                server.wait(lambda m: answers(m, uri, bad))
                total += time.perf_counter() - start
            took[name].append(total / len(PROGRAMS))
    for server in servers.values():
        server.close()
    return took


def answers(message: dict, uri: str, bad: bool) -> bool:
    if message.get("method") != "textDocument/publishDiagnostics" or message["params"]["uri"].lower() != uri.lower():
        return False
    return any(d.get("severity", 1) == 1 for d in message["params"]["diagnostics"]) == bad


def summary(times: list[float]) -> dict:
    return {"p50_ms": round(statistics.median(times) * 1000, 2), "slowest_ms": round(max(times) * 1000, 2), "all_ms": [round(t * 1000, 2) for t in times]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=20)
    ap.add_argument("--only", default="release,quick,check,editor,format,test")
    ap.add_argument("--out", type=Path, default=run.ROOT / "bench" / "timings" / f"{date.today()}.json")
    args = ap.parse_args()
    run.check_vyrn_fresh()
    vyrn = run.vyrn_exe().resolve()
    lines = {lang: sum(len(Path(home, f"{p.name}{end}").read_text(encoding="utf-8").splitlines()) for p in PROGRAMS)
             for lang, home, end in (("c", run.HARNESS / "c", ".c"), ("rust", run.HARNESS / "rust", ".rs"), ("vyrn", run.EXAMPLES, ".vyrn"))}
    env = run.environment()
    for tool in ("wasmtime", "wasm_opt"):
        env[tool].pop("path", None)  # a folder of somebody's home
    record = {"date": str(date.today()), "rounds": args.rounds, "programs": [p.name for p in PROGRAMS], "lines": lines, "environment": env, "tasks": {}}
    # Inside the repository, where `vyrn` finds the pinned tools of its vyrn.lock.
    run.BUILD.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="tools-", dir=run.BUILD) as tmp:
        work = Work(Path(tmp).resolve())
        apart = Work(work.at / "apart")
        (apart.at / ".git").mkdir(parents=True)
        tasks = commands(vyrn)
        for task in args.only.split(","):
            if task == "editor":
                took = editor(work, vyrn, args.rounds)
            else:
                at = apart if task == "format" else work
                contestants = tasks[task](at)
                took = {name: [] for name in contestants}
                # Round 0 fills the caches that every later build shares, and is not kept.
                for at.round in range(args.rounds + 1):
                    for name, once in contestants.items():
                        t = once()
                        if at.round:
                            took[name].append(t)
            record["tasks"][task] = {name: summary(t) for name, t in took.items()}
            print(f"{task:8}", "  ".join(f"{n} {v['p50_ms']:.0f} ms" for n, v in record["tasks"][task].items()), flush=True)
    args.out.write_text(json.dumps(record, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
