#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Profile-guided release build: the release binaries (php, php-cgi, php-fpm), compiled a
# second time with a record of how PHP code actually ran in the first, so that the compiler
# lays out and inlines the interpreter for the paths requests take. Nothing in the source
# changes; the result is the same program, faster.
#
#   1. an instrumented release build, in target/pgo/gen (its own build directory)
#   2. training: that build runs php-src's Zend/bench.php and Zend/micro_bench.php,
#      perf/bench/suite, and the php-src test folders ordinary application code leans on
#      (Zend, tests, ext/standard, spl, pcre, json, date, mbstring), and an application:
#      Doctrine DBAL's tests and a page over it (scripts/train/app.sh; fetched once with
#      `app-tests/run-all-app-tests.sh --fetch-only doctrine-dbal`, left out without it)
#      (never WordPress or MediaWiki pages: they are measurement benchmarks, not training
#      targets - owner's rule of 18 Dec 2026, TODO.md; nor Laravel, measured on as well)
#   3. the optimised release build from the merged profile, in target/release as usual
#   4. with PGO_NOPIE=1 and llvm-bolt installed: the BOLT layout pass (scripts/bolt-build.sh)
#
# Usage: scripts/pgo-build.sh
# Env:   PGO_TRAIN=<command>  one more training step: run by `sh -c` after the others, with
#                             PGO_PHP, PGO_PHP_CGI and PGO_PHP_FPM set to the instrumented
#                             binaries (serve your own application's pages with them, for
#                             example). A long-running server must end through its own exit
#                             path (SIGINT or SIGTERM, not SIGKILL): the profile is written then.
#        PGO_JOBS=<n>         PHPT workers during training (default 3)
#        PGO_KEEP=1           keep target/pgo (the instrumented build and the raw profiles)
#        PGO_NOPIE=1          both builds non-PIE, as scripts/nopie-build.sh makes them
#                             (`--target <host>`, `-C relocation-model=static`; both builds
#                             alike, or the profile matches no function); the result is in
#                             target/nopie/<host>/release instead of target/release.
#                             Measured 19 Dec 2026 (eeb64f97), trained without the
#                             application, against a plain build:
#                             Zend/bench.php -7.5% CPU (trained on), WordPress (not trained
#                             on) +2.5% simulated cycles; the standard release build is
#                             scripts/nopie-build.sh (non-PIE + BOLT, no profile)
#        PGO_BOLT=0|1         with PGO_NOPIE=1 (default: 1 when llvm-bolt is installed,
#                             PGO_BOLT=0 to leave it out): a fourth step, scripts/bolt-build.sh
#                             on php, with its own training: the benchmarks and the
#                             application (the code they run packed together). Trained on
#                             both, that step took 10% off the CPU time of warm Laravel
#                             pages on the build without a profile (26 Dec 2026; the
#                             figures are in scripts/bolt-build.sh). The build before
#                             the rewrite is kept as php.nobolt.
#                             Needs llvm-bolt (apt: bolt-21).
# Needs: the compiler's llvm-profdata (`rustup component add llvm-tools`) and the php-src
#        tests (scripts/fetch-phpt-tests.sh).
# Note:  a later plain `cargo build --release` builds without the profile again: the profile
#        is passed in RUSTFLAGS, which this script sets for its own builds only.
# Exit:  0 built, 2 setup or build error.
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root" || exit 2
host=$(rustc -vV | sed -n 's/^host: //p')
profdata=$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata
[ -x "$profdata" ] || { echo "pgo-build: no llvm-profdata for this compiler: run 'rustup component add llvm-tools'" >&2; exit 2; }
[ -f modules/php-src/Zend/bench.php ] || { echo "pgo-build: no php-src tests: run scripts/fetch-phpt-tests.sh" >&2; exit 2; }
work=$root/target/pgo
raw=$work/raw
rm -rf "$raw" "$work/php.profdata"
mkdir -p "$raw" || exit 2
jobs=${PGO_JOBS:-3}
# PGO_NOPIE: the same target triple and code model in both builds (the symbol names, by
# which the profile is matched, differ between a build with `--target` and one without).
extra="" tgt=() gen=$work/gen/release out_dir=${CARGO_TARGET_DIR:-$root/target} out=$out_dir/release
# PGO_BOLT: part of the non-PIE build when the tool is there (the standard release build;
# the PIE build does not survive the rewrite). Unset, it is decided here; 0 is off.
bolt_auto=""
if [ -n "${PGO_NOPIE:-}" ] && [ -z "${PGO_BOLT+set}" ]; then
    if [ -n "${BOLT:-}" ] || command -v llvm-bolt-21 >/dev/null || command -v llvm-bolt >/dev/null; then
        PGO_BOLT=1 bolt_auto=1
    else
        echo "pgo-build: no llvm-bolt: building without the BOLT step (apt install bolt-21; PGO_BOLT=0 silences this)" >&2
    fi
fi
[ "${PGO_BOLT:-}" != 0 ] || PGO_BOLT=
steps=3
[ -z "${PGO_BOLT:-}" ] || steps=4
[ -z "${PGO_BOLT:-}" ] || [ -n "${PGO_NOPIE:-}" ] || { echo "pgo-build: PGO_BOLT needs PGO_NOPIE=1 (BOLT does not rewrite the PIE build correctly)" >&2; exit 2; }
if [ -n "${PGO_NOPIE:-}" ]; then
    extra=' -C relocation-model=static' tgt=(--target "$host")
    gen=$work/gen/$host/release out_dir=$root/target/nopie out=$out_dir/$host/release
