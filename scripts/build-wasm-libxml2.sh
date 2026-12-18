#!/usr/bin/env bash
# Cross-compiles a minimal static libxml2.a for wasm32-unknown-emscripten
# into target/wasm-deps/libxml2 (cached across builds and in GitHub Actions).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${LIBXML2_VERSION:-2.13.5}"
MAJOR_MINOR="${VERSION%.*}"
PREFIX="${1:-$ROOT/target/wasm-deps/libxml2}"
WORK="$ROOT/target/wasm-deps/src"

if [ -f "$PREFIX/lib/libxml2.a" ] && [ -f "$PREFIX/include/libxml2/libxml/parser.h" ]; then
    echo "libxml2 $VERSION already built at $PREFIX"
    exit 0
fi

if ! command -v emcmake >/dev/null 2>&1; then
    if [ -f "$HOME/emsdk/emsdk_env.sh" ]; then
        # shellcheck disable=SC1091
        source "$HOME/emsdk/emsdk_env.sh" >/dev/null
    else
        echo "error: emcmake not found in PATH and \$HOME/emsdk/emsdk_env.sh missing" >&2
        exit 1
    fi
fi

mkdir -p "$WORK" "$PREFIX"
TARBALL="$WORK/libxml2-${VERSION}.tar.xz"
SRCDIR="$WORK/libxml2-${VERSION}"
BUILDDIR="$WORK/libxml2-${VERSION}-build"

if [ ! -f "$TARBALL" ]; then
    echo "Downloading libxml2-${VERSION}.tar.xz..."
    curl -fsSL "https://download.gnome.org/sources/libxml2/${MAJOR_MINOR}/libxml2-${VERSION}.tar.xz" -o "$TARBALL"
fi

if [ ! -d "$SRCDIR" ]; then
    tar -xJf "$TARBALL" -C "$WORK"
fi

rm -rf "$BUILDDIR"
emcmake cmake -S "$SRCDIR" -B "$BUILDDIR" -G Ninja \
    -DCMAKE_BUILD_TYPE=MinSizeRel \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DBUILD_SHARED_LIBS=OFF \
    -DLIBXML2_WITH_PYTHON=OFF \
    -DLIBXML2_WITH_LZMA=OFF \
    -DLIBXML2_WITH_ZLIB=OFF \
    -DLIBXML2_WITH_ICONV=OFF \
    -DLIBXML2_WITH_ICU=OFF \
    -DLIBXML2_WITH_HTTP=OFF \
    -DLIBXML2_WITH_FTP=OFF \
    -DLIBXML2_WITH_THREADS=ON \
    -DLIBXML2_WITH_TESTS=OFF \
    -DLIBXML2_WITH_PROGRAMS=OFF \
    -DLIBXML2_WITH_CATALOG=OFF \
    -DLIBXML2_WITH_DEBUG=OFF \
    -DLIBXML2_WITH_HTML=ON \
    -DLIBXML2_WITH_OUTPUT=ON \
    -DLIBXML2_WITH_PUSH=ON \
    -DLIBXML2_WITH_READER=ON \
    -DLIBXML2_WITH_SAX1=ON \
    -DLIBXML2_WITH_TREE=ON \
    -DLIBXML2_WITH_WRITER=ON \
    -DLIBXML2_WITH_XPATH=ON \
    -DLIBXML2_WITH_XPTR=ON \
    -DLIBXML2_WITH_C14N=ON \
    -DLIBXML2_WITH_SCHEMAS=ON \
    -DLIBXML2_WITH_VALID=ON \
    -DLIBXML2_WITH_XINCLUDE=ON \
    -DLIBXML2_WITH_ISO8859X=ON

cmake --build "$BUILDDIR" --parallel 4
cmake --install "$BUILDDIR"
echo "Built $PREFIX/lib/libxml2.a ($(du -h "$PREFIX/lib/libxml2.a" | cut -f1))"
