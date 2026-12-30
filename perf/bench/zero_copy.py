#!/usr/bin/env python3
"""The operations of zero_copy_with_tests_perf_todo.md's candidates #8-#27, C
against ours: zero_copy.php run with both binaries in turn, ROUNDS times each,
on one core; the fastest time of each operation counts. Prints a Markdown
table (nanoseconds per iteration and the ratio), a geometric mean at its end.

usage: python3 perf/bench/zero_copy.py [<php>] [--ref PHP] [--filter RX]
                                       [--rounds N] [--core N] [--opcache]
"""

import argparse
import math
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
EXTENSIONS = (
    "dom", "xml", "simplexml", "xmlreader", "xsl", "mbstring", "intl", "tokenizer",
    "mysqlnd", "mysqli",
)


def run(php, ref, args):
    cmd = ["taskset", "-c", str(args.core), php, "-n", "-d", "memory_limit=1G"]
    cmd += ["-d", f"opcache.enable_cli={int(args.opcache)}"]
    if ref:
        for ext in EXTENSIONS:
            cmd += ["-d", f"extension={ext}"]
    out = subprocess.run(
        cmd + [os.path.join(HERE, "zero_copy.php"), args.filter],
        capture_output=True, text=True, check=True,
    ).stdout
    times = {}
    for line in out.splitlines():
        parts = line.split("\t")
        if len(parts) == 3:
            times[(int(parts[0]), parts[1])] = float(parts[2])
    return times


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("php", nargs="?", default="target/release/php")
    p.add_argument("--ref", default="/usr/bin/php8.5")
    p.add_argument("--filter", default="")
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--core", type=int, default=0)
    p.add_argument("--opcache", action="store_true")
    args = p.parse_args()
    best = ({}, {})
    for _ in range(args.rounds):
        for side, php in enumerate((args.ref, args.php)):
            for key, ns in run(php, side == 0, args).items():
                best[side][key] = min(ns, best[side].get(key, math.inf))
    print("| # | Operation | C (ns) | Ours (ns) | Ours / C |")
    print("|---:|---|---:|---:|---:|")
    logs = []
    for key in best[0]:
        if key not in best[1]:
            print(f"| {key[0]} | {key[1]} | {best[0][key]:,.0f} | missing | |")
            continue
        c, ours = best[0][key], best[1][key]
        logs.append(math.log(ours / c))
        print(f"| {key[0]} | {key[1]} | {c:,.0f} | {ours:,.0f} | {ours / c:.2f}x |")
    if logs:
        print(f"| | geometric mean of {len(logs)} | | | {math.exp(sum(logs) / len(logs)):.2f}x |")


if __name__ == "__main__":
    main()
