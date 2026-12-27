#!/usr/bin/env bash
# Builds ferricphp.wasm + ferricphp.js (stripped and size-optimised)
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

# 1. The C compiler for the crates' C parts. libxml2, libxslt and Oniguruma
#    are Rust (php-libxml's vendored libxml-rs, php-mbstring's ferroni) and
#    need no wasm32 build of their own.
export CC_wasm32_unknown_emscripten="emcc"
export AR_wasm32_unknown_emscripten="emar"
#    rustc exports no `static` to C on Emscripten, so php-dom's glue takes
#    php-libxml's xmlFree through its function __xmlFree(), which libxml2's
#    headers do with LIBXML_THREAD_ALLOC_ENABLED.
export CFLAGS_wasm32_unknown_emscripten="-USUPPORT_JIT -Oz -DLIBXML_THREAD_ALLOC_ENABLED"

# Emscripten link flags for modular Web Worker / Node.js delivery.
export CARGO_TARGET_WASM32_UNKNOWN_EMSCRIPTEN_RUSTFLAGS="\
-C target-feature=+tail-call \
-C link-arg=-mtail-call \
-C link-arg=-sMODULARIZE=1 \
-C link-arg=-sEXPORT_NAME=createFerricPhp \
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

# turso_core (php-sqlite's engine) takes its Unix IO for Emscripten, which locks
# files with fcntl() by constants and functions the libc and rustix crates don't
# have there. `miri` is its switch for the portable IO instead (std::fs, no
# locks: nothing else has the files of MEMFS open). For that crate only.
echo "Building ferricphp.wasm (profile=$PROFILE)..."
cargo build \
    --target wasm32-unknown-emscripten \
    --profile "$PROFILE" \
    -Z profile-rustflags \
    --config "profile.$PROFILE.package.turso_core.rustflags = ['--cfg', 'miri']" \
    -p php-wasm \
    --features bundled-deps

ART_DIR="$ROOT/target/wasm32-unknown-emscripten/$PROFILE"
mkdir -p "$OUT_DIR"
JS_SRC="$ART_DIR/ferricphp.js"
WASM_SRC="$ART_DIR/ferricphp.wasm"
cp "$JS_SRC" "$OUT_DIR/ferricphp.js"
cp "$WASM_SRC" "$OUT_DIR/ferricphp.wasm"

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
        "$OUT_DIR/ferricphp.wasm" -o "$OUT_DIR/ferricphp.wasm.opt" && \
        mv "$OUT_DIR/ferricphp.wasm.opt" "$OUT_DIR/ferricphp.wasm"
fi

ls -lh "$OUT_DIR/ferricphp.js" "$OUT_DIR/ferricphp.wasm"
gzip -kf9 "$OUT_DIR/ferricphp.wasm"
echo "gzipped wasm size: $(du -h "$OUT_DIR/ferricphp.wasm.gz" | cut -f1)"
rm -f "$OUT_DIR/ferricphp.wasm.gz"
