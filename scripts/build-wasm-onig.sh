#!/usr/bin/env bash
# Cross-compiles static libonig.a (Oniguruma 6.9.9) for wasm32-unknown-emscripten
# into target/wasm-deps/onig (cached across builds and in GitHub Actions).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${ONIG_VERSION:-6.9.9}"
PREFIX="${1:-$ROOT/target/wasm-deps/onig}"
WORK="$ROOT/target/wasm-deps/src"

if [ -f "$PREFIX/lib/libonig.a" ]; then
    echo "oniguruma $VERSION already built at $PREFIX"
    exit 0
fi

if ! command -v emcmake >/dev/null 2>&1; then
    if [ -f "$HOME/emsdk/emsdk_env.sh" ]; then
        # shellcheck disable=SC1091
        source "$HOME/emsdk/emsdk_env.sh" >/dev/null
    else
        echo "error: emcmake not found" >&2
        exit 1
    fi
fi

mkdir -p "$WORK" "$PREFIX"
TARBALL="$WORK/onig-${VERSION}.tar.gz"
SRCDIR="$WORK/onig-${VERSION}"
BUILDDIR="$WORK/onig-${VERSION}-build"

if [ ! -f "$TARBALL" ]; then
    echo "Downloading onig-${VERSION}.tar.gz..."
    curl -fsSL "https://github.com/kkos/oniguruma/releases/download/v${VERSION}/onig-${VERSION}.tar.gz" -o "$TARBALL"
fi

if [ ! -d "$SRCDIR" ]; then
    tar -xzf "$TARBALL" -C "$WORK"
fi

rm -rf "$BUILDDIR"
emcmake cmake -S "$SRCDIR" -B "$BUILDDIR" -G Ninja \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_BUILD_TYPE=MinSizeRel \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DBUILD_SHARED_LIBS=OFF \
    -DENABLE_POSIX_API=OFF \
    -DENABLE_BINARY_COMPATIBLE_POSIX_API=OFF \
    -DBUILD_TEST=OFF

cmake --build "$BUILDDIR" --parallel 4
cmake --install "$BUILDDIR"
echo "Built $PREFIX/lib/libonig.a ($(du -h "$PREFIX/lib/libonig.a" | cut -f1))"
