#!/usr/bin/env bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Application rulers for the performance work (issue #45): user-space instructions of whole
# application runs, under our binary and under the C implementation.
#
#   perf/bench/apps.sh setup                      # fetch and install what is missing
#   perf/bench/apps.sh measure BIN [WORKLOAD...]  # instructions:u of each workload under BIN
#   perf/bench/apps.sh list                       # the workloads
#
# Workloads:
#   mw-api        MediaWiki core's PHPUnit suite `includes`, filtered to MediaWiki\Tests\Api
#                 (integration tests, on a wiki installed on SQLite)
#   laravel-routes  `php artisan route:list` of the laravel/laravel skeleton
#   laravel-tests   the skeleton's own PHPUnit tests (tests/Unit, tests/Feature)
#   kit-routes    `php artisan route:list` of laravel/livewire-starter-kit (the boilerplate of a
#                 web project: authentication, settings, 59 routes)
#   kit-tests     the starter kit's PHPUnit tests (38: authentication, settings, dashboard)
#
# BIN is our binary (target/release/php) or the C one (/usr/bin/php8.5). Each binary runs
# under the same settings: php-src's defaults as app-tests/run-all-app-tests.sh spells them
# out (settings_ini there), with the distribution's php.ini left out for C; C keeps its own
# extension directory. Memory limit: C 1G (CLAUDE.md), ours 2G.
#
# What is fetched goes into app-tests/apps/, which git ignores: nothing third-party is ever
# committed (app-tests/README.md). The projects stay under their own licences.
#
# Needs: git, perf (kernel.perf_event_paranoid <= 2), composer (on PATH or in ~/.local/bin),
# and a C PHP 8.5 with the extensions MediaWiki and Laravel use (dom, xml, mbstring, intl,
# sqlite3, curl, zip) for setup.

set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
APPS=$ROOT/app-tests/apps
REF_BIN=${REF_BIN:-/usr/bin/php8.5}
REF_SCAN=${REF_SCAN:-/etc/php/8.5/cli/conf.d}
COMPOSER=${COMPOSER_BIN:-$(command -v composer || echo "$HOME/.local/bin/composer")}
WORK=${APPS_WORK:-$ROOT/target/apps-bench}

# Pins: results are comparable from run to run only against one revision.
MW_URL=https://gerrit.wikimedia.org/r/mediawiki/core.git
MW_TAG=1.43.12
LARAVEL_SKELETON=laravel/laravel:13.11.0
# The kit's tags (v1.0.x) are for Laravel 12; main is for 13, as the skeleton.
KIT_URL=https://github.com/laravel/livewire-starter-kit.git
KIT_COMMIT=b5cff47d1430738194bf0ff4de154efae6a02262

MW_DIR=$APPS/mediawiki-core
MW_DATA=$APPS/mediawiki-data
LV_DIR=$APPS/laravel-skeleton
KIT_DIR=$APPS/laravel-starter-kit
# The kit's front end needs an npm newer than Ubuntu's 9.2 (its `overrides` alias); one is
# installed into this prefix when missing.
NPM_PREFIX=${NPM_PREFIX:-$HOME/.local/npm11}

WORKLOADS=(mw-api laravel-routes laravel-tests kit-routes kit-tests)

# On a hybrid CPU (performance and efficiency cores), perf has one instructions counter per
# core type and scales each by the share of time the process ran on it: a process that ran 1%
# of the time on an efficiency core gets that core's count multiplied up a hundredfold (one
# MediaWiki run read 95.6G against 85.7G for the same work). Runs are pinned to the
# performance cores and count only their event.
EVENT=instructions:u
PIN=()
if [ -r /sys/devices/cpu_core/cpus ]; then
    EVENT=cpu_core/instructions/u
    PIN=(taskset -c "$(cat /sys/devices/cpu_core/cpus)")
fi

die() { echo "apps.sh: $*" >&2; exit 1; }

ref_php() { "$REF_BIN" -d memory_limit=1G "$@"; }

settings_ini() {
    cat <<EOF
memory_limit=$1
error_reporting=-1
display_errors=1
display_startup_errors=1
log_errors=0
html_errors=0
zend.assertions=1
short_open_tag=1
variables_order=EGPCS
request_order=
zend.exception_ignore_args=0
date.timezone=UTC
opcache.enable_cli=0
EOF
}