fi

echo "pgo-build: 1/$steps instrumented build ($(rustc --version))"
# -vp-counters-per-site: room for the value profile (the targets of indirect calls) of a
# program this size; with the default the runtime runs out and says so on every exit.
RUSTFLAGS="-Cprofile-generate=$raw -Cllvm-args=-vp-counters-per-site=8$extra" \
    cargo build --release -p php-cli --target-dir "$work/gen" "${tgt[@]}" || exit 2
# The shims and runner need no instrumentation: shims exec `php` in-place.
RUSTFLAGS="${extra# }" cargo build --release -p php-shims --target-dir "$work/gen" "${tgt[@]}" || exit 2
cargo build --release -p phpt-runner || exit 2

echo "pgo-build: 2/$steps training"
# %8m: every process merges its counts into one of a pool of eight files of its binary.
# (With one file, %m, a process killed while writing - a test timed out or killing
# itself - left it truncated, and the whole training was lost: "truncated profile data",
# "no profile can be merged". Now the merge below skips a damaged file and keeps the rest.)
export LLVM_PROFILE_FILE="$raw/%8m.profraw"
# As in scripts/bolt-build.sh: the handlers that templates stand for are counted.
export BUZZS_JIT_TEMPLATES=${BUZZS_JIT_TEMPLATES-0}
for script in modules/php-src/Zend/bench.php modules/php-src/Zend/micro_bench.php perf/bench/suite/*.php; do
    "$gen/php" -d memory_limit=1G "$script" > /dev/null 2>&1
done
# The tests are run for the code they exercise, not for their verdicts (the profiling
# runtime may write to a test's output).
env -u LANGUAGE "${CARGO_TARGET_DIR:-$root/target}/release/phpt-runner" --php "$gen/php" -j "$jobs" -q --no-artifacts \
    --env "LLVM_PROFILE_FILE=$raw/%8m.profraw" \
    modules/php-src/Zend/tests modules/php-src/tests modules/php-src/ext/standard/tests \
    modules/php-src/ext/spl/tests modules/php-src/ext/pcre/tests modules/php-src/ext/json/tests \
    modules/php-src/ext/date/tests modules/php-src/ext/mbstring/tests > "$work/train-phpt.log" 2>&1
echo "pgo-build: tests run for training: $(grep -c '' "$work/train-phpt.log") lines of output in $work/train-phpt.log"
scripts/train/app.sh "$gen/php"
if [ -n "${PGO_TRAIN:-}" ]; then
    echo "pgo-build: PGO_TRAIN"
    PGO_PHP=$gen/php PGO_PHP_CGI=$gen/php-cgi PGO_PHP_FPM=$gen/php-fpm sh -c "$PGO_TRAIN"
fi
unset LLVM_PROFILE_FILE
[ -n "$(ls "$raw")" ] || { echo "pgo-build: the training wrote no profile" >&2; exit 2; }
# --failure-mode=all: a damaged file is reported and left out; only fails when none merges.
"$profdata" merge --failure-mode=all -o "$work/php.profdata" "$raw" || exit 2

echo "pgo-build: 3/$steps optimised build"
# PGO_BOLT: the relocations kept in the executable, for the rewrite (no code changes).
# The symbols too (BOLT finds the functions by them; the linker refuses to strip and keep
# the relocations): bolt-build.sh strips what it writes.
relocs="" keep=()
[ -z "${PGO_BOLT:-}" ] || relocs=' -C link-arg=-Wl,--emit-relocs' keep=(CARGO_PROFILE_RELEASE_STRIP=debuginfo)
RUSTFLAGS="-Cprofile-use=$work/php.profdata$extra$relocs" \
    env "${keep[@]}" cargo build --release -p php-cli --target-dir "$out_dir" "${tgt[@]}" || exit 2
RUSTFLAGS="${extra# }" cargo build --release -p php-shims --target-dir "$out_dir" "${tgt[@]}" || exit 2
if [ -n "${PGO_BOLT:-}" ]; then
    echo "pgo-build: 4/4 BOLT"
    # php is also php-cgi, php-fpm and php-server (multicall): one rewrite, with
    # bolt-build's default training (the benchmarks and the application).
    mv "$out/php" "$out/php.nobolt" || exit 2
    if ! scripts/bolt-build.sh "$out/php.nobolt" "$out/php"; then
        mv "$out/php.nobolt" "$out/php" || exit 2
        # Asked for, a failed rewrite fails the build; on by default, the build keeps
        # the binary as built (llvm-bolt needs several GB of memory for php).
        [ -n "$bolt_auto" ] || exit 2
        echo "pgo-build: BOLT failed: php kept as built (bolt-build's messages above)" >&2
    fi
fi
[ -n "${PGO_KEEP:-}" ] || rm -rf "$work/gen" "$raw"
echo "pgo-build: done: $out/php (and the php-cgi, php-fpm, php-server shims) is a profile-guided build (profile: $work/php.profdata)"
