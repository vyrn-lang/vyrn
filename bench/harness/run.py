#!/usr/bin/env python3
"""The cross-language benchmark runner.

Eight contestants: C, Rust, Go, JavaScript under node and under bun, Vyrn
native, Vyrn wasm, and Vyrn wasm after `wasm-opt -O3`. A program names those
that have no entry for it. The runner builds every one of them, proves they all
print the same bytes, and only then times anything. The web server is
`server.py`, which this runner calls last.

    python run.py                      # build, verify, time, write the record
    python run.py --runs 200
    python run.py --only nbody,fasta
    python run.py --contestants vyrn-native --runs 1 --skip-verify   # calibrate
    python run.py --no-build --out /tmp/scratch.json

Three things about the method, because a benchmark is only worth its
methodology:

* **Whole-process wall time.** The game's own convention. `perf_counter`
  around the child, stdout read through a 1 MB pipe and discarded. So the
  number carries process start-up, and for the wasm leg it carries
  wasmtime's JIT — that is the price of running the thing, and hiding it
  would be a different measurement. `measure` says why not the null device.
  Each cell keeps every run and states two of them, by nearest rank: p50 and
  p99 are the values at positions ceil(0.5 n) and ceil(0.99 n) of the n sorted
  runs. Under 100 runs p99 is the slowest run, so the default is 100.
  The contestants of one program take turns, one run each, so a slow minute
  of the machine falls on all of them.

* **Startup is measured in every record.** The runner times an empty program
  per contestant, built and run the way that contestant runs: the native exe
  for C, Rust and Vyrn native, node and bun for JavaScript, wasmtime for the
  two wasm legs. Its p50 is the record's `startup`, the part of every run of
  that contestant an empty program already costs.

  Beside the wall clock the runner records the four other columns the game's
  own per-program pages print, so the record answers the questions a reader
  brings to one of those pages:

  - **cpu secs** — user plus kernel time of the child process, from
    `GetProcessTimes` on Windows and `wait4` elsewhere.
    Every program but `allcores` is single-threaded, so cpu under wall is
    idle time and cpu over wall is the runtime's own threads, as node, bun
    and Go show; neither is hidden.
  - **mem** — peak working set of the child, from
    `GetProcessMemoryInfo(PeakWorkingSetSize)` on Windows, the largest of the
    timed runs, because a peak is a peak. Elsewhere it is `ru_maxrss` from
    one more run, not timed, under `peak.c`, which says why.
  - **make secs** — wall time to build that contestant's timed artifact, the
    median of three builds, for Vyrn each of a changed copy, because an
    unchanged program is answered from its cache. Zero for node and bun, which have no build step.
    Beside it, the build's peak memory, the median of the same three builds.
    A build is a process tree, so on Windows this is the most memory the
    whole tree committed at once, from a job object, not one process's
    working set as in **mem**. Elsewhere it is the largest process of the
    tree, by `peak.c`.
  - **artifact**: the bytes the contestant ships: the executable for C, Rust
    and Vyrn native, the `.wasm` module for the two wasm legs, and the source
    file itself for node and bun, which ship their source.
  - **gz** — the gzipped size of the single source file, which is the game's
    own stand-in for how much program it took. The Vyrn legs share one
    source and therefore one figure.

* **N reaches the Vyrn programs through a temp copy.** `examples/*.vyrn` hold
  N as a `let`: no `.args` fixtures, one deterministic corpus run per
  program. The runner does NOT edit those files.
  It copies the source to a temp directory and rewrites exactly the one line
  `let <name> = <number>`, then compiles the copy. `--verify-rewrite` (on by
  default) stamps the copy with the FIXTURE N and checks it still prints the
  fixture, which is what proves the rewrite changed nothing but N.

* **Everything is verified before anything is timed.** Each contestant is
  checked against the committed fixture at the fixture N, and then all of them
  are checked against EACH OTHER at the timing N. Line endings are normalized
  first: a native Windows build writes `\\r\\n` where the interpreter, wasm,
  Rust and node write `\\n`.

Not run by CI: it is a by-hand runner, and the
committed JSON under `results/` is the record.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path

HARNESS = Path(__file__).resolve().parent
BENCHDIR = HARNESS.parent                      # bench/
ROOT = BENCHDIR.parent                         # the repo
EXAMPLES = ROOT / "examples"
BUILD = HARNESS / "build"                      # gitignored
RESULTS = BENCHDIR / "results"

# `vyrn-native` is `vyrn build`, whose machine code Vyrn writes itself.
# `vyrn-clang` is the same program through wasm2c and clang, `vyrn build
# --clang`. It needs wabt and simde, which `vyrn build` finds through the pin or
# under `tools/`. `vyrn-wasm-opt` is the `vyrn-wasm` module rewritten by `vyrn
# --wasm-opt`, which finds wasm-opt the same way.
CONTESTANTS = ["c", "rust", "go", "js", "bun", "vyrn-native", "vyrn-clang", "vyrn-wasm", "vyrn-wasm-opt"]
NATIVE = {"vyrn-native": [], "vyrn-clang": ["--clang"]}   # the flags of each native build

# The two JavaScript contestants run the same `js/<name>.js`; the key names the
# runtime. `js` stays node's key, because the committed records use it.
JS_RUNTIMES = {"js": "node", "bun": "bun"}
WASM = ("vyrn-wasm", "vyrn-wasm-opt")

# The flags, stated rather than implied.
#
# `vyrn build --clang` passes clang `-O2 -ffp-contract=off` and no `-march` on
# the default x86-64 target (`native_compile_flags` in
# compiler/vyrn-cli/src/main.rs), and `vyrn build` fuses no `a*b+c` either. The C leg is
# given the same two that affect code: same optimization level, same refusal to
# fuse `a*b+c`, same baseline ISA. Without `-ffp-contract=off` the C numbers
# would differ from every other contestant's in the last printed digit, and the
# cross-check would fail for a reason that has nothing to do with speed.
CFLAGS = ["-O2", "-ffp-contract=off", "-std=c11"]
CLIBS = [] if os.name == "nt" else ["-lm"]     # after the source, as a linker wants it
RUSTFLAGS = ["-C", "opt-level=3"]
SQLITE = "winsqlite3" if os.name == "nt" else "sqlite3"   # the library `std/database/sqlite` uses

# Vue renders with its checks for developers unless this says otherwise.
os.environ["NODE_ENV"] = "production"


@dataclass
class Program:
    """One benchmark row."""

    name: str
    fixture: str
    fixture_n: int
    timing_n: int
    # The `let` in examples/<name>.vyrn that carries N, or None when N does not
    # come from the source at all (revcomp and k-nucleotide take their size
    # from the FASTA on stdin).
    n_let: str | None = None
    # When set, stdin is a FASTA generated at this N. The fixture run uses
    # `fasta-1000.expected`, which is the same generator at n = 1000.
    stdin_fasta_n: int | None = None
    # When set, stdin is this committed file under examples/, at every N.
    stdin_file: str | None = None
    # When set, stdin is `bench/<stdin_script> N`, and `stdin_file` at the fixture N.
    stdin_script: str | None = None
    # The contestants with no entry for this program.
    without: tuple[str, ...] = ("go",)
    # Where the Vyrn program is, and what else one contestant's entry consists of.
    home: Path = EXAMPLES
    parts: dict[str, list[str]] = field(default_factory=dict)
    clibs: tuple[str, ...] = ()
    # The program prints numbers of its own on stderr, `<name> <number>` each,
    # and the record keeps their medians.
    tells: bool = False
    note: str = ""

    def legs(self, want: list[str]) -> list[str]:
        return [c for c in want if c not in self.without]

    def stdin(self, fixture: bool) -> Path | None:
        if self.stdin_script and not fixture:
            return script_input(self.stdin_script, self.timing_n)
        if self.stdin_file:
            return EXAMPLES / self.stdin_file
        if self.stdin_fasta_n:
            return BENCHDIR / "fasta-1000.expected" if fixture else fasta_input(self.stdin_fasta_n)
        return None


def example(name: str, fixture_n: int, timing_n: int, note: str, without: tuple[str, ...] = ("go",), **more) -> Program:
    """A program whose N is `order` and whose fixture is the example's recorded output."""
    return Program(
        name, f"../examples/expected/{name}.stdout", fixture_n, timing_n, n_let="order", without=without, note=note, **more
    )


