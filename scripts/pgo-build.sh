#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Profile-guided release build + LLD Cache-Directed Sort (cdsort / ExtTSP):
# builds the multicall release binary (`php`, plus shims `php-cgi`, `php-fpm`,
# `php-server`) twice with identical fat-LTO/CGU=1 codegen so LLVM 23 PGO and
# rust-lld `--call-graph-profile-sort=cdsort` pack hot interpreter handlers and
# runtime paths into contiguous I-cache lines and pages.
#
#   1. Instrumented release build in `target/pgo/gen`
#   2. Training on real workloads:
#      - WordPress & MediaWiki cached/uncached pages (if `target/timing-apps/*`
#        is installed and MySQL is reachable)
#      - `Zend/bench.php`, `Zend/micro_bench.php`, `perf/bench/suite/*.php`,
#        and `perf/bench/*.php` (with opcache on and off)
#      - Optional PHPT training (`PGO_TRAIN_PHPT=1`, off by default so error
#        paths do not dilute hot branch weights)
#      - Optional custom training hook (`PGO_TRAIN=<command>`)
#   3. Profile-guided release build in `target/release` preserving
#      `-hot-cold-split=true`, `-Wl,-z,keep-text-section-prefix`, and
#      `-Wl,--call-graph-profile-sort=cdsort`
#
# Usage: scripts/pgo-build.sh
# Env:   PGO_TRAIN=<command>  extra training command (PGO_PHP, PGO_PHP_SERVER,
#                             PGO_PHP_CGI, PGO_PHP_FPM set)
#        PGO_TRAIN_PHPT=1     also run core PHPT folders during training
#        PGO_REUSE_PROFILE=1  skip steps 1-2 and rebuild using existing target/pgo/php.profdata
#        PGO_JOBS=<n>         PHPT workers during training (default 6)
#        PGO_KEEP=1           keep target/pgo (instrumented build & raw profiles)
# Needs: `rustup component add llvm-tools` (for matching llvm-profdata)
# Note:  pass `--no-build` to `perf/bench/timing.py` so it benchmarks the PGO
#        binary rather than overwriting it with a plain `cargo build --release`.
# Exit:  0 built, 2 setup or build error.
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root" || exit 2
host=$(rustc -vV | sed -n 's/^host: //p')
profdata=$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata
[ -x "$profdata" ] || { echo "pgo-build: no llvm-profdata for this compiler: run 'rustup component add llvm-tools'" >&2; exit 2; }
work=$root/target/pgo
raw=$work/raw
jobs=${PGO_JOBS:-6}

BASE_RUSTFLAGS="-Clink-arg=-Wl,-z,keep-text-section-prefix -Cllvm-args=-hot-cold-split=true"

if [ "${PGO_REUSE_PROFILE:-0}" != "1" ]; then
rm -rf "$raw" "$work/php.profdata"
mkdir -p "$raw" || exit 2

echo "pgo-build: 1/3 instrumented build ($(rustc --version))"
# -vp-counters-per-site: room for the value profile (targets of indirect calls)
# of the interpreter's tail-call dispatch without counter exhaustion.
RUSTFLAGS="$BASE_RUSTFLAGS -Cprofile-generate=$raw -Cllvm-args=-vp-counters-per-site=8" \
    cargo build --release -p php-cli --target-dir "$work/gen" || exit 2
# Shims exec `php` in-place; no instrumentation needed.
cargo build --release -p php-shims --target-dir "$work/gen" || exit 2
gen=$work/gen/release

echo "pgo-build: 2/3 training"
export LLVM_PROFILE_FILE="$raw/%p-%m.profraw"

train_http_app() {
    local app="$1"
    local docroot="$2"
    local port="$3"
    shift 3
    local urls=("$@")
    [ -d "$docroot" ] || return 0
    echo "pgo-build: training on $app ($docroot, port $port)"
    BUZZS_JIT=0 "$gen/php-server" \
        -d memory_limit=1G -d opcache.enable_cli=1 -d zend.assertions=-1 \
        -d display_errors=0 -d log_errors=0 -d error_reporting=E_ALL \
        -d output_buffering=4096 -d date.timezone=UTC -d max_execution_time=0 \
        --response-cache 0 -l "127.0.0.1:$port" -t "$docroot" --walk-paths --php-threads 1 \
        > "$work/train-$app.log" 2>&1 &
    local spid=$!
    # Wait for server to open port (up to 10s).
    python3 - "$port" "$spid" "${urls[@]}" <<'PY' || true
import os, sys, time, urllib.request, socket
port = int(sys.argv[1])
spid = int(sys.argv[2])
urls = sys.argv[3:]
deadline = time.time() + 10.0
ready = False
while time.time() < deadline:
    try:
        s = socket.create_connection(("127.0.0.1", port), timeout=0.2)
        s.close()
        ready = True
        break
    except OSError:
        time.sleep(0.1)
if ready:
    ok = 0
    for _ in range(12):
        for u in urls:
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}{u}", timeout=15) as r:
                    _ = r.read()
                    ok += 1
            except Exception:
                pass
    print(f"pgo-build: served {ok} requests on port {port}")
