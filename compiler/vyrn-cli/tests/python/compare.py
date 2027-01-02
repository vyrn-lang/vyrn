"""Asks std and Python the same questions, on random input, and prints where they differ.

    python3 compare.py SEED COUNT COMMAND..

COMMAND runs `answers.vyrn`. COUNT is how many questions of each kind it gets. What
Python answers differently on purpose stands at the kind, as a question that is not asked.
"""
import base64
import calendar
import datetime
import decimal
import email.utils
import hashlib
import hmac
import json
import math
import random
import struct
import subprocess
import sys
import urllib.parse
import zlib
import gzip
from fractions import Fraction

seed, count, command = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3:]
rng = random.Random(seed)
sys.set_int_max_str_digits(0)
decimal.getcontext().prec = 2000
asked = []


def ask(what, args, want):
    asked.append((what, [a if isinstance(a, bytes) else a.encode() for a in args], want))


def size(most=300):
    """Small ones most often, and those at the edges of a block."""
    return rng.choice([0, 1, 2, 55, 56, 63, 64, 65, rng.randrange(20), rng.randrange(most)])


def some_bytes(most=300):
    return rng.randbytes(size(most))


def some_text(most=40, high=True):
    def one():
        kind = rng.randrange(8 if high else 5)
        if kind < 5:
            return chr(rng.randrange(32, 127))
        if kind == 5:
            return chr(rng.randrange(0, 32))
        if kind == 6:
            return chr(rng.randrange(128, 0x800))
        c = rng.randrange(0x800, 0x110000)
        return chr(c if not 0xD800 <= c < 0xE000 else 0xFFFD)

    return "".join(one() for _ in range(rng.randrange(most)))


def digits(n):
    return "".join(rng.choice("0123456789") for _ in range(n))


def some_int():
    edge = rng.choice([0, 1, 2**31, 2**32, 2**53, 2**63, 2**64, 10**18, 10**19])
    n = rng.choice([edge + rng.randrange(-2, 3), rng.randrange(1000), rng.randrange(2**66)])
    return rng.choice([n, -n])


def some_float():
    kind = rng.randrange(6)
    if kind == 0:
        return struct.unpack("<d", rng.randbytes(8))[0]
    if kind == 1:
        return float(rng.randrange(-1000, 1000))
    if kind == 2:
        return rng.randrange(-10**6, 10**6) / 1000
    if kind == 3:
        return math.ldexp(1, rng.randrange(-1074, 1024)) * rng.choice([1, -1])
    if kind == 4:
        return rng.choice([0.0, -0.0, 5e-324, 2.2250738585072014e-308, 1.7976931348623157e308])
    return rng.uniform(-1, 1)


def float_text():
    kind = rng.randrange(5)
    if kind == 0:
        return repr(some_float())
    if kind == 1:
        return digits(rng.randrange(1, 25)) + "." + digits(rng.randrange(1, 25))
    if kind == 2:
        return f"{rng.choice(['', '-'])}{digits(rng.randrange(1, 20))}e{rng.randrange(-340, 320)}"
    if kind == 3:
        # Between two floats that are neighbours, and just beside the middle.
        x = abs(some_float())
        if not math.isfinite(x) or x > 1e300 or x < 1e-300:
            x = 1.5
        middle = (Fraction(x) + Fraction(math.nextafter(x, math.inf))) / 2
        text = format(decimal.Decimal(middle.numerator) / middle.denominator, "f")
        return text + rng.choice(["", "0001"] if "." in text else ["", ".0001"])
    return f"{digits(1)}.{digits(17)}e{rng.randrange(-40, 40)}"


def whole(text, low, high):
    n = int(text)
    return str(n) if low <= n <= high else "none"


