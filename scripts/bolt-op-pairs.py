#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
"""The op handlers' part of the profile scripts/bolt-build.sh lays the executable out by.

usage: bolt-op-pairs.py INST IN PAIRS... > handlers.fdata
       bolt-op-pairs.py --weigh PROFILE PAIRS [TESTS]
       bolt-op-pairs.py --check OUT [PATTERN...]

INST is the instrumented executable the training ran, IN the one it was made of, PAIRS the
files it wrote with BUZZS_OP_PAIRS=<file> (crates/php-vm/src/op_pairs.rs): which handler
ran after which, how often. Written is a branch profile in BOLT's fdata format: a jump from
the end of the one handler to the start of the other, for each pair. A handler's slow part,
or a handler it goes on to without an op between, is seen by neither count when BOLT cannot
count it: what the code of a handler that ran refers to is taken to run once in RARELY times.

--weigh: the branches of the counting itself taken out of the training's profiles, and its
processes made to count for what they say about an application. A
benchmark runs a few loops billions of times and would decide the order of the functions by
itself. PROFILE.<pid>.fdata of a process with less than a tenth of the distinct branches of
the broadest one, those that most processes ran (PHP's start) not counted, and its PAIRS.<pid>
are divided by LOOPS in place (what ran stays at least 1).
TESTS names the processes that served php-src's tests (a line each: scripts/train/serve.py);
the counts of one with `failed` behind it are deleted.
Tests say which code can run, not how often a program runs it, and much of it is what goes
wrong. So theirs become one profile in which a branch that ran less than ONCE times in all of
them, or less than a hundredth of the times its function did, is left out, and in which no
function counts for more than MOST.

--check: the handlers any training runs (HOT, or the patterns given) must stand in OUT's
laid-out `.text`; exit 1, naming them, when one was left where the linker had put it.
"""
import collections
import glob
import os
import re
import subprocess
import sys

# Handlers every PHP program runs, as in the symbols (v0 mangling: `Kh8_` is the operand
# kind 8, a compiled variable). Half of them were not in the profile before the pairs were.
HOT = [
    "8FetchObjKh0_Kh1_Kb0_", "7DoFcallKb0_", "6AssignKh8_Kh2_", "6ReturnKh2_Kb0_",
    "9SendVarExKh8_", "9SendValExKh1_", "14InitMethodCallKh0_", "4JmpzKh2_Kb1_",
    "3Jmp", "8FetchDimKh8_Kh1_Kh0_", "8FeFetchRKb0_", "9AssignObjKh0_Kh8_",
]
LOOPS = 1000
RARELY = 100
ONCE = 4  # each test is served twice: what one test alone runs once does not reach it
MOST = 100
# The counting itself (crates/php-vm/src/op_pairs.rs), which no other run does: not in the profile.
COUNTING = re.compile(r"op_pairs|zend_count_pair|zend_vm_get_opcode_handler")
TC = re.compile(r"zend_execute2tcI?NtB2_(.*)")
HANDLER = re.compile(r"12zend_execute(2tc|7tc_cold)")


