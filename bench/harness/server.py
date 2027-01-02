#!/usr/bin/env python3
"""The web server benchmark: answers a second, and how long an answer takes.

    python server.py            # a short trial, printed
    python run.py               # the record, which has this as `server`

`go/load.go` keeps CONNECTIONS connections open to one server at a time, asks
again as soon as an answer is complete, and times each answer. The servers take
turns. The load program runs on the same machine as the server and takes part
of its cores, so the numbers compare these servers with each other and are not
what a server alone on a machine gives. Vyrn, node and Bun answer on one
thread, Go on all cores.
"""

from __future__ import annotations

import json
import socket
import statistics
import subprocess
import sys
import time
import urllib.request

import run

CONNECTIONS = 64
SILENT = 5000      # open beside them and asking nothing, as most of a server's are
SECONDS = 3
SOURCES = {
    "go": run.HARNESS / "go" / "itemserver.go",
    "js": run.HARNESS / "js" / "itemserver.node.js",
    "bun": run.HARNESS / "js" / "itemserver.bun.js",
    "vyrn-native": run.HARNESS / "vyrn" / "itemserver.vyrn",
}
CONTESTANTS = list(SOURCES)


def build(want: list[str]) -> dict[str, list]:
    """Each server's command, to which its port is added."""
    run.BUILD.mkdir(parents=True, exist_ok=True)
    run.sh(["go", "build", "-o", run.exe("load"), run.HARNESS / "go" / "load.go"])
    if "go" in want:
        run.sh(["go", "build", "-o", run.exe("go-itemserver"), SOURCES["go"]])
    if "vyrn-native" in want:
        run.sh([run.vyrn_exe(), "build", SOURCES["vyrn-native"], "-o", run.exe("vyrn-itemserver")])
    return {
        "go": [run.exe("go-itemserver")],
        "js": ["node", SOURCES["js"]],
        "bun": ["bun", SOURCES["bun"]],
        "vyrn-native": [run.exe("vyrn-itemserver"), "--port"],
    }


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def first_answer(port: int, proc: subprocess.Popen) -> dict:
    """What the server says about one item, once it listens."""
    for _ in range(200):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/items/42", timeout=5) as r:
                return json.load(r)
        except OSError:
            if proc.poll() is not None:
                break
            time.sleep(0.05)
    run.die(f"no answer from {proc.args}")


def once(command: list) -> tuple[dict, list[int], int | None]:
    """One server started, asked and stopped: its answer, what the load program
    printed, and the server's peak memory where the system tells it."""
    port = free_port()
    proc = subprocess.Popen([str(c) for c in [*command, port]], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    peak = None
    try:
        answer = first_answer(port, proc)
        load = run.sh([run.exe("load"), port, CONNECTIONS, SECONDS, SILENT]).stdout.split()
        if run.os.name == "nt":
            _, peak = run.usage_of(proc)
        else:
            status = run.Path(f"/proc/{proc.pid}/status")
            if status.exists():
                peak = int(run.re.search(r"VmHWM:\s+(\d+)", status.read_text())[1]) * 1024
    finally:
        proc.kill()
        proc.wait()
    return answer, [int(n) for n in load], peak


def measure(want: list[str], runs: int) -> dict:
    want = [c for c in CONTESTANTS if c in want]
    if not want:
        return {}
    commands = build(want)
    if run.os.name != "nt":
        # Each connection is an open file, in the server and in the load program.
        import resource

        _, most = resource.getrlimit(resource.RLIMIT_NOFILE)
        resource.setrlimit(resource.RLIMIT_NOFILE, (most, most))
    kept: dict[str, list] = {c: [] for c in want}
    said = None
    for _ in range(runs):
        for c in want:
            answer, load, peak = once(commands[c])
            said = said or answer
            if answer != said:
                run.die(f"server: {c} answers {answer}, {want[0]} {said}")
            kept[c].append((load, peak))
    out = {}
    for c, rows in kept.items():
        rates = [count / seconds for (count, seconds, *_), _ in rows]
        peaks = [peak for _, peak in rows if peak]
        out[c] = {
            "answers_per_s": round(statistics.median(rates)),
            "runs_answers_per_s": [round(r) for r in rates],
            **{f"answer_{name}_ns": int(statistics.median(load[2 + i] for load, _ in rows)) for i, name in enumerate(("p50", "p99", "max"))},
            "peak_bytes": max(peaks) if peaks else None,
            "source": run.in_repository(SOURCES[c]),
        }
        cell = out[c]
        print(
            f"  server         {c:<12} {cell['answers_per_s']:8d} answers a second"
            f"  p50 {cell['answer_p50_ns'] / 1e6:.2f} ms  p99 {cell['answer_p99_ns'] / 1e6:.2f} ms"
            f"  slowest {cell['answer_max_ns'] / 1e6:.2f} ms  mem {(cell['peak_bytes'] or 0) // 1024} KB",
            flush=True,
        )
    return {"connections": CONNECTIONS, "silent": SILENT, "seconds": SECONDS, "contestants": out}


if __name__ == "__main__":
    measure(CONTESTANTS, int(sys.argv[1]) if len(sys.argv) > 1 else 3)