# Timing N per program. Chosen so the Vyrn NATIVE leg lands roughly 0.5-5 s on
# the recording machine. The fixture
# N is the committed corpus size and never moves.
PROGRAMS: list[Program] = [
    Program("nbody", "nbody-1000.expected", 1000, 25_000_000, n_let="steps"),
    Program("spectralnorm", "spectralnorm-100.expected", 100, 5500, n_let="order"),
    Program("fannkuch", "fannkuch-7.expected", 7, 11, n_let="order"),
    Program("binarytrees", "binarytrees-10.expected", 10, 18, n_let="order"),
    Program("fasta", "fasta-1000.expected", 1000, 5_000_000, n_let="order"),
    Program(
        "revcomp",
        "revcomp-1000.expected",
        1000,
        4_000_000,
        stdin_fasta_n=4_000_000,
        note="N is the fasta n; reverse-complement reads all 10n bases",
    ),
    Program(
        "knucleotide",
        "knucleotide-1000.expected",
        1000,
        400_000,
        stdin_fasta_n=400_000,
        note=(
            "N is the fasta n; k-nucleotide reads the 5n-base THREE sequence. "
            "This N was three orders of magnitude below the others while `Map` "
            "lookup was a linear scan and the program was quadratic in the "
            "number of distinct keys. Every map has a hash index and the key "
            "is an integer, so the reason is gone — and the "
            "old N left the row at 7 ms, close enough to the process floor "
            "that its cells drifted by multiples between runs while every "
            "other row held inside five per cent"
        ),
    ),
    Program("pidigits", "pidigits-27.expected", 27, 12000, n_let="order"),
    # `mandelbrot` has NO `n_let`: the harness rewrites a `let` to set N, and
    # this program's output is a binary PBM whose header states its own
    # dimensions, so the fixture size and the timing size are the same 200 and
    # the row would have nothing to rewrite.
    Program(
        "mandelbrot",
        "mandelbrot-200.expected",
        200,
        4000,
        n_let="order",
        note=(
            "writes a binary PBM through `writeStdout`. The fixture "
            "stays at 200 because a PBM states its own dimensions; the timing N "
            "is 4,000 so the row lands in the same 0.5-5 s band as the others "
            "rather than at the process floor, where a scheduler hiccup is a "
            "multiple"
        ),
    ),
    Program(
        "regexredux",
        "regexredux-1000.expected",
        1000,
        100_000,
        stdin_fasta_n=100_000,
        note=(
            "N is the fasta n. The engine is `std/regex`, written in Vyrn and "
            "run by all three backends. The timing N is 100,000 — a "
            "hundred times the fixture — so the row lands in the same 0.5-5 s "
            "band as the others; at the fixture size the whole run was 17 ms, "
            "close enough to the process floor that a scheduler hiccup showed "
            "up as a multiple"
        ),
    ),
    Program(
        "jsondecode",
        "../examples/expected/jsondecode.stdout",
        1,
        60,
        n_let="rounds",
        stdin_file="jsondecode.stdin",
        without=("c", "rust", "go", "js", "bun"),
        note=(
            "N is the number of passes of `fromJson` over the 344 KB of orders in "
            "examples/jsondecode.stdin, which bench/jsondecode.py writes; one "
            "document in 25 is refused, and its Issues are part of the output. "
            "Not a Benchmarks Game program, so there is no C, Rust or JavaScript leg"
        ),
    ),
    # From LangArena, https://github.com/kostya/LangArena. The work is the
    # original's, and each checksum is what its Rust program answers for it.
    example("brainfuck", 3, 6, "N is the depth of the loops; 6 is LangArena's own program"),
    example("matmul", 100, 1000, "N is the side of both matrices"),
    example("sorting", 1, 20, "N is the number of times 400,000 integers are sorted"),
    example("wordcount", 1, 100, "N is the number of times 50,000 words are counted"),
    example("lrucache", 20, 200, "N is the thousands of keys looked up and stored"),
    example("calculator", 1, 50, "N is the number of times 11,000 assignments are parsed and run"),
    example("huffman", 1, 50, "N is the number of times 1,000,000 bytes are packed and unpacked"),
    example("graphsearch", 1, 100, "N is the number of times each search crosses 50,000 places"),
    example(
        "jsoncoords",
        1,
        50,
        "N is the number of times 10,000 coordinates are written and read. The standard libraries "
        "of C and Rust read no JSON, so those legs are missing",
        without=("c", "rust", "go"),
    ),
    example(
        "sha256chain",
        1,
        300,
        "N is the number of times 1,000,000 bytes are hashed. SHA-256 is written out in each language: "
        "Go, node and Bun have it built in, so those legs are missing",
        without=("go", "js", "bun"),
    ),
    example(
        "matrixlanes",
        104,
        1504,
        "N is the side of both matrices. Four numbers are computed at a time, with the vector types of each "
        "language. JavaScript has none, and Go has none that are stable",
        without=("go", "js", "bun"),
    ),
    example(
        "allcores",
        100,
        4000,
        "N is the side of the picture. Each leg runs on all cores",
        without=WASM,
        clibs=() if os.name == "nt" else ("-pthread",),
    ),
    Program(
        "measurements",
        "../examples/expected/measurements.stdout",
        1000,
        5_000_000,
        stdin_file="measurements.stdin",
        stdin_script="measurements.py",
        without=(),
        note="N is the number of lines, which bench/measurements.py writes",
    ),
    Program(
        "liveorders",
        "liveorders-10.expected",
        10,
        1000,
        n_let="order",
        home=HARNESS / "vyrn",
        without=(),
        tells=True,
        note=(
            "N is the thousands of orders in memory. Each leg also states how long its steps took: the "
            "median, the 99.9th percentile and the slowest"
        ),
    ),
    Program(
        "sqlorders",
        "sqlorders-1.expected",
        1,
        600,
        n_let="order",
        home=HARNESS / "vyrn",
        without=("rust", "go", *WASM),
        clibs=("-l" + SQLITE,),
        note="N is the thousands of orders. Vyrn and C use the system's SQLite, node and Bun the one they have built in",
    ),
    Program(
        "itempage",
        "itempage-1.expected",
        1,
        2500,
        n_let="order",
        home=HARNESS / "vyrn",
        parts={
            "vyrn": ["page/models.vyrn", "page/ItemRow.vyx", "page/ItemTable.vyx"],
            "js": ["page/itempage.mjs", "page/ItemRow.vue", "page/ItemTable.vue"],
        },
        without=("c", "rust", "go"),
        note="N is the number of times a page of 200 rows is made. JavaScript uses Vue, whose own size is not counted",
    ),
]

