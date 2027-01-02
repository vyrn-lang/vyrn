"""Times 15 programs built by two compilers. Usage: speed.py SECONDS MAIN NEW. Prints the
time with the first in ms, then the second as a multiple of it."""
import os, pathlib, subprocess, sys, time

here = pathlib.Path(__file__).resolve().parent
root = here.parent
seconds = float(sys.argv[1])
ways = {}
for a in sys.argv[2:]:
    at, _, shift = a.partition("+")
    ways[pathlib.Path(at).name[5:] + shift] = (str(pathlib.Path(at).resolve()), shift)
base = next(iter(ways))
out = root / "try-out"
out.mkdir(exist_ok=True)
programs = os.environ.get("TRY_ONLY", "").split() or [p.stem for p in sorted(here.glob("*.vyrn"))]
for way, (vyrn, shift) in ways.items():
    env = dict(os.environ, VYRN_STD=str(root / "std"), VYRN_WEB=str(root / "web"), HOME=str(out / ("home-" + way)))
    if shift:
        env["TRY_SHIFT"] = shift
    os.makedirs(env["HOME"], exist_ok=True)
    start = time.time()
    for p in programs:
        r = subprocess.run([vyrn, "build", str(here / (p + ".vyrn")), "-o", str(out / f"{p}-{way}.exe")], env=env, capture_output=True, text=True)
        if r.returncode:
            sys.exit(f"{p} {way}: {r.stdout}{r.stderr}")
    print(f"built {len(programs)} with {way} in {time.time() - start:.1f} s", flush=True)

best, said = {}, {}
rounds, start = 0, time.time()
while rounds < 3 or time.time() - start < seconds:
    for p in programs:
        for way in ways:
            t = time.perf_counter()
            r = subprocess.run([str(out / f"{p}-{way}.exe")], capture_output=True)
            t = time.perf_counter() - t
            best[p, way] = min(best.get((p, way), 1e9), t)
            if said.setdefault(p, (r.returncode, r.stdout)) != (r.returncode, r.stdout):
                sys.exit(f"{p} {way} prints something else, exit {r.returncode}: {r.stderr[:300]}")
    rounds += 1
print("rounds", rounds)
print(f"{'program':14}{base:>10}" + "".join(f"{w:>8}" for w in list(ways)[1:]))
mean = {w: 1.0 for w in ways}
for p in programs:
    row = {w: best[p, w] / best[p, base] for w in ways}
    for w in ways:
        mean[w] *= row[w] ** (1 / len(programs))
    print(f"{p:14}{best[p, base] * 1000:10.0f}" + "".join(f"{row[w]:8.2f}" for w in list(ways)[1:]))
print(f"{'mean':24}" + "".join(f"{mean[w]:8.3f}" for w in list(ways)[1:]))
