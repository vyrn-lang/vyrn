#!/usr/bin/env python3
"""Writes the lines that `measurements` reads: a station's name, `;`, a temperature.

    python measurements.py 1000 > ../examples/measurements.stdin

The same count gives the same bytes. 400 stations, each with a mean of its own.
"""

import random
import sys

SYLLABLES = "ka lo mi ren ta vi sol da ne bru or el pa si ton gar hu li mar es".split()


def lines(count: int):
    rng = random.Random(1)
    names: list[str] = []
    while len(names) < 400:
        name = "".join(rng.choice(SYLLABLES) for _ in range(rng.randint(2, 5))).capitalize()
        if name not in names:
            names.append(name)
    means = [rng.uniform(-10, 30) for _ in names]
    for _ in range(count):
        k = int(rng.random() * 400)
        tenths = round((means[k] + (rng.random() + rng.random() + rng.random() - 1.5) * 20) * 10)
        yield f"{names[k]};{'-' if tenths < 0 else ''}{abs(tenths) // 10}.{abs(tenths) % 10}\n"


if __name__ == "__main__":
    sys.stdout.reconfigure(newline="\n")
    sys.stdout.writelines(lines(int(sys.argv[1])))