BY_NAME = {p.name: p for p in PROGRAMS}


# --------------------------------------------------------------------------
# toolchain


def vyrn_exe() -> Path:
    """The `vyrn` driver. `$VYRN` wins; otherwise the workspace release build."""
    if os.environ.get("VYRN"):
        return Path(os.environ["VYRN"])
    p = ROOT / "compiler" / "target" / "release" / ("vyrn.exe" if os.name == "nt" else "vyrn")
    if not p.exists():
        die(f"no vyrn driver at {p} — `cargo build --release -p vyrn-cli` in compiler/, or set $VYRN")
    return p


def check_vyrn_fresh():
    """Refuses a driver older than the last commit to `compiler/` or `std/`.

    The record names HEAD's commit, so it must time HEAD's compiler. A record
    once ran a driver built from an older tree and named the newer commit.
    """
    last = subprocess.run(
        ["git", "-C", str(ROOT), "log", "-1", "--format=%ct", "--", "compiler", "std"],
        capture_output=True, text=True,
    ).stdout.strip()
    if last and vyrn_exe().stat().st_mtime < int(last):
        die(f"{vyrn_exe()} is older than the last commit to compiler/ or std/; rebuild it")


def sha256_of(path: Path | str | None) -> str | None:
    """The file's sha256, or None when the tool cannot be found."""
    if not path or not Path(path).is_file():
        return None
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def binaries() -> dict:
    """The sha256 of each binary that builds or runs a contestant.

    `rustc` on PATH is rustup's proxy, so the compiler is read from the sysroot.
    """
    sysroot = tool_version(["rustc", "--print", "sysroot"])
    rustc = Path(sysroot) / "bin" / ("rustc.exe" if os.name == "nt" else "rustc")
    return {
        "vyrn": sha256_of(vyrn_exe()),
        "clang": sha256_of(shutil.which("clang")),
        "rustc": sha256_of(rustc),
        "go": sha256_of(shutil.which("go")),
        "node": sha256_of(shutil.which(JS_RUNTIMES["js"])),
        "bun": sha256_of(shutil.which(JS_RUNTIMES["bun"])),
        "wasmtime": sha256_of(wasmtime_exe()),
        "wasm_opt": sha256_of(pinned_exe("binaryen", "wasm-opt", "VYRN_WASM_OPT")),
    }


def lock_tool(tool: str) -> tuple[str, str]:
    """The version and sha256 vyrn.lock pins for `tool` on this platform.

    "Measured against wasmtime 46.0.1" is a lock line, not a
    sentence. The runner reads the same line the compiler does, so the
    committed record cannot claim a version the repo does not pin.
    """
    plat = {
        ("nt", "AMD64"): "x86_64-windows",
        ("posix", "x86_64"): "x86_64-linux",
        ("posix", "arm64"): "aarch64-macos",
        ("posix", "aarch64"): "aarch64-linux",
    }.get((os.name, platform.machine()), "x86_64-linux")
    prefix = f"tool:{tool}@"
    for line in (ROOT / "vyrn.lock").read_text(encoding="utf-8").splitlines():
        parts = line.split("\t")
        if parts and parts[0].startswith(prefix) and parts[0].endswith("/" + plat):
            version = parts[0][len(prefix):].split("/")[0]
            return version, parts[-1]
    die(f"vyrn.lock pins no {tool} for this platform")


def pinned_exe(tool: str, name: str, var: str) -> Path:
    """The executable `name` of the pinned `tool` in the tool store.

    `$<var>` overrides, because that is the variable the compiler reads too.
    """
    if os.environ.get(var):
        return Path(os.environ[var])
    version, sha = lock_tool(tool)
    home = Path(os.environ.get("VYRN_HOME", Path.home() / ".vyrn"))
    store = home / "tools" / sha
    # `wasmtime-min` sits beside wasmtime in the Windows archive and is a
    # different build, so match the name exactly rather than by prefix.
    for exe_name in (name + ".exe", name):
        for cand in store.rglob(exe_name):
            if cand.is_file():
                return cand
    die(f"pinned {tool} {version} not unpacked at {store} — run `vyrn update --locked`")


def wasmtime_exe() -> Path:
    return pinned_exe("wasmtime", "wasmtime", "VYRN_WASMTIME")


def tool_version(cmd: list[str]) -> str:
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError) as e:
        return f"unavailable ({e})"
    return (out.stdout or out.stderr).strip().splitlines()[0] if (out.stdout or out.stderr) else "unknown"


def hardware() -> dict:
    """CPU model, cores and RAM, best effort, stdlib only."""
    cpu, ram = platform.processor() or "unknown", None
    if os.name == "nt":
        try:
            import ctypes
            import winreg

            with winreg.OpenKey(
                winreg.HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            ) as k:
                cpu = winreg.QueryValueEx(k, "ProcessorNameString")[0].strip()

            class MemStatus(ctypes.Structure):
                _fields_ = [
                    ("dwLength", ctypes.c_ulong),
                    ("dwMemoryLoad", ctypes.c_ulong),
                    ("ullTotalPhys", ctypes.c_ulonglong),
                    ("ullAvailPhys", ctypes.c_ulonglong),
                    ("ullTotalPageFile", ctypes.c_ulonglong),
                    ("ullAvailPageFile", ctypes.c_ulonglong),
                    ("ullTotalVirtual", ctypes.c_ulonglong),
                    ("ullAvailVirtual", ctypes.c_ulonglong),
                    ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
                ]

            ms = MemStatus()
            ms.dwLength = ctypes.sizeof(MemStatus)
            ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(ms))
            ram = ms.ullTotalPhys
        except Exception:  # noqa: BLE001 — an environment record never fails a run
            pass
    else:
        try:
            for line in Path("/proc/meminfo").read_text().splitlines():
                if line.startswith("MemTotal:"):
                    ram = int(line.split()[1]) * 1024
            for line in Path("/proc/cpuinfo").read_text().splitlines():
                if line.startswith("model name"):
                    cpu = line.split(":", 1)[1].strip()
                    break
        except Exception:  # noqa: BLE001
            pass
    return {
        "cpu": cpu,
        "cores": os.cpu_count(),
        "ram_bytes": ram,
        "ram_gib": round(ram / 2**30, 1) if ram else None,
    }


