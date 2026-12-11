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

# What the system's static libcrypto.a needs besides itself (Ubuntu builds
# OpenSSL with zstd and the jitter entropy source: libzstd-dev,
# libjitterentropy3-dev).
# Named as archives: rustc ends its link line in dynamic mode, where a plain
# `-lzstd` would take the shared library.
EXTRA_LIBS=${STATIC_EXTRA_LIBS:--l:libzstd.a -l:libjitterentropy.a -l:liblzma.a -l:libstdc++.a}
link_args=
for lib in $EXTRA_LIBS; do
    link_args="$link_args -C link-arg=$lib"
done

# shellcheck disable=SC2086
ONIG_LIB_DIR=$DEPS/lib RUSTFLAGS="-C target-feature=+crt-static$link_args ${RUSTFLAGS:-}" \
    cargo build $profile -p php-cli --bin php --no-default-features --features "$FEATURES" \
    --target "$TARGET" --target-dir target/static
