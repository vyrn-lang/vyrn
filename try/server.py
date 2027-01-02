# server.py LOAD ROUNDS SECONDS name=command..: answers a second of each server in turn, on
# one core of its own where the system can say so (Windows, Linux).
import os, socket, statistics, subprocess, sys, time

load, rounds, secs = sys.argv[1], int(sys.argv[2]), sys.argv[3]
servers = [a.split("=", 1) for a in sys.argv[4:]]
cores = os.cpu_count()


def pin(p, mask):
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes
        f = ctypes.windll.kernel32.SetProcessAffinityMask
        f.argtypes = [wintypes.HANDLE, ctypes.c_size_t]
        assert f(int(p._handle), mask)
    elif sys.platform == "linux":
        os.sched_setaffinity(p.pid, [k for k in range(cores) if mask >> k & 1])


port = 23000
print(sys.platform, cores, "cores", flush=True)
quiet = 2000 if sys.platform == "darwin" else 5000
for busy, silent in [(64, 0), (1000, 0), (64, quiet)]:
    got = {n: [] for n, _ in servers}
    late = {n: [] for n, _ in servers}
    for r in range(rounds):
        for name, cmd in servers if r % 2 == 0 else servers[::-1]:
            port += 1
            p = subprocess.Popen(cmd.replace("PORT", str(port)).split(), stdout=subprocess.DEVNULL, stderr=None if r == 0 else subprocess.DEVNULL, env=dict(os.environ, VYRN_TRY_OLD="1") if name == "OLD" else None)
            pin(p, 1)
            if sys.platform == "darwin" and silent:
                time.sleep(20)  # the ports of the last one
            for _ in range(200):
                try:
                    socket.create_connection(("127.0.0.1", port), 1).close()
                    break
                except OSError:
                    time.sleep(0.02)
            q = subprocess.Popen([load, str(port), str(busy), secs, str(silent)], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            pin(q, (1 << cores) - 2)
            try:
                out = q.communicate(timeout=60)[0]
                n, s, mid, p99, most = map(int, out.split())
                got[name].append(n / s)
                late[name].append(p99 / 1e6)
            except Exception as e:
                q.kill()
                print(name, busy, silent, repr(e)[:80], "server ended:", p.poll(), flush=True)
            p.kill()
            p.wait()
    for name, _ in servers:
        g = got[name] or [0]
        print(f"{busy:5} busy {silent:5} silent  {name:7} middle {statistics.median(g):8.0f}  best {max(g):8.0f}  p99 {statistics.median(late[name] or [0]):7.2f} ms  {[round(x) for x in g]}", flush=True)