def symbols(path):
    """{address: name} of the functions; a name BOLT gave to what it left behind is cut."""
    out = subprocess.run(["nm", path], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        f = line.split()
        if len(f) == 3 and f[1] in "tT":
            yield int(f[0], 16), f[2]


def read_handlers(path, names):
    """{name: offset of the indirect jump the handler ends in} (one through memory, the next
    op's handler, goes before one through a register, a slow path), and {name: the other
    handlers and slow parts its code refers to}."""
    at = dict(symbols(path))
    places = [a for a, n in at.items() if n in names]
    if not places:
        return {}, {}
    dis = subprocess.run(["objdump", "-d", "--no-show-raw-insn", f"--start-address={min(places)}",
                          f"--stop-address={max(places) + 4096}", path], capture_output=True, text=True, check=True).stdout
    found, refers, name, start = {}, collections.defaultdict(set), None, 0
    for line in dis.splitlines():
        if m := re.match(r"([0-9a-f]+) <(.*)>:$", line):
            start, name = int(m[1], 16), m[2] if m[2] in names else None
        elif name:
            if m := re.match(r"\s*([0-9a-f]+):\s+(?:notrack )?jmp\s+\*(.*)", line):
                offset, memory = int(m[1], 16) - start, "(" in m[2]
                if name not in found or (memory and not found[name][1]):
                    found[name] = offset, memory
            # (Not position-independent: an address is a constant.)
            for m in re.finditer(r"(?:\$0x|\bj[a-z]+\s+|\bcall\s+)([0-9a-f]{5,8})\b", line):
                to = at.get(int(m[1], 16))
                if to and to != name and HANDLER.search(to):
                    refers[name].add(to)
    return {n: o for n, (o, _) in found.items()}, refers


def profile(inst, binary, files):
    name_at = {}
    for a, n in symbols(inst):
        name_at[a] = re.sub(r"\.org\.0$", "", n)
    pairs = collections.Counter()
    for f in files:
        with open(f) as lines:
            for line in lines:
                a, b, n = line.split()
                a, b = name_at.get(int(a, 16)), name_at.get(int(b, 16))
                if a and b:
                    pairs[a, b] += int(n)
    times = collections.Counter()
    for (_, b), n in pairs.items():
        times[b] += n
    ran, new = set(times), set(times)
    leaving = {}
    # (Twice: a slow part has slow parts.)
    for _ in range(2):
        ends, refers = read_handlers(binary, new)
        leaving |= ends
        new = set()
        for a in refers:
            for b in refers[a] - ran:
                n = max(1, times[a] // RARELY)
                pairs[a, b] = n
                times[b] += n
                new.add(b)
        ran |= new
    for (a, b), n in sorted(pairs.items(), key=lambda p: -p[1]):
        print(f"1 {a}/1 {leaving.get(a, 0):x} 1 {b}/1 0 0 {n}")
    print(f"bolt-op-pairs: {len(files)} process(es), {len(ran)} handlers, {len(pairs)} pairs, "
          f"{sum(pairs.values())} ops", file=sys.stderr)
    return 0 if ran else 1


def sum_tests(files, function):
    """The profiles FILES of the tests as one, in the place of the first (see --weigh);
    `function` finds the name a line's count belongs to."""
    total = collections.Counter()
    for f in files:
        with open(f) as lines:
            for line in lines:
                row, n = line.rsplit(None, 1)
                total[row] += int(n)
    busiest = collections.Counter()
    for row, n in total.items():
        name = function(row)
        busiest[name] = max(busiest[name], n)
    with open(files[0], "w") as out:
        for row, n in total.items():
            most = busiest[function(row)]
            if n >= ONCE and n * 100 >= most:
                out.write(f"{row} {max(1, n * MOST // most) if most > MOST else n}\n")
    for f in files[1:]:
        os.remove(f)


def weigh(profiles, pairs, tests=None):
    def pid(f):
        return f[len(profiles) + 1:-len(".fdata")].rsplit(".", 1)[-1]

    def pairs_of(f):
        return glob.glob(glob.escape(f"{pairs}.{f[len(profiles) + 1:-len('.fdata')]}"))

    served, failed = set(), set()
    if tests and os.path.exists(tests):
        with open(tests) as f:
            for process, *verdict in map(str.split, f):
                (failed if verdict else served).add(process)
    lines, ran, processes = {}, collections.defaultdict(collections.Counter), collections.Counter()
    for f in glob.glob(glob.escape(profiles) + ".*.fdata"):
        if pid(f) in failed:
            for name in [f, *pairs_of(f)]:
                os.remove(name)
            continue
        with open(f) as branches:
            rows = [line for line in branches if not COUNTING.search(line)]
        with open(f, "w") as branches:
            branches.writelines(rows)
        # (The parts of the build count functions of their own each: a process is compared
        # with those of its part.)
        part = f[len(profiles) + 1:].split(".")[0]
        lines[f] = part, {hash(row.rsplit(None, 2)[0]) for row in rows}
        ran[part].update(lines[f][1])
        processes[part] += 1
    lines = {f: (part, sum(ran[part][row] * 2 <= processes[part] for row in rows)) for f, (part, rows) in lines.items()}
    of_tests = sorted(f for f in lines if pid(f) in served)
    programs = [f for f in lines if f not in of_tests]
    broadest = collections.Counter()
    for f in programs:
        broadest[lines[f][0]] = max(broadest[lines[f][0]], lines[f][1])
    loops = [f for f in programs if lines[f][1] * 10 < broadest[lines[f][0]]]
    for f in loops:
        for name in [f, *pairs_of(f)]:
            with open(name) as old:
                rows = [line.rsplit(None, 1) for line in old]
            with open(name, "w") as new:
                new.writelines(f"{row} {max(1, int(n) // LOOPS)}\n" for row, n in rows)
    if of_tests:
        # The parts of the build have functions of their own each: together they are one profile.
        sum_tests(of_tests, lambda row: row.split(None, 2)[1])
        by_part = collections.defaultdict(list)
        for f in of_tests:
            for name in pairs_of(f):
                by_part[name.rsplit(".", 1)[0]].append(name)
        for files in by_part.values():
            sum_tests(files, lambda row: row.split()[0])
    print(f"bolt-op-pairs: {len(loops)} of {len(programs)} processes ran loops: divided by {LOOPS}; "
          f"{len(of_tests)} served tests", file=sys.stderr)
    return 0 if lines else 1


def check(path, patterns):
    out = subprocess.run(["readelf", "-SW", path], capture_output=True, text=True, check=True).stdout
    m = re.search(r"\s\.text\s+\S+\s+([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)", out)
    lo = int(m[1], 16)
    hi = lo + int(m[2], 16)
    moved = [m[1] for a, n in symbols(path) if lo <= a < hi and (m := TC.search(n))]
    missing = [p for p in patterns if not any(n.startswith(p + "E") for n in moved)]
    for p in missing:
        print(f"bolt-op-pairs: {path}: the handler {p} is not in the laid-out .text", file=sys.stderr)
    if not missing:
        print(f"bolt-op-pairs: {len(moved)} handlers in the laid-out .text", file=sys.stderr)
    return 1 if missing else 0


def main():
    args = sys.argv[1:]
    if len(args) >= 2 and args[0] == "--check":
        return check(args[1], args[2:] or HOT)
    if len(args) in (3, 4) and args[0] == "--weigh":
        return weigh(*args[1:])
    if len(args) < 3 or args[0].startswith("-"):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    return profile(args[0], args[1], args[2:])


sys.exit(main())
