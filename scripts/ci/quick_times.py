"""The processor time of programs built three ways, for `quick.sh`: DIR PROGRAMS."""
import math
import resource
import subprocess
import sys

out, programs = sys.argv[1], sys.argv[2:]
kinds = ["clang", "own", "proofs"]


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
logs = []
print("time: program, clang's ms with every check, own / clang, proofs / clang")
for p in programs:
    own, proofs = (best[p, k] / best[p, "clang"] for k in kinds[1:])
    logs.append(math.log(own))
    print(f"time: {p:13} {best[p, 'clang'] * 1000:5.0f} {own:5.2f} {proofs:5.2f}")
print(f"time: mean {math.exp(sum(logs) / len(logs)):.3f}")
