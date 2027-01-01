"""Times 15 programs built by clang and by Vyrn's own generator, with proved checks left out
in both. Usage: speed.py VYRN SECONDS. Prints the time with clang in ms, then the others as
a multiple of it."""
import os, pathlib, shutil, subprocess, sys, time

here = pathlib.Path(__file__).resolve().parent
root = here.parent
vyrn, seconds = str(pathlib.Path(sys.argv[1]).resolve()), float(sys.argv[2])
out = root / "try-out"
out.mkdir(exist_ok=True)
wide = out / "std"
if wide.exists():
    shutil.rmtree(wide)
shutil.copytree(root / "std", wide)
mem = wide / "runtime" / "memory.vyrn"
text = mem.read_bytes()
for name, a, b in [(b"Addr", b"Int32", b"Int64"), (b"UAddr", b"UInt32", b"UInt64")]:
    line = b"export type " + name + b" = "
    assert line + a in text
    text = text.replace(line + a, line + b)
mem.write_bytes(text)

ways = {"clang": [], "own32": ["--quick"], "own64": ["--quick"]}
programs = [p.stem for p in sorted(here.glob("*.vyrn"))]
for way, flags in ways.items():
    env = dict(os.environ, VYRN_STD=str(wide if way == "own64" else root / "std"), VYRN_WEB=str(root / "web"))
    env["TRY_PROVED"] = "1"
    start = time.time()
    for p in programs:
        r = subprocess.run([vyrn, "build", *flags, str(here / (p + ".vyrn")), "-o", str(out / f"{p}-{way}.exe")], env=env, capture_output=True, text=True)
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
print(f"{'program':14}{'clang ms':>9}" + "".join(f"{w:>8}" for w in list(ways)[1:]))
mean = {w: 1.0 for w in ways}
for p in programs:
    row = {w: best[p, w] / best[p, "clang"] for w in ways}
    for w in ways:
        mean[w] *= row[w] ** (1 / len(programs))
    print(f"{p:14}{best[p, 'clang'] * 1000:9.0f}" + "".join(f"{row[w]:8.2f}" for w in list(ways)[1:]))
print(f"{'mean':23}" + "".join(f"{mean[w]:8.3f}" for w in list(ways)[1:]))