def system_sqlite() -> str:
    """The version of the SQLite that the C and the Vyrn leg use."""
    try:
        import ctypes
        import ctypes.util

        lib = ctypes.CDLL(ctypes.util.find_library(SQLITE))
        lib.sqlite3_libversion.restype = ctypes.c_char_p
        return lib.sqlite3_libversion().decode()
    except (OSError, TypeError, AttributeError) as e:
        return f"unavailable ({e})"


def environment() -> dict:
    version, sha = lock_tool("wasmtime")
    opt_version, opt_sha = lock_tool("binaryen")
    wasm_opt = pinned_exe("binaryen", "wasm-opt", "VYRN_WASM_OPT")
    commit = subprocess.run(
        ["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True
    ).stdout.strip()
    dirty = subprocess.run(
        ["git", "-C", str(ROOT), "status", "--porcelain"], capture_output=True, text=True
    ).stdout.strip()
    return {
        # NO HOST NAME. It was `socket.gethostname()`, it was published in every
        # record, and the site printed it in a caption on two pages — a private
        # detail of somebody's desk that adds nothing to a measurement. What
        # makes a number checkable is the CPU, the OS, the toolchain versions and
        # the flags, and all of those stay.
        "os": f"{platform.system()} {platform.release()} {platform.version()}",
        "hardware": hardware(),
        "clang": tool_version(["clang", "--version"]),
        "rustc": tool_version(["rustc", "-V"]),
        "go": tool_version(["go", "version"]),
        "node": tool_version(["node", "-v"]),
        "bun": tool_version(["bun", "--version"]),
        "vue": json.loads((HARNESS / "js" / "page" / "package.json").read_text())["dependencies"]["vue"],
        "sqlite": {
            "system": system_sqlite(),
            "node": tool_version(["node", "-p", "process.versions.sqlite"]),
            "bun": tool_version(["bun", "-p", "new (require('bun:sqlite').Database)(':memory:').query('select sqlite_version() v').get().v"]),
        },
        "python": sys.version.split()[0],
        "vyrn": {
            "commit": commit,
            "worktree_clean": not dirty,
            "version": tool_version([str(vyrn_exe()), "--version"]),
        },
        "wasmtime": {
            "version": version,
            "lock_sha256": sha,
            "path": str(wasmtime_exe()),
        },
        "wasm_opt": {
            "version": tool_version([str(wasm_opt), "--version"]),
            "lock_version": opt_version,
            "lock_sha256": opt_sha,
            "path": str(wasm_opt),
        },
        "sha256": binaries(),
        "flags": {
            "c": "clang " + " ".join(CFLAGS),
            "rust": "rustc " + " ".join(RUSTFLAGS),
            "go": "go build",
            "js": "node (no build step)",
            "bun": "bun (no build step)",
            "vyrn-native": "vyrn build (Vyrn writes the machine code itself)",
            "vyrn-clang": "vyrn build --clang (the module through wasm2c, clang -O2 -ffp-contract=off with wasm-rt)",
            "vyrn-wasm": "vyrn build --target wasm (the emitter's module, no optimizer) + wasmtime run",
            "vyrn-wasm-opt": "vyrn --wasm-opt build --target wasm (the emitter's module through wasm-opt -O3) + wasmtime run",
        },
    }


# --------------------------------------------------------------------------
# building


def die(msg: str):
    print(f"run.py: {msg}", file=sys.stderr)
    raise SystemExit(1)


def sh(cmd: list, **kw) -> subprocess.CompletedProcess:
    r = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, **kw)
    if r.returncode != 0:
        die(f"failed: {' '.join(str(c) for c in cmd)}\n{r.stdout}\n{r.stderr}")
    return r


# How long each contestant's timed artifact took to build, and the build's peak
# memory, keyed (program, contestant). The game calls the first column `make
# secs`; here each is the median over BUILDS runs of the one command that
# produces the thing that gets timed, so a `--no-build` run records no figure
# rather than a stale one.
MAKE: dict[tuple[str, str], float] = {}
MAKE_PEAK: dict[tuple[str, str], int] = {}
BUILDS = 3
# A run of a server takes four seconds, so the web server gets fewer.
SERVER_RUNS = 20


def timed_sh(key: tuple[str, str], cmd: list, before=lambda: None, **kw):
    walls, peaks = [], []
    for _ in range(BUILDS):
        before()
        wall, peak = build_once(cmd, **kw)
        walls.append(wall)
        if peak is not None:
            peaks.append(peak)
    MAKE[key] = statistics.median(walls)
    if peaks:
        MAKE_PEAK[key] = int(statistics.median(peaks))


def build_once(cmd: list, **kw) -> tuple[float, int | None]:
    """The wall time of one build and the peak memory of its whole process tree.

    A build is a tree: `rustc` here is rustup's proxy, and `vyrn build` starts
    clang. On Windows the build starts suspended inside its own job object, so
    every process it starts is counted from its first instruction; the peak is
    the job's `PeakJobMemoryUsed`, the most memory the tree committed at once.
    Elsewhere it is the largest process of the tree, by `peak.c`.
    """
    if os.name != "nt":
        cmd = under_peak(cmd)
    else:
        job = _K32.CreateJobObjectW(None, None)
        kw["creationflags"] = 0x4  # CREATE_SUSPENDED
    t0 = time.perf_counter()
    proc = subprocess.Popen([str(c) for c in cmd], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, **kw)
    if os.name == "nt":
        held = _K32.AssignProcessToJobObject(wintypes.HANDLE(job), wintypes.HANDLE(int(proc._handle)))
        ctypes.windll.ntdll.NtResumeProcess(wintypes.HANDLE(int(proc._handle)))
    out, err = proc.communicate()
    wall = time.perf_counter() - t0
    if proc.returncode != 0:
        die(f"failed: {' '.join(str(c) for c in cmd)}\n{out}\n{err}")
    if os.name != "nt":
        return wall, peak_written()
    info = _JobInfo()
    ok = _K32.QueryInformationJobObject(wintypes.HANDLE(job), 9, ctypes.byref(info), ctypes.sizeof(info), None)
    _K32.CloseHandle(wintypes.HANDLE(job))
    return wall, int(info.PeakJobMemoryUsed) if held and ok else None


def source_of(contestant: str, prog: Program) -> list[Path]:
    """The source files of one contestant's entry, the one that is run first.

    The game prints one `gz` per entry and these are the files it is of. All
    Vyrn legs are built from the same files, so they carry the same figure:
    what differs between them is the backend, not the program.
    """
    if contestant in ("c", "rust", "go"):
        return [HARNESS / contestant / f"{prog.name}.{'rs' if contestant == 'rust' else contestant}"]
    if contestant in JS_RUNTIMES:
        return [HARNESS / "js" / part for part in prog.parts.get("js", [f"{prog.name}.js"])]
    return [prog.home / f"{prog.name}.vyrn", *(prog.home / part for part in prog.parts.get("vyrn", []))]


