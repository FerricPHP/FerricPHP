#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Serves ROUNDS rounds of an application's pages with our php-server, then ends it by
# SIGINT (so a profiling build writes its profile). Prints the CPU time of the rounds after
# two warm-up rounds: a measurement, for changes to code layout (BOLT, PGO) that
# instruction counts do not show. SERVER is php-server or the multicall php itself (any name: it is run
# as php-server through PHP_MULTICALL_MODE, as the php-server shim runs it).
#
# Usage: perf/bench/app-rounds.sh SERVER ROUNDS [wordpress|mediawiki]
# The applications are those perf/bench/timing_apps.py installed in target/timing-apps of
# the main checkout (APP_ROUNDS_APPS=<dir> for another place; APP_ROUNDS_PATHS='/a /b' for
# other pages than the usual ones).
set -u
server=$(realpath "$1") n=$2 app=${3:-wordpress}
root=$(cd "$(dirname "$0")/../.." && pwd)
apps=${APP_ROUNDS_APPS:-$(dirname "$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)")/target/timing-apps}
# The applications answer with a redirect on any port but the one they were installed for.
case $app in
    wordpress) port=8795; paths=(/ '/?p=1' '/?s=hello' '/?feed=rss2') ;;
    mediawiki) port=8796; paths=('/index.php?title=Article' '/index.php?title=Special:RecentChanges' '/api.php?action=parse&page=Article&format=json') ;;
    *) echo "app-rounds: unknown app $app" >&2; exit 2 ;;
esac
# APP_ROUNDS_PATHS: other request paths, separated by spaces.
[ -z "${APP_ROUNDS_PATHS:-}" ] || read -r -a paths <<< "$APP_ROUNDS_PATHS"
cd "$apps/$app" || exit 2
PHP_MULTICALL_MODE=php-server "$server" -d memory_limit=1G -d opcache.enable_cli=1 -d zend.assertions=-1 -d display_errors=0 \
    -d log_errors=0 -d error_reporting=E_ALL -d output_buffering=4096 -d date.timezone=UTC \
    -l "127.0.0.1:$port" -t "$PWD" --php-threads 1 >/dev/null 2>&1 </dev/null &
srv=$!
for _ in $(seq 240); do (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && break; sleep 0.5; done
round() { for p in "${paths[@]}"; do curl -s -o /dev/null -m 300 -w '%{http_code}\n' "http://127.0.0.1:$port$p"; done; }
# User + system clock ticks of every thread of the server.
ticks() { local t=0 f; for f in /proc/$srv/task/*/stat; do set -- $(sed 's/.*) //' "$f"); t=$((t + ${12} + ${13})); done; echo $t; }
round >/dev/null; round >/dev/null
t0=$(ticks); codes=$(for _ in $(seq "$n"); do round; done | sort | uniq -c | tr -s ' \n' ' '); t1=$(ticks)
hz=$(getconf CLK_TCK)
echo "app-rounds: $app, $n rounds: $(( (t1 - t0) * 1000 / hz / n )) ms CPU a round; status codes:$codes"
kill -INT $srv; wait $srv 2>/dev/null
