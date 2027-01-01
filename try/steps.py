"""Times several builds of vyrn and bun in random order: ten checks, two tests, fmt of ten files."""
import os, random, statistics, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, "bench/harness")
import run
bins = {Path(b).stem: [str(Path(b).resolve())] for b in sys.argv[2:]}
rounds = int(sys.argv[1])
at = Path("try/work").resolve(); at.mkdir(exist_ok=True)
progs = run.PROGRAMS[:10]
names = [getattr(p, "name", None) or p.id for p in progs]
ext = {"vyrn": ".vyrn", "js": ".js"}
find = {(l, n): next(Path("examples" if l == "vyrn" else "bench").rglob(n + ext[l])) for l in ext for n in names}
src = {k: p.read_text(encoding="utf-8") for k, p in find.items()}
tests = {"vyrn": Path("site/guide/tests.vyrn").read_text(encoding="utf-8"), "js": Path("bench/harness/tests/clamp.test.js").read_text(encoding="utf-8")}
def timed(cmd):
    t = time.perf_counter(); r = subprocess.run(cmd, stdout=-3, stderr=-3); d = (time.perf_counter() - t) * 1000
    assert r.returncode == 0, cmd
    return d
T = {}
def one(who, task):
    lang = "js" if who == "bun" else "vyrn"; n = random.randrange(10**9)
    if task == "test":
        f = at / ("clamp.test.js" if lang == "js" else "tests.vyrn")
        f.write_text(tests[lang] + (f"\nconst q{n} = 1;\n" if lang == "js" else f"\nfn q{n}() -> Int64 {{ return 1 }}\n"), encoding="utf-8", newline="\n")
        return timed(["bun", "test", str(f)] if lang == "js" else bins[who] + ["test", str(f)])
    f = at / (task + ext[lang])
    f.write_text(src[lang, task] + (f"\nfunction q{n}() {{ return 1; }}\n" if lang == "js" else f"\nfn q{n}() -> Int64 {{ return 1 }}\n"), encoding="utf-8", newline="\n")
    return timed(["bun", "check", "--allowJs", "--checkJs", "--noEmit", "--strict", "false", "bench/harness/tests/node.d.ts", str(f)] if lang == "js" else bins[who] + ["check", str(f)])
jobs = [(w, t) for w in [*bins, "bun"] for t in [*names, "test"]]
for j in jobs: one(*j)
time.sleep(5)
for r in range(rounds + 1):
    random.shuffle(jobs)
    for j in jobs:
        d = one(*j)
        if r: T.setdefault(j, []).append(d)
who = [*bins, "bun"]
print("".ljust(16), *[w.rjust(9) for w in who])
for t in [*names, "test"]: print(t.ljust(16), *[f"{statistics.median(T[w, t]):9.2f}" for w in who])
print("ten checks".ljust(16), *[f"{sum(statistics.median(T[w, t]) for t in names):9.2f}" for w in who])
