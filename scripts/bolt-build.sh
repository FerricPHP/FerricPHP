#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Post-link layout optimisation of one built executable with LLVM BOLT: the code a
# workload runs is packed together (functions ordered by who calls whom, the common path
# of each function in a straight line, rarely run parts moved away), so far fewer
# instruction fetches miss the processor's caches. The instructions executed stay the
# same: instruction counts (perf/bench/acceptance.py) do not show the gain; CPU time and
# perf/bench/cycles.sh do.
#
# Measured 8 Dec 2026 (php-server, then its own executable), trained on eight rounds of WordPress pages, CPU time a
# round (perf/bench/app-rounds.sh):
#   non-PIE release build:        WordPress 350 -> 299 ms (-15%), MediaWiki 439 -> 378 (-14%)
#   profile-guided non-PIE build: WordPress 341 -> 301 ms (-12%), MediaWiki 411 -> 368 (-10%)
# (MediaWiki was not trained on.) First-level instruction-cache misses a WordPress round:
# 77M -> 42M and 65M -> 41M; instructions -0.8%.
#
#   1. an instrumented copy of the executable (counts every branch itself: no `perf`,
#      no hardware counters needed)
#   2. training: BOLT_TRAIN runs with BOLT_BIN set to that copy; every process of it
#      writes its own counts when it ends, and the counts are added up
#   3. the executable rewritten from the profile
#
# Usage: BOLT_TRAIN='<command using $BOLT_BIN>' scripts/bolt-build.sh IN OUT
#   e.g. BOLT_TRAIN='perf/bench/app-rounds.sh $BOLT_BIN 8 wordpress' \
#        scripts/bolt-build.sh target/nopie/<host>/release/php target/bolt/php
# IN must be a non-PIE build linked with its relocations kept:
#   RUSTFLAGS='-C link-arg=-Wl,--emit-relocs' scripts/nopie-build.sh
# (with PGO: the same link argument in the last build of scripts/pgo-build.sh). A PIE
# build does not survive the rewrite (BOLT 21 fails to analyze its thread-local
# relocations: a segmentation fault when the first thread starts).
# A server in BOLT_TRAIN must end through its own exit path (SIGINT or SIGTERM, not
# SIGKILL): the profile is written then.
# Env:   BOLT=<llvm-bolt>   the tool (default llvm-bolt-21, then llvm-bolt; apt: bolt-21)
#        BOLT_KEEP=1        keep the instrumented copy and the profile (beside OUT)
# Exit:  0 built, 2 setup or tool error.
set -u
[ $# -eq 2 ] && [ -n "${BOLT_TRAIN:-}" ] || { sed -n '25,27p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }
in=$(realpath "$1") out=$(realpath -m "$2")
bolt=${BOLT:-$(command -v llvm-bolt-21 || command -v llvm-bolt)}
[ -x "$bolt" ] || { echo "bolt-build: no llvm-bolt (apt install bolt-21)" >&2; exit 2; }
merge=$(command -v merge-fdata-21 || command -v merge-fdata || echo "$(dirname "$(realpath "$bolt")")/merge-fdata")
[ -x "$merge" ] || { echo "bolt-build: no merge-fdata beside $bolt" >&2; exit 2; }
readelf -S "$in" | grep -q '\.rela\.text' || { echo "bolt-build: $in has no relocations: link it with -Wl,--emit-relocs" >&2; exit 2; }
readelf -h "$in" | grep -q 'Type: *EXEC' || { echo "bolt-build: $in is position-independent: build it with scripts/nopie-build.sh" >&2; exit 2; }
mkdir -p "$(dirname "$out")" || exit 2
inst=$out.bolt-inst prof=$out.fdata
rm -f "$prof" "$prof".*
echo "bolt-build: 1/3 instrumented copy"
"$bolt" "$in" -instrument -o "$inst" --instrumentation-file="$prof" --instrumentation-file-append-pid \
    > "$out.bolt-inst.log" 2>&1 ||
    { echo "bolt-build: instrumenting failed, see $out.bolt-inst.log" >&2; exit 2; }
echo "bolt-build: 2/3 training"
BOLT_BIN=$inst sh -c "$BOLT_TRAIN"
ls "$prof".* > /dev/null 2>&1 || { echo "bolt-build: the training wrote no profile ($prof.<pid>)" >&2; exit 2; }
# One file per process (`<prof>.<pid>.fdata`): the same branch's counts added up.
"$merge" -o "$prof" "$prof".* > /dev/null 2>&1 || { echo "bolt-build: merging the profiles failed" >&2; exit 2; }
echo "bolt-build: profile of $(ls "$prof".* | wc -l) process(es), $(wc -l < "$prof") branches"
rm -f "$prof".*
echo "bolt-build: 3/3 rewrite"
"$bolt" "$in" -o "$out" -data="$prof" -reorder-blocks=ext-tsp -reorder-functions=cdsort \
    -split-functions -split-all-cold -split-eh -dyno-stats > "$out.bolt.log" 2>&1 ||
    { echo "bolt-build: rewrite failed, see $out.bolt.log" >&2; exit 2; }
[ -n "${BOLT_KEEP:-}" ] || rm -f "$inst" "$prof" "$out.bolt-inst.log"
echo "bolt-build: done: $out (log: $out.bolt.log)"