setup() {
    mkdir -p "$APPS"
    git -C "$ROOT" check-ignore -q "$APPS/x" || die "app-tests/apps/ is not ignored by git"
    [ -x "$COMPOSER" ] || [ -f "$COMPOSER" ] || die "composer not found (set COMPOSER_BIN)"

    if [ ! -d "$MW_DIR/.git" ]; then
        git clone -q --depth 1 --branch "$MW_TAG" "$MW_URL" "$MW_DIR"
    fi
    [ "$(git -C "$MW_DIR" describe --tags)" = "$MW_TAG" ] || die "$MW_DIR is not at $MW_TAG"
    if [ ! -x "$MW_DIR/vendor/bin/phpunit" ]; then
        (cd "$MW_DIR" && COMPOSER_NO_INTERACTION=1 ref_php "$COMPOSER" install --no-progress)
    fi
    if [ ! -f "$MW_DIR/LocalSettings.php" ] || [ ! -d "$MW_DATA.pristine" ]; then
        rm -rf "$MW_DATA" "$MW_DATA.pristine" "$MW_DIR/LocalSettings.php"
        mkdir -p "$MW_DATA"
        # A throwaway local wiki: the password only satisfies the installer's rules.
        (cd "$MW_DIR" && ref_php maintenance/run.php install --dbtype=sqlite \
            --dbpath="$MW_DATA" --dbname=wiki --server=http://localhost:8080 --scriptpath= \
            --pass=AppTestsAdminPass1 --lang=en TestWiki Admin)
        # The tests write to the database: each run starts from this copy (reset_state).
        cp -a "$MW_DATA" "$MW_DATA.pristine"
    fi

    if [ ! -f "$LV_DIR/artisan" ]; then
        (cd "$APPS" && COMPOSER_NO_INTERACTION=1 ref_php "$COMPOSER" create-project \
            --no-progress "$LARAVEL_SKELETON" "$(basename "$LV_DIR")")
    fi

    if [ ! -d "$KIT_DIR/.git" ]; then
        git clone -q "$KIT_URL" "$KIT_DIR"
        git -C "$KIT_DIR" checkout -q "$KIT_COMMIT"
    fi
    [ "$(git -C "$KIT_DIR" rev-parse HEAD)" = "$KIT_COMMIT" ] || die "$KIT_DIR is not at $KIT_COMMIT"
    if [ ! -f "$KIT_DIR/public/build/manifest.json" ]; then
        local npm=$NPM_PREFIX/node_modules/.bin/npm
        [ -x "$npm" ] || (cd "$HOME" && npm install --no-audit --no-fund --prefix "$NPM_PREFIX" npm@11 >/dev/null)
        (
            cd "$KIT_DIR"
            export COMPOSER_NO_INTERACTION=1
            # The kit's post-install script would run npm itself; Node is done below.
            LARAVEL_INSTALLER_NO_NODE=1 ref_php "$COMPOSER" install --no-progress
            [ -f .env ] || cp .env.example .env
            ref_php artisan key:generate
            touch database/database.sqlite
            ref_php artisan migrate --force
            "$npm" install --no-audit --no-fund
            "$npm" run build
        )
    fi
    echo "MediaWiki $(git -C "$MW_DIR" describe --tags), $(cd "$LV_DIR" && ref_php artisan --version)," \
        "starter kit ${KIT_COMMIT:0:8}"
}

# The command line of BIN under the shared settings.
php_cmd() {
    local bin=$1
    mkdir -p "$WORK"
    if [ "$(readlink -f "$bin")" = "$(readlink -f "$REF_BIN")" ]; then
        mkdir -p "$WORK/ref-ini"
        settings_ini 1G > "$WORK/ref-ini/zz-apps.ini"
        echo '; empty on purpose: see perf/bench/apps.sh' > "$WORK/ref-ini/php.ini"
        PHP_CMD=(env "PHPRC=$WORK/ref-ini/php.ini" "PHP_INI_SCAN_DIR=$REF_SCAN:$WORK/ref-ini"
            "$bin" -d memory_limit=1G)
    else
        mkdir -p "$WORK/ours-ini"
        settings_ini 2G > "$WORK/ours-ini/zz-apps.ini"
        PHP_CMD=(env "PHP_INI_SCAN_DIR=$WORK/ours-ini" "$bin" -d memory_limit=2G)
    fi
}