PY
    kill -TERM "$spid" 2>/dev/null || true
    wait "$spid" 2>/dev/null || true
}

# Train on WordPress & MediaWiki if installed and MySQL is reachable.
if python3 -c 'import socket; socket.create_connection(("127.0.0.1", 3306), 0.5).close()' 2>/dev/null; then
    train_http_app wordpress "$root/target/timing-apps/wordpress" 8798 \
        "/" "/?p=1" "/?cat=1" "/?s=hello" "/?feed=rss2"
    train_http_app mediawiki "$root/target/timing-apps/mediawiki" 8797 \
        "/index.php/Main_Page" "/index.php?title=Special:Version" "/index.php?title=Special:RecentChanges"
fi

# Train on CLI benchmarks (both opcache on and off).
for oc in 1 0; do
    for script in modules/php-src/Zend/bench.php modules/php-src/Zend/micro_bench.php perf/bench/suite/*.php perf/bench/*.php; do
        [ -f "$script" ] || continue
        BUZZS_JIT=0 "$gen/php" -d memory_limit=1G -d opcache.enable_cli=$oc -d opcache.file_update_protection=0 "$script" > /dev/null 2>&1 || true
    done
done
# Exercise all ~408 testable stdlib functions briefly so PGO + hot-cold splitting
# never demotes stdlib builtins (array_replace, wordwrap, date_diff, etc.) to
# .text.unlikely / -Os, while WP + MediaWiki still dominate .text.hot layout.
python3 "$root/perf/bench/timing_funcs.py" "$gen/php" --ref "$gen/php" > /dev/null 2>&1 || true

if [ "${PGO_TRAIN_PHPT:-0}" = "1" ] && [ -f modules/php-src/Zend/bench.php ]; then
    cargo build --release -p phpt-runner || exit 2
    env -u LANGUAGE target/release/phpt-runner --php "$gen/php" -j "$jobs" -q --no-artifacts \
        --env "LLVM_PROFILE_FILE=$raw/%p-%m.profraw" \
        modules/php-src/ext/opcache/tests modules/php-src/ext/json/tests \
        modules/php-src/ext/pcre/tests modules/php-src/ext/standard/tests/array \
        < /dev/null > "$work/train-phpt.log" 2>&1
    echo "pgo-build: PHPT training lines: $(wc -l < "$work/train-phpt.log")"
fi

if [ -n "${PGO_TRAIN:-}" ]; then
    echo "pgo-build: PGO_TRAIN"
    PGO_PHP="$gen/php" PGO_PHP_SERVER="$gen/php-server" PGO_PHP_CGI="$gen/php-cgi" PGO_PHP_FPM="$gen/php-fpm" sh -c "$PGO_TRAIN"
fi

unset LLVM_PROFILE_FILE
[ -n "$(ls -A "$raw")" ] || { echo "pgo-build: the training wrote no profile" >&2; exit 2; }
"$profdata" merge -o "$work/php.profdata" "$raw"/*.profraw || exit 2
echo "pgo-build: merged profile: $(ls -lh "$work/php.profdata" | awk '{print $5}')"
fi
[ -f "$work/php.profdata" ] || { echo "pgo-build: missing profile $work/php.profdata" >&2; exit 2; }

echo "pgo-build: 3/3 PGO + cdsort optimised build"
RUSTFLAGS="$BASE_RUSTFLAGS -Cprofile-use=$work/php.profdata -Cllvm-args=-pgo-warn-missing-function=false -Clink-arg=-Wl,--call-graph-profile-sort=cdsort" \
    cargo build --release -p php-cli || exit 2
cargo build --release -p php-shims || exit 2
[ -n "${PGO_KEEP:-}" ] || rm -rf "$work/gen" "$raw"
echo "pgo-build: done: target/release/php (+ shims) built with PGO + cdsort (profile: $work/php.profdata)"
