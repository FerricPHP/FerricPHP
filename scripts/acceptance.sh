#!/bin/bash
# Performance acceptance check: builds the release `php`, then runs
# perf/bench/acceptance.py, which counts user-space instructions per workload
# (Zend/bench.php tests, Zend/micro_bench.php sections, perf/bench/suite/*.php,
# perf/bench/*.php micro-ops) for our php and compares each count against the
# recorded goal — the instruction counts measured for the C implementation
# (/usr/bin/php8.5) in perf/bench/goal.tsv. Fails when any workload exceeds
# 1.10x its goal.
#
# Usage: scripts/acceptance.sh [acceptance.py options: --record | --filter RX]
# Env:   PHP_BIN=<path>       skip the build and check this binary
#        ACCEPTANCE_BUILD     which release build (default nopie):
#                             nopie      the standard release build: non-PIE, BOLT-laid-out
#                                        when llvm-bolt is installed (scripts/nopie-build.sh;
#                                        target/nopie/<host>/release/php)
#                             pgo-nopie  profile-guided and non-PIE (`PGO_NOPIE=1
#                                        scripts/pgo-build.sh`, about 45 minutes)
#                             pgo        profile-guided, PIE (target/release/php)
#                             plain      `cargo build --release -p php-cli`, for quick loops
#        CARGO_TARGET_DIR     build directory of the plain and pgo builds (default: the
#                             workspace's target/, so the binary is target/release/php)
#        ACCEPTANCE_SET       zend,micro,suite,ops (default: all)
#        BACKEND=callgrind    use valgrind instead of `sudo -n perf stat`
# Exit:  0 every workload within goal, 1 over goal / failing workload, 2 build or setup error.
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
if [ -z "${PHP_BIN:-}" ]; then
    host=$(rustc -vV | sed -n 's/^host: //p')
    case "${ACCEPTANCE_BUILD:-nopie}" in
    pgo-nopie)
        PGO_NOPIE=1 "$root/scripts/pgo-build.sh" || {
            echo "acceptance: the profile-guided non-PIE build failed" >&2
            exit 2
        }
        PHP_BIN=$root/target/nopie/$host/release/php
        ;;
    pgo)
        "$root/scripts/pgo-build.sh" || {
            echo "acceptance: the profile-guided build failed" >&2
            exit 2
        }
        ;;
    nopie)
        "$root/scripts/nopie-build.sh" || {
            echo "acceptance: the non-PIE build failed" >&2
            exit 2
        }
        PHP_BIN=${CARGO_TARGET_DIR:-$root/target/nopie}/$host/release/php
        ;;
    plain)
        (cd "$root" && cargo build --release -p php-cli) || exit 2
        ;;
    *)
        echo "acceptance: ACCEPTANCE_BUILD is nopie, pgo-nopie, pgo or plain" >&2
        exit 2
        ;;
    esac
    PHP_BIN=${PHP_BIN:-${CARGO_TARGET_DIR:-$root/target}/release/php}
fi
[ -x "$PHP_BIN" ] || { echo "acceptance: $PHP_BIN is not executable" >&2; exit 2; }
python3 -I "$root/perf/bench/acceptance.py" "$PHP_BIN" "$@"
