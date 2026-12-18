#!/usr/bin/env bash
# Builds buzz-rust-php.wasm + buzz-rust-php.js (stripped and size-optimised)
# into site/wasm/ (or $1).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/site/wasm}"
PROFILE="${WASM_PROFILE:-wasm-release}"

if ! command -v emcc >/dev/null 2>&1; then
    if [ -f "$HOME/emsdk/emsdk_env.sh" ]; then
        # shellcheck disable=SC1091
        source "$HOME/emsdk/emsdk_env.sh" >/dev/null
    else
        echo "error: emcc not found in PATH and \$HOME/emsdk/emsdk_env.sh missing" >&2
        exit 1
    fi
fi

# 1. Ensure static wasm32 libxml2.a and libonig.a are built and cached.
bash "$ROOT/scripts/build-wasm-libxml2.sh" "$ROOT/target/wasm-deps/libxml2"
bash "$ROOT/scripts/build-wasm-onig.sh" "$ROOT/target/wasm-deps/onig"

LIBXML_PREFIX="$ROOT/target/wasm-deps/libxml2"
ONIG_PREFIX="$ROOT/target/wasm-deps/onig"
export CC_wasm32_unknown_emscripten="emcc"
export AR_wasm32_unknown_emscripten="emar"
export CFLAGS_wasm32_unknown_emscripten="-USUPPORT_JIT -Oz"
export LIBXML2_LIB_DIR="$LIBXML_PREFIX/lib"
export LIBXML2_INCLUDE_DIR="$LIBXML_PREFIX/include/libxml2"
export LIBXML2_VERSION="2.13.5"
export ONIG_LIB_DIR="$ONIG_PREFIX/lib"

# Emscripten link flags for modular Web Worker / Node.js delivery.
export CARGO_TARGET_WASM32_UNKNOWN_EMSCRIPTEN_RUSTFLAGS="\
-C target-feature=+tail-call \
-C link-arg=-mtail-call \
-C link-arg=-sMODULARIZE=1 \
-C link-arg=-sEXPORT_NAME=createBuzzPhp \
-C link-arg=-sEXPORTED_FUNCTIONS=['_main','_malloc','_free','_php_wasm_init','_php_wasm_eval','_php_wasm_request','_php_wasm_free_buf'] \
-C link-arg=-sEXPORTED_RUNTIME_METHODS=['FS','UTF8ToString','stringToUTF8','lengthBytesUTF8','HEAPU8','HEAPU32'] \
-C link-arg=-sALLOW_MEMORY_GROWTH=1 \
-C link-arg=-sINITIAL_MEMORY=67108864 \
-C link-arg=-sMAXIMUM_MEMORY=1073741824 \
-C link-arg=-sSTACK_SIZE=8388608 \
-C link-arg=-sFORCE_FILESYSTEM=1 \
-C link-arg=-sEXIT_RUNTIME=0 \
-C link-arg=-sENVIRONMENT=web,worker,node \
-C link-arg=-sERROR_ON_UNDEFINED_SYMBOLS=0 \
-C link-arg=-Oz"

echo "Building buzz-rust-php.wasm (profile=$PROFILE)..."
cargo build \
    --target wasm32-unknown-emscripten \
    --profile "$PROFILE" \
    -p php-wasm \
    --features bundled-deps

ART_DIR="$ROOT/target/wasm32-unknown-emscripten/$PROFILE"
mkdir -p "$OUT_DIR"
JS_SRC="$ART_DIR/buzz-rust-php.js"
[ -f "$JS_SRC" ] || JS_SRC="$ART_DIR/buzz_rust_php.js"
WASM_SRC="$ART_DIR/buzz_rust_php.wasm"
[ -f "$WASM_SRC" ] || WASM_SRC="$ART_DIR/buzz-rust-php.wasm"
cp "$JS_SRC" "$OUT_DIR/buzz-rust-php.js"
cp "$WASM_SRC" "$OUT_DIR/buzz-rust-php.wasm"
sed -i 's/buzz_rust_php\.wasm/buzz-rust-php.wasm/g' "$OUT_DIR/buzz-rust-php.js"

WASM_OPT=""
EM_BIN_DIR="$(cd "$(dirname "$(command -v emcc)")/../bin" 2>/dev/null && pwd || true)"
if [ -n "$EM_BIN_DIR" ] && [ -x "$EM_BIN_DIR/wasm-opt" ]; then
    WASM_OPT="$EM_BIN_DIR/wasm-opt"
elif command -v wasm-opt >/dev/null 2>&1; then
    WASM_OPT="$(command -v wasm-opt)"
fi

if [ -n "$WASM_OPT" ]; then
    echo "Running $WASM_OPT -Oz --strip-debug --strip-producers..."
    "$WASM_OPT" -Oz --strip-debug --strip-producers \
        --enable-bulk-memory --enable-sign-ext --enable-mutable-globals \
        --enable-nontrapping-float-to-int --enable-tail-call --enable-exception-handling \
        "$OUT_DIR/buzz-rust-php.wasm" -o "$OUT_DIR/buzz-rust-php.wasm.opt" && \
        mv "$OUT_DIR/buzz-rust-php.wasm.opt" "$OUT_DIR/buzz-rust-php.wasm"
fi

ls -lh "$OUT_DIR/buzz-rust-php.js" "$OUT_DIR/buzz-rust-php.wasm"
gzip -kf9 "$OUT_DIR/buzz-rust-php.wasm"
echo "gzipped wasm size: $(du -h "$OUT_DIR/buzz-rust-php.wasm.gz" | cut -f1)"
rm -f "$OUT_DIR/buzz-rust-php.wasm.gz"
