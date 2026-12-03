#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# perf/bench/callstats.sh [APP] [PATH ...]
#
# Runs requests of an installed timing app on our php-server with
# BUZZS_CALL_STATS=1 and prints what the statistics counted: the ops that
# left the tape (`ext:<Op>`, for `hot::step_ext`; `vmop:<Op>`, for
# `run_vm_op`), the builtins called by name (`native:<name>`) and the
# frames entered. Counts are totals over all the requests made.
#
#   APP   wordpress (default) or mediawiki; installed by
#         `perf/bench/timing.py --apps` under target/timing-apps/APP
#   PATH  request paths (default `/`); each is requested REQUESTS times
#
# The server is started as perf/bench/timing_apps.py starts it (the same
# INI settings, port and document root: WordPress's siteurl names port
# 8795, so another port only gets redirects), under the apps harness's
# run lock, so it never overlaps a timing run; a port already in use is
# refused. It is stopped with SIGINT so that it writes the table.
#
# Environment:
#   SERVER=path   our php-server (default: target/release/php-server)
#   REQUESTS=n    requests per path (default 3; the first is uncached)
#   OUT=file      the server's full report (default: a temporary file,
#                 removed afterwards)
#   TOP=n         lines of each section to print (default 30)
#   COOKIE=...    a Cookie header for every request (admin pages need a
#                 logged-in session)
#   APPS_LOCK_HELD=1  the caller holds the apps run lock (timing.py)
#   BUZZS_JIT=0 and other variables pass through to the server.
#
# Examples:
#   perf/bench/callstats.sh
#   REQUESTS=5 perf/bench/callstats.sh wordpress / '/?p=1'
#   perf/bench/callstats.sh mediawiki '/index.php?title=Main_Page'
set -euo pipefail

app=${1:-wordpress}
[ $# -gt 0 ] && shift
paths=("$@")
[ ${#paths[@]} -gt 0 ] || paths=(/)
case $app in
    wordpress) port=8795 ;;
    mediawiki) port=8796 ;;
    *) echo "callstats.sh: APP must be wordpress or mediawiki (got '$app')" >&2; exit 2 ;;
esac
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=$repo/target/timing-apps
docroot=$work/$app
server=${SERVER:-$repo/target/release/php-server}
requests=${REQUESTS:-3}
top=${TOP:-30}
if ! [[ $requests =~ ^[1-9][0-9]*$ ]]; then
    echo "callstats.sh: REQUESTS must be a positive whole number (got '$requests')" >&2
    exit 2
fi
[ -d "$docroot" ] || { echo "callstats.sh: $docroot is missing; install it with perf/bench/timing.py --apps" >&2; exit 1; }
[ -x "$server" ] || { echo "callstats.sh: $server is not an executable" >&2; exit 1; }
command -v curl >/dev/null || { echo "callstats.sh: curl not found" >&2; exit 1; }

# The apps harness's lock: one run on the app servers' ports at a time.
# APPS_LOCK_HELD=1: the calling process holds it (perf/bench/timing.py,
# which runs this after its apps table).
mkdir -p "$work"
if [ "${APPS_LOCK_HELD:-}" != 1 ]; then
    exec 9>"$work/.apps-run.lock"
    if ! flock -n 9; then
        echo "callstats.sh: an apps run holds $work/.apps-run.lock; run one at a time" >&2
        exit 1
    fi
    # A timing run takes that lock only when it reaches its apps; before
    # that it times the ops and functions, which a server running beside
    # them would slow down.
    if pgrep -f 'perf/bench/timing\.py' >/dev/null; then
        echo "callstats.sh: a perf/bench/timing.py run is in progress; wait for it to finish" >&2
        exit 1
    fi
fi
if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
    echo "callstats.sh: port $port is already in use (ss -ltnp | grep :$port); stop that server first" >&2
    exit 1
fi

if [ -n "${OUT:-}" ]; then
    report=$OUT
else
    report=$(mktemp)
    trap 'rm -f "$report"' EXIT
fi

# perf/bench/timing_apps.py's SETTINGS and php-server flags.
(cd "$docroot" && exec env BUZZS_CALL_STATS=1 "$server" \
    -d memory_limit=1G -d opcache.enable_cli=1 -d zend.assertions=-1 \
    -d display_errors=0 -d log_errors=0 -d error_reporting=E_ALL \
    -d output_buffering=4096 -d date.timezone=UTC \
    -l "127.0.0.1:$port" -t "$docroot" --walk-paths --php-threads 1) \
    >/dev/null 2>"$report" </dev/null &
srv=$!
stop() { kill -INT "$srv" 2>/dev/null || true; wait "$srv" 2>/dev/null || true; }
trap 'stop; [ -n "${OUT:-}" ] || rm -f "$report"' EXIT

# Up to 10 s for the server to listen.
for _ in $(seq 100); do
    (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && break
    kill -0 "$srv" 2>/dev/null || { echo "callstats.sh: the server exited; its output:" >&2; cat "$report" >&2; exit 1; }
    sleep 0.1
done

curl_args=(-s -o /dev/null -w '%{http_code}')
[ -n "${COOKIE:-}" ] && curl_args+=(-H "Cookie: $COOKIE")
for path in "${paths[@]}"; do
    codes=()
    for _ in $(seq "$requests"); do
        codes+=("$(curl "${curl_args[@]}" "http://127.0.0.1:$port$path")")
    done
    echo "$app $path: HTTP ${codes[*]}"
done

stop
trap '[ -n "${OUT:-}" ] || rm -f "$report"' EXIT
total=$((requests * ${#paths[@]}))
echo "($total requests; counts are totals over all of them)"
section() {
    echo
    echo "== $1"
    local lines
    lines=$(grep -E "^ *[0-9]+ $2" "$report" || true)
    if [ -n "$lines" ]; then
        # (No pipe: `head` leaving early would fail the producer under
        # pipefail.)
        head -n "$top" <<<"$lines"
    else
        echo "   (none)"
    fi
}
section "ops that left the tape for hot::step_ext" "ext:"
section "ops run with the VM (run_vm_op)" "vmop:"
section "builtins called by name" "native:"
section "frames entered" "(user|main|include|eval|builtin|constexpr)"
[ -n "${OUT:-}" ] && echo && echo "full report: $report"
exit 0