def same_float(pack):
    """The answer is a text that reads back as the same float, and no longer than Python's."""

    def check(want, got):
        if math.isnan(want):
            return got == "nan" or got == "NaN"
        try:
            back = float(got)
        except ValueError:
            return False
        if pack == "<f":
            back = struct.unpack(pack, struct.pack(pack, back))[0]
        figures = lambda s: len(s.lower().split("e")[0].replace(".", "").replace("-", "").strip("0"))
        short = pack == "<f" or figures(got) <= figures(repr(want))
        return struct.pack("<d", back) == struct.pack("<d", want) and short

    return check


def nearest32(text):
    """The Float32 nearest to `text`, rounded once."""
    exact = Fraction(text)
    near = struct.unpack("<f", struct.pack("<f", max(-3.4028234663852886e38, min(3.4028234663852886e38, float(text)))))[0]
    bits = struct.unpack("<i", struct.pack("<f", abs(near)))[0]
    best = None
    for b in range(max(bits - 2, 0), min(bits + 3, 0x7F800000)):
        x = struct.unpack("<f", struct.pack("<i", b))[0]
        off = abs(Fraction(x) - abs(exact))
        if best is None or off < best[0] or off == best[0] and b % 2 == 0:
            best = (off, x)
    if abs(exact) >= Fraction(2**128 - 2**103):
        return -math.inf if exact < 0 else math.inf
    return math.copysign(best[1], -1 if text.startswith("-") else 1)


def floats(a, b):
    def quotient():
        if b == 0:
            return math.nan if a == 0 or math.isnan(a) else math.copysign(math.inf, a) * math.copysign(1, b)
        return a / b

    numbers = [a + b, a - b, a * b, quotient()]

    def check(_, got):
        parts = got.split(" ")
        right = all(same_float("<d")(w, g) for w, g in zip(numbers, parts))
        return right and parts[4:] == [str(a < b).lower(), str(a == b).lower()]

    return (numbers, check)


def cut(a, b):
    """`a / b` and `a % b`, rounded to zero as std's are."""
    q = abs(a) // abs(b) * (1 if (a < 0) == (b < 0) else -1)
    return q, a - q * b


def bigs():
    a, b = (int(rng.choice(["", "-"]) + "1" + digits(size(200))) for _ in range(2))
    if rng.randrange(4) == 0:
        a = b * rng.randrange(1, 10**9) + rng.randrange(-1, 2)
    q, r = cut(a, b)
    ask("bigs", [str(a), str(b)], f"{a} {a + b} {a - b} {a * b} {q} {r} {str(a < b).lower()} {str(a == b).lower()}")


def decimals():
    def one():
        t = digits(rng.randrange(1, 30))
        return rng.choice(["", "-"]) + (t + "." + digits(rng.randrange(1, 30)) if rng.randrange(3) else t)

    a, b, places = one(), one(), rng.randrange(0, 20)
    x, y = decimal.Decimal(a), decimal.Decimal(b)
    if y == 0:
        return
    step = decimal.Decimal(1).scaleb(-places)
    round_ = lambda v: v.quantize(step, decimal.ROUND_HALF_EVEN)
    # More places than any quotient here needs to be told from a tie.
    numbers = [x + y, x - y, x * y, None, round_(x), round_(x / y)]

    def check(_, got):
        parts = got.split(" ")
        if parts[3] != str(x < y).lower():
            return False
        return all(w is None or decimal.Decimal(g) == w for w, g in zip(numbers, parts))

    ask("decimals", [a, b, str(places)], (numbers, check))


def json_text(depth=0):
    kind = rng.randrange(5 if depth > 3 else 7)
    space = rng.choice(["", "", " ", "\n\t"])
    if kind == 0:
        t = rng.choice(["true", "false", "null"])
    elif kind == 1:
        t = str(some_int())
    elif kind == 2:
        t = rng.choice([repr(some_float()), digits(3) + "." + digits(5), "1E+5", "-0", "-0.0"])
    elif kind < 5:
        t = json.dumps(some_text(12), ensure_ascii=rng.choice([True, False]))
    elif kind == 5:
        t = "[" + ",".join(json_text(depth + 1) for _ in range(rng.randrange(4))) + "]"
    else:
        keys = [json.dumps(f"k{i}" + some_text(4)) for i in range(rng.randrange(4))]
        t = "{" + ",".join(k + space + ":" + json_text(depth + 1) for k in keys) + "}"
    return space + t + space


