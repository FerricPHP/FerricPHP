#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
"""The op handlers' part of the profile scripts/bolt-build.sh lays the executable out by.

usage: bolt-op-pairs.py INST IN PAIRS... > handlers.fdata
       bolt-op-pairs.py --weigh PROFILE PAIRS
       bolt-op-pairs.py --check OUT [PATTERN...]

INST is the instrumented executable the training ran, IN the one it was made of, PAIRS the
files it wrote with BUZZS_OP_PAIRS=<file> (crates/php-vm/src/op_pairs.rs): which handler
ran after which, how often. Written is a branch profile in BOLT's fdata format: a jump from
the end of the one handler to the start of the other, for each pair.

--weigh: the branches of the counting itself taken out of the training's profiles, and its
processes made to count for what they say about an application. A
benchmark runs a few loops billions of times and would decide the order of the functions by
itself. PROFILE.<pid>.fdata of a process with less than half the distinct branches of the
broadest one, and its PAIRS.<pid>, are divided by LOOPS in place (what ran stays at least 1).

--check: the handlers any training runs (HOT, or the patterns given) must stand in OUT's
laid-out `.text`; exit 1, naming them, when one was left where the linker had put it.
"""
import collections
import glob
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
# The counting itself (crates/php-vm/src/op_pairs.rs), which no other run does: not in the profile.
COUNTING = re.compile(r"op_pairs|zend_count_pair|zend_vm_get_opcode_handler")
TC = re.compile(r"zend_execute2tcI?NtB2_(.*)")


def symbols(path):
    """{address: name} of the functions; a name BOLT gave to what it left behind is cut."""
    out = subprocess.run(["nm", path], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        f = line.split()
        if len(f) == 3 and f[1] in "tT":
            yield int(f[0], 16), f[2]


def leaving_jumps(path, names):
    """{name: offset of the indirect jump the handler ends in}; one through memory (the
    next op's handler) goes before one through a register (a slow path)."""
    at = {n: a for a, n in symbols(path) if n in names}
    if not at:
        return {}
    lo, hi = min(at.values()), max(at.values()) + 4096
    dis = subprocess.run(["objdump", "-d", "--no-show-raw-insn", f"--start-address={lo}",
                          f"--stop-address={hi}", path], capture_output=True, text=True, check=True).stdout
    found, name = {}, None
    for line in dis.splitlines():
        if m := re.match(r"([0-9a-f]+) <(.*)>:$", line):
            name = m[2] if m[2] in names else None
        elif name and (m := re.match(r"\s*([0-9a-f]+):\s+(?:notrack )?jmp\s+\*(.*)", line)):
            offset, memory = int(m[1], 16) - at[name], "(" in m[2]
            if name not in found or (memory and not found[name][1]):
                found[name] = offset, memory
    return {n: o for n, (o, _) in found.items()}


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
    leaving = leaving_jumps(binary, {a for a, _ in pairs})
    for (a, b), n in sorted(pairs.items(), key=lambda p: -p[1]):
        print(f"1 {a}/1 {leaving.get(a, 0):x} 1 {b}/1 0 0 {n}")
    ran = {b for _, b in pairs}
    print(f"bolt-op-pairs: {len(files)} process(es), {len(ran)} handlers, {len(pairs)} pairs, "
          f"{sum(pairs.values())} ops", file=sys.stderr)
    return 0 if ran else 1


def weigh(profiles, pairs):
    lines = {}
    for f in glob.glob(glob.escape(profiles) + ".*.fdata"):
        with open(f) as branches:
            lines[f] = [line for line in branches if not COUNTING.search(line)]
        with open(f, "w") as branches:
            branches.writelines(lines[f])
    broadest = max(map(len, lines.values()), default=0)
    loops = [f for f, l in lines.items() if len(l) * 2 < broadest]
    for f in loops:
        pid = f[len(profiles) + 1:-len(".fdata")]
        for name in [f, *glob.glob(glob.escape(f"{pairs}.{pid}"))]:
            with open(name) as old:
                rows = [line.rsplit(None, 1) for line in old]
            with open(name, "w") as new:
                new.writelines(f"{row} {max(1, int(n) // LOOPS)}\n" for row, n in rows)
    print(f"bolt-op-pairs: {len(loops)} of {len(lines)} processes ran loops: divided by {LOOPS}", file=sys.stderr)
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
    if len(args) == 3 and args[0] == "--weigh":
        return weigh(args[1], args[2])
    if len(args) < 3 or args[0].startswith("-"):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    return profile(args[0], args[1], args[2:])


sys.exit(main())