def in_repository(path: Path) -> str:
    """The path as the repository has it, for the site to link to."""
    return Path(os.path.relpath(path, ROOT)).as_posix()


def artifact_bytes(contestant: str, prog: Program) -> int:
    """The size of what one contestant ships: its executable, its module, or for node and bun its source."""
    if contestant in JS_RUNTIMES:
        return sum(path.stat().st_size for path in source_of(contestant, prog))
    if contestant in WASM:
        return wasm_file(contestant, prog, "timing").stat().st_size
    if contestant in NATIVE:
        return native_exe(contestant, prog, "timing").stat().st_size
    return exe(f"{contestant}-{prog.name}").stat().st_size


def gz_bytes(paths: list[Path]) -> int:
    """The source gzipped at level 9, in bytes. `mtime=0`, or the header would
    carry the clock and the same unchanged file would measure differently."""
    return len(gzip.compress(b"".join(path.read_bytes() for path in paths), 9, mtime=0))


def exe(name: str) -> Path:
    return BUILD / (name + (".exe" if os.name == "nt" else ""))


def stamp(prog: Program, n: int) -> Path:
    """A copy of the Vyrn program with its N `let` rewritten to `n`.

    The committed file is never touched. Exactly one line may match, and the
    line is rewritten in place, so nothing but the number can move.
    """
    src, *parts = source_of("vyrn-native", prog)
    text = src.read_text(encoding="utf-8")
    pattern = re.compile(rf"^let {re.escape(prog.n_let)} = \d+$", re.MULTILINE)
    hits = pattern.findall(text)
    if len(hits) != 1:
        die(f"{src.name}: expected one `let {prog.n_let} = <number>` line, found {len(hits)}")
    out = BUILD / "stamped" / f"{prog.name}-{n}.vyrn"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(pattern.sub(f"let {prog.n_let} = {n}", text), encoding="utf-8", newline="")
    for part in parts:
        copy = out.parent / part.relative_to(prog.home)
        copy.parent.mkdir(exist_ok=True)
        shutil.copyfile(part, copy)
    return out


def edited(text: str, number: int) -> str:
    """A Vyrn program after an edit: another number that `main` returns, because a
    function that nothing calls is not in the program, and the build of an unchanged
    program is answered from the cache."""
    changed, count = re.subn(r"(?ms)^(fn main\(\) -> Int64 \{\n.*?^    return )0$", rf"\g<1>{number}", text, count=1)
    return changed if count else text + f"\nfn edited() -> Int64 {{\n    return {number}\n}}\n"


def build_all(progs: list[Program], wanted: list[str]):
    BUILD.mkdir(parents=True, exist_ok=True)
    if any("page/itempage.mjs" in p.parts.get("js", []) for p in progs) and set(wanted) & set(JS_RUNTIMES):
        page = HARNESS / "js" / "page"
        sh([shutil.which("npm") or "npm", "ci", "--ignore-scripts"], cwd=page)
        sh(["node", "build.mjs"], cwd=page)
    for p in progs:
        print(f"  build {p.name}", flush=True)
        want = p.legs(wanted)
        if "c" in want:
            timed_sh((p.name, "c"), ["clang", *CFLAGS, "-o", exe(f"c-{p.name}"), *source_of("c", p), *CLIBS, *p.clibs])
        if "rust" in want:
            timed_sh(
                (p.name, "rust"),
                ["rustc", *RUSTFLAGS, "-o", exe(f"rust-{p.name}"), *source_of("rust", p)],
                cwd=BUILD,
            )
        if "go" in want:
            # Go's cache answers for an unchanged program too, so each build gets a copy with another number.
            src = BUILD / "stamped" / f"{p.name}.go"
            src.parent.mkdir(exist_ok=True)
            text = source_of("go", p)[0].read_text(encoding="utf-8")
            timed_sh(
                (p.name, "go"),
                ["go", "build", "-o", exe(f"go-{p.name}"), src],
                before=lambda: src.write_text(f"{text}\nvar _ = {time.time_ns()}\n", encoding="utf-8", newline=""),
            )
        for c in JS_RUNTIMES:
            if c in want:
                MAKE[(p.name, c)] = 0.0  # no build step, and 0 says so
        # The Vyrn legs. A program whose N is a `let` gets two builds: the
        # committed source (which already carries the fixture N) and a stamped
        # copy at the timing N. A program that reads stdin gets one.
        sources = {"fixture": source_of("vyrn-native", p)[0]}
        if p.n_let:
            sources["timing"] = stamp(p, p.timing_n)
            sources["rewritten-fixture"] = stamp(p, p.fixture_n)
        else:
            sources["timing"] = sources["fixture"]
        for tag, src in sources.items():
            # Only the `timing` build is the one that gets timed, so only that
            # one is what `make secs` is of.
            for c, flags in NATIVE.items():
                if c in want:
                    build_vyrn(p, c, tag, src, ["build"], [*flags, "-o", native_exe(c, p, tag)])
            # The `make secs` of `vyrn-wasm-opt` is one command: the emitter
            # and wasm-opt.
            for c, flags in (("vyrn-wasm", []), ("vyrn-wasm-opt", ["--wasm-opt"])):
                if c in want:
                    build_vyrn(p, c, tag, src, [*flags, "build"], ["--target", "wasm", "-o", wasm_file(c, p, tag)])


