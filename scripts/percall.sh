#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# percall.sh NAME 'SETUP' 'CALL' [N]
#
# User-space instructions per execution of CALL, C against ours, counted by
# callgrind: a script runs SETUP, then CALL in a loop of N iterations
# (default 20000); each binary runs it with N and with 0, and the cost is
# (Ir(N) - Ir(0)) / N, so start-up and SETUP cancel out. The loop's own
# cost (about 50 instructions on both) is included.
#
# Then our functions with the highest cost per call, the 0-iteration run
# subtracted function by function (start-up work does not show).
#
# Environment:
#   OURS=path   our binary (default: target/release/php of this repository)
#   C_PHP=path  the C binary (default: /usr/bin/php8.5)
#   KEEP=dir    keep the script and the callgrind files in dir
#   TOP=n       how many of our functions to list (default 12; 0: none)
#   BUZZS_JIT=0 and other variables pass through to our binary.
#
# Example:
#   BUZZS_JIT=0 scripts/percall.sh ucall 'function g($x) { return $x; }' 'g(1)'
set -euo pipefail

if [ $# -lt 3 ]; then
    sed -n '4,23p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
fi
name=$1 setup=$2 call=$3 n=${4:-20000}
if ! [[ $n =~ ^[1-9][0-9]*$ ]]; then
    echo "percall.sh: N must be a positive whole number of iterations (got '$n'); leave it out for 20000" >&2
    exit 2
fi
repo=$(cd "$(dirname "$0")/.." && pwd)
ours=${OURS:-$repo/target/release/php}
c_php=${C_PHP:-/usr/bin/php8.5}
top=${TOP:-12}
for bin in valgrind callgrind_annotate python3; do
    command -v "$bin" >/dev/null || { echo "percall.sh: $bin not found" >&2; exit 1; }
done
for bin in "$ours" "$c_php"; do
    [ -x "$bin" ] || { echo "percall.sh: $bin is not an executable" >&2; exit 1; }
done

if [ -n "${KEEP:-}" ]; then
    dir=$KEEP
    mkdir -p "$dir"
else
    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT
fi
script=$dir/$name.php
printf '<?php\n$n = (int)($argv[1] ?? 0);\n%s\nfor ($i = 0; $i < $n; $i++) { %s; }\n' \
    "$setup" "$call" >"$script"

# Instructions of one run: binary, iterations, callgrind output file.
# memory_limit=1G on both: Ubuntu's CLI php.ini has none.
ir() {
    valgrind --tool=callgrind --callgrind-out-file="$3" "$1" \
        -d memory_limit=1G -d opcache.enable_cli=0 "$script" "$2" 2>&1 |
        grep -o 'refs: *[0-9,]*' | tr -dc 0-9
}
c1=$(ir "$c_php" "$n" "$dir/c.$n.out")
c0=$(ir "$c_php" 0 "$dir/c.0.out")
o1=$(ir "$ours" "$n" "$dir/ours.$n.out")
o0=$(ir "$ours" 0 "$dir/ours.0.out")
pc=$(((c1 - c0) / n))
po=$(((o1 - o0) / n))
python3 -c "import sys; pc, po = int(sys.argv[2]), int(sys.argv[3]); \
print(f'{sys.argv[1]}: C {pc} instr/call, ours {po} instr/call, ratio {po / pc:.2f}' if pc else \
f'{sys.argv[1]}: C {pc} instr/call, ours {po} instr/call')" "$name" "$pc" "$po"

[ "$top" -gt 0 ] || exit 0
# Our functions' own cost per call: the N run less the 0 run, by function.
python3 - "$dir/ours.$n.out" "$dir/ours.0.out" "$n" "$top" <<'PY'
import re, subprocess, sys

def own_costs(path):
    out = subprocess.run(['callgrind_annotate', '--inclusive=no', path],
                         capture_output=True, text=True).stdout
    costs = {}
    for line in out.splitlines():
        m = re.match(r'\s*([\d,]+) \([^)]*\)\s+(.*)', line)
        if not m or 'PROGRAM TOTALS' in line:
            continue
        name = re.sub(r'\s*\[.*', '', m.group(2)).split(':', 1)[-1]
        costs[name] = costs.get(name, 0) + int(m.group(1).replace(',', ''))
    return costs

hot, cold = own_costs(sys.argv[1]), own_costs(sys.argv[2])
n, top = int(sys.argv[3]), int(sys.argv[4])
rows = sorted(((hot.get(k, 0) - cold.get(k, 0)) / n, k) for k in hot.keys() | cold.keys())
for cost, name in [r for r in reversed(rows) if r[0] >= 1][:top]:
    print(f'   {cost:7.0f}/call  {name[:110]}')
PY
