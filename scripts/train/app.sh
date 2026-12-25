#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# The application part of the training of scripts/bolt-build.sh and scripts/pgo-build.sh:
# Doctrine DBAL's own test suite under PHPUnit, then a page over DBAL (www/index.php)
# served by `php -S`. The benchmarks are tight loops; this is what tells the layout which
# code an application's requests run (the figures are in scripts/bolt-build.sh).
#
# DBAL is fetched once, by
#   app-tests/run-all-app-tests.sh --fetch-only doctrine-dbal
# Without it this prints one line and ends well: the training is then the benchmarks alone.
# Never WordPress or MediaWiki here (owner's rule, TODO.md), nor Laravel: the builds are
# measured on them.
#
# Usage: scripts/train/app.sh PHP     PHP: the instrumented binary
# Env:   TRAIN_DBAL=<dir>   the DBAL checkout, with its dependencies installed (default:
#                           app-tests/apps/doctrine-dbal here, else in the main checkout
#                           of a worktree); set but empty: leave this training out
#        TRAIN_ROUNDS=<n>   rounds of two requests to the page (default 150)
# Logs:  target/train/phpunit.log, target/train/serve.log
# Exit:  0 trained, or no DBAL; 1 the page was not served; 2 usage.
set -u
[ $# -eq 1 ] || { echo "usage: scripts/train/app.sh PHP" >&2; exit 2; }
php=$(realpath "$1")
[ -x "$php" ] || { echo "train/app: $1 is not an executable" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
app=app-tests/apps/doctrine-dbal
if [ -z "${TRAIN_DBAL+set}" ]; then
    TRAIN_DBAL=$root/$app
    if [ ! -d "$TRAIN_DBAL" ]; then
        main=$(git -C "$root" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) &&
            TRAIN_DBAL=$(dirname "$main")/$app
    fi
fi
if [ ! -f "$TRAIN_DBAL/vendor/autoload.php" ]; then
    echo "train/app: no Doctrine DBAL (${TRAIN_DBAL:-TRAIN_DBAL is empty}): training on the benchmarks alone (app-tests/run-all-app-tests.sh --fetch-only doctrine-dbal)"
    exit 0
fi
TRAIN_DBAL=$(realpath "$TRAIN_DBAL")
export TRAIN_DBAL
logs=$root/target/train
mkdir -p "$logs" || exit 2

(cd "$TRAIN_DBAL" && timeout 900 "$php" -d memory_limit=2G vendor/bin/phpunit --no-coverage \
    --do-not-cache-result -c phpunit.xml.dist tests) > "$logs/phpunit.log" 2>&1 < /dev/null
echo "train/app: DBAL's tests: $(grep -E '^(OK|Tests:)' "$logs/phpunit.log" | tail -1) ($logs/phpunit.log)"

# Port 0: the system picks a free one, and the server's first line names it.
env -u PHP_CLI_SERVER_WORKERS "$php" -d opcache.enable=1 -d opcache.enable_cli=1 -d memory_limit=1G \
    -S 127.0.0.1:0 -t "$here/www" > "$logs/serve.log" 2>&1 < /dev/null &
server=$!
# SIGINT, and wait: the server writes its profile on its way out.
stop() { kill -INT "$server" 2> /dev/null; wait "$server" 2> /dev/null; }
trap stop EXIT
port=""
for _ in $(seq 300); do
    port=$(sed -n 's|.*(http://127\.0\.0\.1:\([0-9]*\)) started.*|\1|p' "$logs/serve.log")
    if [ -n "$port" ] || ! kill -0 "$server" 2> /dev/null; then break; fi
    sleep 0.2
done
[ -n "$port" ] || { echo "train/app: the server did not start, see $logs/serve.log" >&2; exit 1; }
url=http://127.0.0.1:$port/index.php
get() { curl -s -o /dev/null -m 60 -w '%{http_code}\n' "$url$1"; }
rounds=${TRAIN_ROUNDS:-150}
codes=$(for i in $(seq "$rounds"); do
    get "/x/y?page=$((i % 9))"
    get "?as=json&page=2"
done | sort | uniq -c | tr -s ' \n' ' ')
echo "train/app: the page: requests and their status:$codes($logs/serve.log)"
[ "$codes" = " $((2 * rounds)) 200 " ] || { echo "train/app: not every request was answered with 200" >&2; exit 1; }
