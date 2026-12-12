#!/bin/sh
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Builds a statically linked `php`: no shared library, no dynamic loader,
# so it runs on any x86-64 Linux, and so does every single-file
# application made from it:
#
#   scripts/build-static.sh
#   target/static/x86_64-unknown-linux-gnu/release/php --build app/ -o myapp
#   (or: php --build app/ -o myapp --runtime target/static/.../release/php)
#
# The C libraries come from the system's static archives (`lib*.a` of the
# -dev packages). Oniguruma (mb_ereg*) has none on Ubuntu and is built here
# from its release tarball. Extensions are Cargo features of php-cli
# (`ext-*`): STATIC_FEATURES chooses them; the default is the set that
# links from static archives alone.
#
#   STATIC_FEATURES=zts,ext-sodium   which php-cli features to build
#   STATIC_PROFILE=dev               a debug build (default: release)
#   STATIC_PGO=1                     a profile-guided build, as scripts/pgo-build.sh makes
#                                    for the ordinary one: an instrumented static build
#                                    (target/static-pgo), the same training, then the
#                                    release build from the profile
#   STATIC_TRAIN=<command>           with STATIC_PGO: one more training step, run by
#                                    `sh -c` with PGO_PHP set to the instrumented php. Run
#                                    your own application with it, and the runtime is laid
#                                    out for the paths that application takes.
#   PGO_JOBS=<n>                     PHPT workers during training (default 3)
set -eu
cd "$(dirname "$0")/.."

TARGET=${TARGET:-x86_64-unknown-linux-gnu}
FEATURES=${STATIC_FEATURES:-zts,ext-sodium,ext-gmp,ext-intl,ext-fileinfo}
DEPS=$PWD/target/static-deps
ONIG_VERSION=6.9.10
ONIG_SHA256=2a5cfc5ae259e4e97f86b68dfffc152cdaffe94e2060b770cb827238d769fc05

if [ ! -f "$DEPS/lib/libonig.a" ]; then
    mkdir -p "$DEPS/src"
    tarball=$DEPS/src/onig-$ONIG_VERSION.tar.gz
    curl -fsSL -o "$tarball" \
        "https://github.com/kkos/oniguruma/releases/download/v$ONIG_VERSION/onig-$ONIG_VERSION.tar.gz"
    echo "$ONIG_SHA256  $tarball" | sha256sum -c - >/dev/null
    tar -xzf "$tarball" -C "$DEPS/src"
    (
        cd "$DEPS/src/onig-$ONIG_VERSION"
        ./configure --prefix="$DEPS" --disable-shared --enable-static --with-pic >/dev/null
        make -j4 >/dev/null
        make install >/dev/null
    )
fi

case ${STATIC_PROFILE:-release} in
    dev) profile= ;;
    *) profile=--release ;;
esac

# What the system's static libcrypto.a needs besides itself (Ubuntu 25.04
# and later build OpenSSL with zstd and the jitter entropy source:
# libzstd-dev, libjitterentropy3-dev; 24.04's OpenSSL 3.0 needs neither).
# Only the archives the toolchain finds are named; one that is needed but
# missing shows up as the link's undefined symbols.
# Named as archives: rustc ends its link line in dynamic mode, where a plain
# `-lzstd` would take the shared library.
if [ -n "${STATIC_EXTRA_LIBS+set}" ]; then
    EXTRA_LIBS=$STATIC_EXTRA_LIBS
else
    EXTRA_LIBS=
    for archive in libzstd.a libjitterentropy.a liblzma.a libstdc++.a; do
        if [ "$(${CC:-cc} -print-file-name="$archive")" != "$archive" ]; then
            EXTRA_LIBS="$EXTRA_LIBS -l:$archive"
        fi
    done
fi
link_args=
for lib in $EXTRA_LIBS; do
    link_args="$link_args -C link-arg=$lib"
done

# build <target dir> <extra RUSTFLAGS>
build() {
    # shellcheck disable=SC2086
    ONIG_LIB_DIR=$DEPS/lib RUSTFLAGS="-C target-feature=+crt-static$link_args $2 ${RUSTFLAGS:-}" \
        cargo build $profile -p php-cli --bin php --no-default-features --features "$FEATURES" \
        --target "$TARGET" --target-dir "$1"
}

if [ -z "${STATIC_PGO:-}" ]; then
    build target/static ""
    exit
fi

host=$(rustc -vV | sed -n 's/^host: //p')
profdata=$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata
[ -x "$profdata" ] || {
    echo "build-static: no llvm-profdata: run 'rustup component add llvm-tools'" >&2
    exit 2
}
[ -f modules/php-src/Zend/bench.php ] || {
    echo "build-static: no php-src tests: run scripts/fetch-phpt-tests.sh" >&2
    exit 2
}
work=$PWD/target/static-pgo
raw=$work/raw
rm -rf "$raw" "$work/php.profdata"
mkdir -p "$raw"

echo "build-static: 1/3 instrumented build"
profile=--release
build "$work/gen" "-Cprofile-generate=$raw -Cllvm-args=-vp-counters-per-site=8"
cargo build --release -p phpt-runner
gen=$work/gen/$TARGET/release

echo "build-static: 2/3 training"
export LLVM_PROFILE_FILE="$raw/%m.profraw"
for jit in 1 0; do
    for script in modules/php-src/Zend/bench.php modules/php-src/Zend/micro_bench.php perf/bench/suite/*.php; do
        BUZZS_JIT=$jit "$gen/php" -d memory_limit=1G "$script" >/dev/null 2>&1 || true
    done
done
env -u LANGUAGE target/release/phpt-runner --php "$gen/php" -j "${PGO_JOBS:-3}" -q --no-artifacts \
    --env "LLVM_PROFILE_FILE=$raw/%m.profraw" \
    modules/php-src/Zend/tests modules/php-src/tests modules/php-src/ext/standard/tests \
    modules/php-src/ext/spl/tests modules/php-src/ext/pcre/tests modules/php-src/ext/json/tests \
    modules/php-src/ext/date/tests modules/php-src/ext/mbstring/tests >"$work/train-phpt.log" 2>&1 || true
if [ -n "${STATIC_TRAIN:-}" ]; then
    echo "build-static: STATIC_TRAIN"
    PGO_PHP=$gen/php sh -c "$STATIC_TRAIN"
fi
unset LLVM_PROFILE_FILE
[ -n "$(ls "$raw")" ] || {
    echo "build-static: the training wrote no profile" >&2
    exit 2
}
"$profdata" merge -o "$work/php.profdata" "$raw"

echo "build-static: 3/3 optimised build"
build target/static "-Cprofile-use=$work/php.profdata"
[ -n "${PGO_KEEP:-}" ] || rm -rf "$work/gen" "$raw"
echo "build-static: done: target/static/$TARGET/release/php is profile-guided"