# Puts back what a run of the workload changes, so that every run starts from the same state.
reset_state() {
    case $1 in
    mw-api)
        rm -rf "$MW_DATA"
        cp -a "$MW_DATA.pristine" "$MW_DATA"
        ;;
    esac
}

run_workload() {
    case $1 in
    mw-api)
        cd "$MW_DIR"
        # E_DEPRECATED off: php-src master (ours) deprecates spl_object_hash() and more ("since
        # 8.6"), 8.5 does not, and MediaWiki 1.43's test case fails every test that raises one.
        # E_USER_DEPRECATED stays on: MediaWiki's own deprecations are under test.
        "${PHP_CMD[@]}" -d error_reporting=24575 vendor/bin/phpunit --do-not-cache-result \
            --testsuite includes --filter 'MediaWiki\\Tests\\Api'
        ;;
    laravel-routes)
        cd "$LV_DIR"
        "${PHP_CMD[@]}" artisan route:list
        ;;
    laravel-tests)
        cd "$LV_DIR"
        "${PHP_CMD[@]}" vendor/bin/phpunit --do-not-cache-result
        ;;
    kit-routes)
        cd "$KIT_DIR"
        "${PHP_CMD[@]}" artisan route:list
        ;;
    kit-tests)
        cd "$KIT_DIR"
        "${PHP_CMD[@]}" vendor/bin/phpunit --do-not-cache-result
        ;;
    *) die "unknown workload $1" ;;
    esac
}

# One line per workload: name, instructions:u, exit status, and the run's last summary line
# (PHPUnit's `Tests: ...`/`OK (...)`, or the route count), so that two binaries' runs can be
# seen to have done the same work.
measure() {
    local bin
    bin=$(readlink -f "$1") || die "$1 not found"
    shift
    [ -x "$bin" ] || die "$bin is not executable"
    local list=("$@")
    [ ${#list[@]} -gt 0 ] || list=("${WORKLOADS[@]}")
    php_cmd "$bin"
    local w out log status count summary
    for w in "${list[@]}"; do
        log=$WORK/$(basename "$bin").$w.log
        out=$WORK/$(basename "$bin").$w.perf
        set +e
        # perf counts the whole process tree from its start (children included). Variables
        # by which tools tell an AI agent from a person (laravel/pao switches PHPUnit's
        # output to JSON for one) are removed: a run does the same work whoever starts it.
        reset_state "$w"
        local unset_env=() v
        for v in $(compgen -e); do
            case $v in AI_AGENT | CLAUDE* | CODEX* | CURSOR_AGENT* | GEMINI_CLI*) unset_env+=(-u "$v") ;; esac
        done
        env "${unset_env[@]}" "${PIN[@]}" perf stat -x, -e "$EVENT" -o "$out" -- \
            bash -c "$(declare -f run_workload die); $(declare -p PHP_CMD MW_DIR LV_DIR KIT_DIR); run_workload $w" \
            > "$log" 2>&1
        status=$?
        set -e
        count=$(awk -F, '/instructions/ && $1 ~ /^[0-9]+$/ { n += $1; seen = 1 }
            END { if (seen) print n }' "$out")
        summary=$(sed 's/\x1b\[[0-9;]*m//g' "$log" |
            grep -aE '^(OK|Tests:|FAILURES|ERRORS)|Showing \[|Tests: +[0-9]|"tool":"phpunit"' |
            tail -1 | tr -s ' ' || true)
        printf '%-15s %18s  exit=%d  %s\n' "$w" "${count:-?}" "$status" "$summary"
    done
}

case ${1:-} in
setup) setup ;;
measure)
    shift
    [ $# -ge 1 ] || die "usage: apps.sh measure BIN [WORKLOAD...]"
    measure "$@"
    ;;
list) printf '%s\n' "${WORKLOADS[@]}" ;;
*) sed -n '6,13p' "$0"; exit 2 ;;
esac
