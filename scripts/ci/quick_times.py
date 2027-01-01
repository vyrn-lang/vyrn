"""The processor time of programs built four ways, for `quick.sh`: DIR PROGRAMS."""
import math
import resource
import subprocess
import sys

out, programs = sys.argv[1], sys.argv[2:]
kinds = ["clang", "own", "wide", "proofs"]


def took(name):
    a = resource.getrusage(resource.RUSAGE_CHILDREN)
    subprocess.run([f"{out}/{name}"], stdout=subprocess.DEVNULL, check=True)
    b = resource.getrusage(resource.RUSAGE_CHILDREN)
    return b.ru_utime + b.ru_stime - a.ru_utime - a.ru_stime


best = {}
for _ in range(5):
    for p in programs:
        for k in kinds:
            best[p, k] = min(best.get((p, k), 9e9), took(f"{p}-{k}"))
print("time: program, clang's ms with every check, against it: " + ", ".join(kinds[1:]))
logs = dict.fromkeys(kinds[1:], 0)
for p in programs:
    line = f"time: {p:13} {best[p, 'clang'] * 1000:5.0f}"
    for k in logs:
        by = best[p, k] / best[p, "clang"]
        logs[k] += math.log(by)
        line += f" {by:5.2f}"
    print(line)
print("time: mean", *(f"{math.exp(x / len(programs)):.3f}" for x in logs.values()))