def refuse(_):
    raise ValueError("no JSON")


def once(pairs):
    """std refuses a key that an object has twice."""
    if len(dict(pairs)) < len(pairs):
        raise ValueError("a key twice")
    return dict(pairs)


def json_one():
    text = json_text()
    if rng.randrange(3) == 0 and text:
        # One mark less, more or other.
        at = rng.randrange(len(text))
        text = text[:at] + rng.choice(["", rng.choice('{}[]",:0-.eE\\ut \n\x01')]) + text[at + 1 :]


    def exact(number):
        figures, _, power = number.lower().partition("e")
        # A power of ten of a million digits is told by its text.
        return Fraction(number) if abs(int(power or 0)) < 5000 else (Fraction(figures), int(power))

    read = lambda t: json.loads(t, parse_float=exact, parse_int=exact, parse_constant=refuse, object_pairs_hook=once)
    try:
        want = read(text)
    except (ValueError, ZeroDivisionError):
        want = None
        if text.strip(" \t\r\n") != "null":
            return ask("json", [text], "none")

    def check(_, got):
        try:
            return got != "none" and read(got) == want
        except ValueError:
            return False

    # A half of a surrogate pair alone is no text of Vyrn's, and both halves of one are.
    if any(0xD800 <= ord(c) < 0xE000 for c in str(want)) or "\\ud" in str(want):
        return
    ask("json", [text], (want, check))