def build_vyrn(p: Program, contestant: str, tag: str, src: Path, before: list, after: list):
    """Builds `src`, and for the artifact that gets timed first times builds of edited copies."""
    if tag == "timing":
        copy = stamp(p, p.timing_n) if p.n_let else BUILD / "stamped" / src.name
        copy = copy.with_name(f"{p.name}-edited.vyrn")
        copy.parent.mkdir(parents=True, exist_ok=True)
        text = src.read_text(encoding="utf-8")

        def edit():
            copy.write_text(edited(text, time.time_ns() // 1000), encoding="utf-8", newline="")

        timed_sh((p.name, contestant), [vyrn_exe(), *before, copy, *after], before=edit)
    sh([vyrn_exe(), *before, src, *after])


def native_exe(contestant: str, prog: Program, tag: str) -> Path:
    return exe(f"{contestant}-{prog.name}-{tag}")


def wasm_file(contestant: str, prog: Program, tag: str) -> Path:
    return BUILD / f"{contestant}-{prog.name}-{tag}.wasm"


def command(contestant: str, prog: Program, n: int, tag: str) -> list:
    """How to invoke one contestant at size `n`.

    C, Rust, Go and the JavaScript runtimes take N on the command line; the Vyrn legs cannot, so they
    take it from the build `tag` — the source was stamped with it.
    """
    argv = [] if prog.n_let is None else [str(n)]
    if contestant in ("c", "rust", "go"):
        return [exe(f"{contestant}-{prog.name}"), *argv]
    if contestant in JS_RUNTIMES:
        return [JS_RUNTIMES[contestant], source_of(contestant, prog)[0], *argv]
    if contestant in NATIVE:
        return [native_exe(contestant, prog, tag)]
    if contestant in WASM:
        return [wasmtime_exe(), "run", wasm_file(contestant, prog, tag)]
    die(f"unknown contestant {contestant}")


# --------------------------------------------------------------------------
# verification


def norm(b: bytes) -> bytes:
    """CRLF -> LF, and one trailing newline at most.

    A native Windows build writes `\\r\\n` through the C runtime where every
    other contestant writes `\\n`. That is a line-ending artifact and not a
    difference in what the program computed.
    """
    return b.replace(b"\r\n", b"\n").rstrip(b"\n") + b"\n"


def capture(cmd: list, stdin_path: Path | None) -> bytes:
    with open(stdin_path, "rb") if stdin_path else open(os.devnull, "rb") as fh:
        r = subprocess.run([str(c) for c in cmd], stdin=fh, capture_output=True)
    if r.returncode != 0:
        die(f"nonzero exit from {' '.join(str(c) for c in cmd)}: {r.returncode}\n{r.stderr[:2000].decode(errors='replace')}")
    return r.stdout


def fasta_input(n: int) -> Path:
    """A FASTA of 10n bases on disk, for the two programs that read one.

    Written by the C fasta, which the fixture check has already proved correct
    at n = 1000 and which the cross-check proves agrees with the other four at
    the timing N. Line endings are normalized, so every contestant reads the
    same bytes whatever platform wrote them.
    """
    path = BUILD / f"fasta-{n}.txt"
    if not path.exists():
        if not exe("c-fasta").exists():
            sh(["clang", *CFLAGS, "-o", exe("c-fasta"), HARNESS / "c" / "fasta.c"])
        print(f"  generating fasta n={n} ({10 * n} bases)", flush=True)
        path.write_bytes(norm(capture([exe("c-fasta"), str(n)], None)))
    return path


def script_input(script: str, n: int) -> Path:
    """What `bench/<script> N` writes, kept under BUILD."""
    path = BUILD / f"{Path(script).stem}-{n}.txt"
    if not path.exists():
        print(f"  generating {path.name}", flush=True)
        half = path.with_suffix(".part")
        with open(half, "wb") as out:
            subprocess.run([sys.executable, str(BENCHDIR / script), str(n)], stdout=out, check=True)
        half.replace(path)
    return path


def verify(progs: list[Program], wanted: list[str]) -> dict:
    """Every contestant against the fixture, then all of them against each other."""
    report = {}
    for p in progs:
        print(f"  verify {p.name}", flush=True)
        expected = norm((BENCHDIR / p.fixture).read_bytes())
        fixture_stdin = p.stdin(True)
        want = p.legs(wanted)

        for c in want:
            got = norm(capture(command(c, p, p.fixture_n, "fixture"), fixture_stdin))
            if got != expected:
                die(f"{p.name}/{c} does not print {p.fixture} at N={p.fixture_n}\n{diff(expected, got)}")

        # The rewrite mechanism itself: the stamped copy, at the fixture N,
        # still prints the fixture. If this passes, the only thing the stamp
        # changed is the number.
        if p.n_let and "vyrn-native" in want:
            got = norm(capture(command("vyrn-native", p, p.fixture_n, "rewritten-fixture"), fixture_stdin))
            if got != expected:
                die(f"{p.name}: the stamped copy at N={p.fixture_n} does not print {p.fixture}\n{diff(expected, got)}")

        # And all of them against each other at the size that will be timed.
        timing_stdin = p.stdin(False)
        outs = {c: norm(capture(command(c, p, p.timing_n, "timing"), timing_stdin)) for c in want}
        first = want[0]
        for c in want[1:]:
            if outs[c] != outs[first]:
                die(f"{p.name}: {c} and {first} disagree at N={p.timing_n}\n{diff(outs[first], outs[c])}")
        report[p.name] = {
            "fixture": p.fixture,
            "fixture_n": p.fixture_n,
            "timing_n": p.timing_n,
            "contestants_agree": sorted(want),
            "timing_output_bytes": len(outs[first]),
        }
    return report


def diff(want: bytes, got: bytes) -> str:
    w, g = want.split(b"\n"), got.split(b"\n")
    for i in range(max(len(w), len(g))):
        a = w[i] if i < len(w) else b"<end>"
        b = g[i] if i < len(g) else b"<end>"
        if a != b:
            return f"  line {i + 1}\n  want: {a[:200]!r}\n  got:  {b[:200]!r}"
    return "  (lengths differ, no differing line)"


# --------------------------------------------------------------------------
# timing


if os.name == "nt":
    import ctypes
    from ctypes import wintypes

    class _FileTime(ctypes.Structure):
        _fields_ = [("lo", wintypes.DWORD), ("hi", wintypes.DWORD)]

    class _MemCounters(ctypes.Structure):
        _fields_ = [
            ("cb", wintypes.DWORD),
            ("PageFaultCount", wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]

    class _JobLimits(ctypes.Structure):
        _fields_ = [
            ("PerProcessUserTimeLimit", ctypes.c_int64),
            ("PerJobUserTimeLimit", ctypes.c_int64),
            ("LimitFlags", wintypes.DWORD),
            ("MinimumWorkingSetSize", ctypes.c_size_t),
            ("MaximumWorkingSetSize", ctypes.c_size_t),
            ("ActiveProcessLimit", wintypes.DWORD),
            ("Affinity", ctypes.c_size_t),
            ("PriorityClass", wintypes.DWORD),
            ("SchedulingClass", wintypes.DWORD),
        ]

    # JOBOBJECT_EXTENDED_LIMIT_INFORMATION, information class 9.
    class _JobInfo(ctypes.Structure):
        _fields_ = [
            ("Basic", _JobLimits),
            ("Io", ctypes.c_uint64 * 6),
            ("ProcessMemoryLimit", ctypes.c_size_t),
            ("JobMemoryLimit", ctypes.c_size_t),
            ("PeakProcessMemoryUsed", ctypes.c_size_t),
            ("PeakJobMemoryUsed", ctypes.c_size_t),
        ]

    _K32 = ctypes.WinDLL("kernel32")
    _K32.CreateJobObjectW.restype = wintypes.HANDLE


def under_peak(cmd: list) -> list:
    """`cmd` run by `peak.c`, which leaves its peak memory for `peak_written`."""
    tool = exe("peak")
    source = HARNESS / "peak.c"
    if not tool.is_file() or tool.stat().st_mtime < source.stat().st_mtime:
        BUILD.mkdir(parents=True, exist_ok=True)
        sh(["clang", *CFLAGS, "-o", tool, source])
    return [tool, BUILD / "peak.txt", *cmd]


def peak_written() -> int:
    return int((BUILD / "peak.txt").read_text())


def usage_of(proc: subprocess.Popen) -> tuple[float | None, int | None]:
    """The cpu time and peak resident memory of one FINISHED child on Windows.

    `GetProcessTimes` and `GetProcessMemoryInfo` on the handle
    `Popen` still holds — both stay readable after the process exits, for as
    long as a handle to it is open, which is what makes this exact per child
    rather than a sampled guess. Stdlib and ctypes only; the harness takes no
    pip dependency.
    """
    h = wintypes.HANDLE(int(proc._handle))
    created, exited, kernel, user = _FileTime(), _FileTime(), _FileTime(), _FileTime()
    cpu = None
    if ctypes.windll.kernel32.GetProcessTimes(
        h, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(kernel), ctypes.byref(user)
    ):
        ticks = ((kernel.hi << 32) | kernel.lo) + ((user.hi << 32) | user.lo)
        cpu = ticks / 1e7  # FILETIME counts 100-nanosecond intervals
    mem = _MemCounters()
    mem.cb = ctypes.sizeof(_MemCounters)
    peak = None
    if ctypes.WinDLL("psapi").GetProcessMemoryInfo(h, ctypes.byref(mem), mem.cb):
        peak = int(mem.PeakWorkingSetSize)
    return cpu, peak


PIPE_BYTES = 1 << 20


def big_pipe() -> tuple[int, int]:
    """A pipe's read and write descriptors, with a buffer of PIPE_BYTES on Windows."""
    if os.name != "nt":
        return os.pipe()
    import _winapi
    import msvcrt

    rh, wh = _winapi.CreatePipe(None, PIPE_BYTES)
    return msvcrt.open_osfhandle(rh, os.O_RDONLY), msvcrt.open_osfhandle(wh, 0)


def measure(cmd: list, stdin_path: Path | None, runs: int, told: list[dict] | None = None) -> tuple[list[float], list[float], list[int]]:
    """Whole-process wall time, cpu time and peak memory, `runs` times.

    `Popen` plus `wait` keeps the handle long enough to ask what the child
    cost. Stdout goes to a pipe of PIPE_BYTES that the runner reads and
    discards, never to the null device: the C runtime on Windows takes NUL
    for a character device and leaves a C program's stdout unbuffered, one
    write per line. A pipe at the default size cost Rust's revcomp 73 ms to
    713 ms; at 1 MB the Rust and Vyrn legs time as they did on NUL.
    `told` takes the numbers a run prints on stderr, by name.
    """
    walls: list[float] = []
    cpus: list[float] = []
    peaks: list[int] = []
    for _ in range(runs):
        r, w = big_pipe()
        with (
            open(stdin_path, "rb") if stdin_path else open(os.devnull, "rb") as fh,
            tempfile.TemporaryFile() if told is not None else open(os.devnull, "wb") as err,
        ):
            t0 = time.perf_counter()
            proc = subprocess.Popen([str(c) for c in cmd], stdin=fh, stdout=w, stderr=err)
            os.close(w)
            while os.read(r, PIPE_BYTES):
                pass
            if os.name == "nt":
                rc = proc.wait()
                walls.append(time.perf_counter() - t0)
                cpu, peak = usage_of(proc)
            else:
                _, status, used = os.wait4(proc.pid, 0)
                walls.append(time.perf_counter() - t0)
                rc = proc.returncode = os.waitstatus_to_exitcode(status)
                cpu, peak = used.ru_utime + used.ru_stime, None
            os.close(r)
            if told is not None:
                err.seek(0)
                told.append({k: int(v) for k, v in re.findall(r"(\w+) (\d+)", err.read().decode())})
        if rc != 0:
            die(f"nonzero exit while timing {' '.join(str(c) for c in cmd)}: {rc}")
        if cpu is not None:
            cpus.append(cpu)
        if peak is not None:
            peaks.append(peak)
    return walls, cpus, peaks


def peak_run(cmd: list, stdin_path: Path | None) -> int:
    """The peak memory of one more run, for a system where `measure` has none."""
    with open(stdin_path, "rb") if stdin_path else open(os.devnull, "rb") as fh:
        rc = subprocess.run(
            [str(c) for c in under_peak(cmd)], stdin=fh, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        ).returncode
    if rc != 0:
        die(f"nonzero exit while measuring the memory of {' '.join(str(c) for c in cmd)}: {rc}")
    return peak_written()


def nearest_rank(xs: list[float], p: int) -> float:
    """The value at position ceil(p/100 * n) of the n sorted `xs`; `xs` is not empty."""
    return sorted(xs)[max(1, -(-p * len(xs) // 100)) - 1]


def startup(want: list[str], runs: int) -> dict:
    """What an empty program costs each contestant, run the way that contestant runs."""
    # Under BUILD, because `vyrn build` finds the tools vyrn.von pins by walking
    # up from the source.
    tmp = Path(tempfile.mkdtemp(prefix="startup-", dir=BUILD))
    out = {}
    try:
        (tmp / "e.c").write_text("int main(void){return 0;}\n")
        (tmp / "e.rs").write_text("fn main() {}\n")
        (tmp / "e.go").write_text("package main\n\nfunc main() {}\n")
        (tmp / "e.js").write_text("\n")
        (tmp / "e.vyrn").write_text("fn main() -> Int64 {\n    return 0\n}\n")
        cmds = {}
        if "c" in want:
            sh(["clang", *CFLAGS, "-o", tmp / "e-c.exe", tmp / "e.c"])
            cmds["c"] = [tmp / "e-c.exe"]
        if "rust" in want:
            sh(["rustc", *RUSTFLAGS, "-o", tmp / "e-rs.exe", tmp / "e.rs"], cwd=tmp)
            cmds["rust"] = [tmp / "e-rs.exe"]
        if "go" in want:
            sh(["go", "build", "-o", tmp / "e-go.exe", tmp / "e.go"])
            cmds["go"] = [tmp / "e-go.exe"]
        for c, runtime in JS_RUNTIMES.items():
            if c in want:
                cmds[c] = [runtime, tmp / "e.js"]
        for c, flags in NATIVE.items():
            if c in want:
                sh([vyrn_exe(), "build", *flags, tmp / "e.vyrn", "-o", tmp / f"{c}.exe"])
                cmds[c] = [tmp / f"{c}.exe"]
        for c, flags in (("vyrn-wasm", []), ("vyrn-wasm-opt", ["--wasm-opt"])):
            if c in want:
                sh([vyrn_exe(), *flags, "build", tmp / "e.vyrn", "--target", "wasm", "-o", tmp / f"{c}.wasm"])
                cmds[c] = [wasmtime_exe(), "run", tmp / f"{c}.wasm"]
        for c, cmd in cmds.items():
            ts, _, _ = measure(cmd, None, runs)
            out[c] = {"p50_s": nearest_rank(ts, 50), "runs_s": ts}
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return out


def summarize(ts: list[float], cpus: list[float], peaks: list[int], told: list[dict], key: tuple[str, str], source: list[Path], artifact: int) -> dict:
    """One cell of the record: the wall clock first, then the four columns the
    game's own per-program pages print beside it.

    Every key is a scalar or a flat list at one depth, because the site reads
    this file by slicing it at known indentation rather than parsing it.
    """
    return {
        "p50_s": nearest_rank(ts, 50),
        "p99_s": nearest_rank(ts, 99),
        "runs_s": ts,
        "cpu_median_s": statistics.median(cpus) if cpus else None,
        "cpu_runs_s": cpus,
        "peak_bytes": max(peaks) if peaks else None,
        "make_s": MAKE.get(key),
        "make_peak_bytes": MAKE_PEAK.get(key),
        "gz_bytes": gz_bytes(source),
        "artifact_bytes": artifact,
        "source": in_repository(source[0]),
        **({f"step_{k}_ns": int(statistics.median(t[k] for t in told)) for k in told[0]} if told else {}),
    }


# --------------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--runs", type=int, default=100, help="timed runs per contestant (default 100)")
    ap.add_argument("--only", default="", help="comma-separated program names, or `server`")
    ap.add_argument("--contestants", default=",".join(CONTESTANTS))
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--skip-verify", action="store_true", help="calibration only; never for a committed record")
    ap.add_argument("--out", default="", help="where to write the JSON (default results/<date>-<host>.json)")
    args = ap.parse_args()

    if args.runs < 1:
        die("--runs must be at least 1")
    if args.runs < 100 and not args.skip_verify:
        print("run.py: note — under 100 runs p99 is the slowest run; a committed record wants 100", file=sys.stderr)

    want = [c.strip() for c in args.contestants.split(",") if c.strip()]
    for c in want:
        if c not in CONTESTANTS:
            die(f"unknown contestant {c} (known: {', '.join(CONTESTANTS)})")
    names = [n.strip() for n in args.only.split(",") if n.strip()]
    progs = [BY_NAME[n] for n in names if n != "server"] if names else PROGRAMS

    started = time.time()
    print("toolchain")
    check_vyrn_fresh()
    env = environment()
    for k in ("clang", "rustc", "go", "node", "bun"):
        print(f"  {k}: {env[k]}")
    print(f"  vyrn: {env['vyrn']['version']} @ {env['vyrn']['commit'][:12]}"
          f"{'' if env['vyrn']['worktree_clean'] else ' (dirty worktree)'}")
    print(f"  wasmtime: {env['wasmtime']['version']} (lock {env['wasmtime']['lock_sha256'][:12]})")
    print(f"  wasm-opt: {env['wasm_opt']['version']} (lock {env['wasm_opt']['lock_sha256'][:12]})")

    if not args.no_build:
        print("building")
        build_all(progs, want)
    else:
        BUILD.mkdir(parents=True, exist_ok=True)

    verification = {}
    if args.skip_verify:
        print("verification SKIPPED — this run is not a record")
    else:
        print("verifying")
        verification = verify(progs, want)

    print(f"timing ({args.runs} runs each)")
    results = {}
    for p in progs:
        stdin_path = p.stdin(False)
        row = {}
        legs = {c: command(c, p, p.timing_n, "timing") for c in p.legs(want)}
        cells = {c: ([], [], []) for c in legs}
        told = {c: [] for c in legs}
        for _ in range(args.runs):
            for c, cmd in legs.items():
                for kept, new in zip(cells[c], measure(cmd, stdin_path, 1, told[c] if p.tells else None)):
                    kept.extend(new)
        for c, (ts, cpus, peaks) in cells.items():
            peaks = peaks or [peak_run(legs[c], stdin_path)]
            row[c] = summarize(ts, cpus, peaks, told[c], (p.name, c), source_of(c, p), artifact_bytes(c, p))
            cell = row[c]
            print(f"  {p.name:<14} {c:<12} p50 {cell['p50_s'] * 1000:9.1f} ms"
                  f"  p99 {cell['p99_s'] * 1000:9.1f} ms"
                  f"  cpu {(cell['cpu_median_s'] or 0) * 1000:8.1f} ms"
                  f"  mem {(cell['peak_bytes'] or 0) // 1024:8d} KB"
                  + (f"  slowest step {cell['step_max_ns'] / 1e6:.2f} ms" if p.tells else ""), flush=True)
        results[p.name] = {"n": p.timing_n, "note": p.note, "contestants": row}

    print(f"startup (empty program, {args.runs} runs each)")
    boot = startup(want, args.runs)
    for c, v in boot.items():
        print(f"  {c:<12} p50 {v['p50_s'] * 1000:9.1f} ms", flush=True)

    served = {}
    if "server" in names or not args.only:
        import server

        rounds = min(args.runs, SERVER_RUNS)
        print(f"web server ({rounds} runs each)")
        served = server.measure(want, rounds)

    record = {
        "date": date.today().isoformat(),
        "runs": args.runs,
        "method": (
            "whole-process wall time, stdout read through a 1 MB pipe and discarded, the contestants of a program taking turns; p50 and p99 by nearest rank, "
            "the values at positions ceil(0.5 n) and ceil(0.99 n) of the n sorted runs"
        ),
        "columns": {
            "p50_s": "wall clock of the whole process, 50th percentile of the runs by nearest rank",
            "p99_s": "wall clock of the whole process, 99th percentile of the runs by nearest rank",
            "cpu_median_s": "user plus kernel time of the child, median of the runs",
            "peak_bytes": "peak working set of the child: on Windows the largest of the runs, elsewhere one more run under peak.c",
            "make_s": "wall clock of the one command that builds the timed artifact, median of 3 builds, 0 for node and bun",
            "make_peak_bytes": "the most memory the build's process tree committed at once, elsewhere than Windows its largest process, median of the 3 builds, null for node and bun",
            "gz_bytes": "the contestant's source files, gzipped together at level 9",
            "artifact_bytes": "the file the contestant ships: the executable, the .wasm module, or for node and bun the source",
            "source": "the file the contestant's entry starts in",
            "step_max_ns": "for a program that times its own steps: the slowest step of a run, median of the runs; step_p50_ns and step_p999_ns likewise",
            "server": "per contestant, the web server: answers a second over `connections` that ask, beside `silent` ones that are open and ask nothing, and the 50th and 99th percentile and the slowest of their times, medians of the runs",
            "startup": "per contestant, an empty program run as that contestant runs: p50_s by nearest rank, and runs_s",
        },
        "environment": env,
        "verification": verification,
        "startup": boot,
        "results": results,
        "server": served,
        "elapsed_s": round(time.time() - started, 1),
    }

    RESULTS.mkdir(parents=True, exist_ok=True)
    if args.out:
        out = Path(args.out)
    else:
        # The date and nothing else. This used to append the host name, which is
        # how four committed records ended up with a machine's name in their
        # file names as well as in their bodies.
        base = f"{record['date']}"
        out = RESULTS / f"{base}.json"
        k = 2
        while out.exists():
            out = RESULTS / f"{base}-run{k}.json"
            k += 1
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