def dates():
    # From year 1 to 9999, which is what Python has.
    ms = rng.choice([rng.randrange(-62135596800000, 253402300800000), rng.randrange(2**41)])
    t = datetime.datetime(1970, 1, 1) + datetime.timedelta(milliseconds=ms)
    iso = t.strftime("%Y").rjust(4, "0") + t.strftime("-%m-%dT%H:%M:%S.") + f"{t.microsecond // 1000:03}Z"
    names = "Mon Tue Wed Thu Fri Sat Sun".split(), "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()
    http = f"{names[0][t.weekday()]}, {t.day:02} {names[1][t.month - 1]} {t.year:04} {t:%H:%M:%S} GMT"

    def check(_, got):
        a, b, day = got.split("|")
        return a in (iso, iso.replace(".000Z", "Z")) and b == http and int(day) % 7 == (t.weekday() + 1) % 7

    ask("date", [str(ms)], ((iso, http), check))
    ask("http", [http], str(ms // 1000 * 1000))
    minutes = rng.randrange(-14 * 60, 14 * 60)
    zone = f"{'-' if minutes < 0 else '+'}{abs(minutes) // 60:02}:{abs(minutes) % 60:02}"
    ask("iso", [iso[:-1] + zone], str(ms - minutes * 60000))
    # A day that the month may not have.
    y, m, d = rng.randrange(1, 9999), rng.randrange(0, 14), rng.randrange(0, 33)
    real = 1 <= m <= 12 and 1 <= d <= calendar.monthrange(y, m)[1]
    want = str(calendar.timegm((y, m, d, 0, 0, 0)) * 1000) if real else "none"
    ask("iso", [f"{y:04}-{m:02}-{d:02}T00:00:00Z"], want)


def zones(names):
    from zoneinfo import ZoneInfo

    name = rng.choice(names)
    # Up to 2020: the rules after it differ between releases of the time zone data.
    at = rng.randrange(0, 1577836800)
    t = datetime.datetime.fromtimestamp(at, ZoneInfo(name))
    ask("zone", [str(at * 1000), name], f"{int(t.utcoffset().total_seconds())} {t.tzname()}")


def encodings():
    b, t = some_bytes(), some_text()
    ask("base64Url", [b], base64.urlsafe_b64encode(b).rstrip(b"="))
    ask("base64Decode", [base64.b64encode(b)], b)
    ask("hexDecode", [b.hex()], b)
    ask("urlEncode", [t], urllib.parse.quote(t, safe="-_.~"))
    ask("urlDecode", [urllib.parse.quote(t, safe="")], t)
    broken = bytearray(t.encode())
    for _ in range(rng.randrange(3)):
        if broken:
            broken[rng.randrange(len(broken))] = rng.randrange(256)
    try:
        bytes(broken).decode()
        valid = "true"
    except UnicodeDecodeError:
        valid = "false"
    if bytes(broken) != b"none":
        ask("utf8", [bytes(broken)], valid)


def hashes():
    b, key = some_bytes(5000), some_bytes()
    ask("sha1", [b], hashlib.sha1(b).digest())
    ask("sha256", [b], hashlib.sha256(b).digest())
    ask("hmac1", [key, b], hmac.new(key, b, "sha1").digest())
    ask("hmac256", [key, b], hmac.new(key, b, "sha256").digest())
    ask("crc32", [b], str(zlib.crc32(b)))


def packed():
    words = [some_bytes(20) for _ in range(1 + rng.randrange(5))]
    b = rng.choice([some_bytes(3000), b"".join(rng.choice(words) for _ in range(rng.randrange(400)))])
    raw = zlib.compressobj(rng.randrange(10), zlib.DEFLATED, -15, strategy=rng.choice([0, 1, 2, 3, 4]))
    ask("inflate", [raw.compress(b) + raw.flush()], b)
    ask("gunzip", [gzip.compress(b, rng.randrange(10))], b)
    ask("gzip", [b], (b, lambda w, got: gzip.decompress(got) == w))
    ask("deflate", [b], (b, lambda w, got: zlib.decompress(got, -15) == w))


def numbers():
    n = some_int()
    ask("int", [str(n)], whole(str(n), -(2**63), 2**63 - 1))
    ask("uint", [str(abs(n))], whole(str(abs(n)), 0, 2**64 - 1))
    t = float_text()
    if "nan" not in t and "inf" not in t:
        ask("float", [t], (float(t), same_float("<d")))
        ask("float32", [t], (nearest32(t), same_float("<f")))
    a, b = some_float(), rng.choice([some_float(), some_float()])
    if math.isfinite(a) and math.isfinite(b):
        ask("floats", [repr(a), repr(b)], floats(a, b))


try:
    from zoneinfo import available_timezones

    places = sorted(n for n in available_timezones() if "/" in n and n.split("/")[0] in ("Europe", "America", "Asia"))
except ImportError:
    places = []
for _ in range(count):
    for make in [numbers, bigs, decimals, json_one, dates, encodings, hashes, packed]:
        make()
    if places:
        zones(places)

lines = "".join(" ".join([what] + [a.hex() for a in args]) + "\n" for what, args, _ in asked)
ran = subprocess.run(command, input=lines.encode(), capture_output=True)
answers = ran.stdout.decode().splitlines()
wrong = {}
for (what, args, want), got in zip(asked, answers):
    got = bytes.fromhex(got)
    if isinstance(want, tuple):
        value, check = want
        if what not in ("gzip", "deflate"):
            got = got.decode()
        right = check(value, got)
        want = value
    else:
        right = got == (want if isinstance(want, bytes) else want.encode())
    if not right:
        wrong.setdefault(what, []).append((args, want, got))
for what, all_ in sorted(wrong.items()):
    all_.sort(key=lambda w: sum(map(len, w[0])))
    print(f"{what}: {len(all_)} differ, the shortest:")
    for args, want, got in all_[:3]:
        print(f"    {args}\n      Python {str(want)[:300]!r}\n      std    {str(got)[:300]!r}")
if ran.returncode or len(answers) != len(asked):
    print(f"it ended with {ran.returncode} after {len(answers)} of {len(asked)}: {ran.stderr.decode()[:500]}")
    print(f"    {asked[min(len(answers), len(asked) - 1)][:2]}")
    sys.exit(1)
print(f"{len(asked)} questions, seed {seed}")
sys.exit(1 if wrong else 0)
