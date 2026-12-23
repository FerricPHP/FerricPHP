#!/usr/bin/env bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Builds target/asan/<host>/debug/php: the `php` binary under
# AddressSanitizer, with debug assertions and line numbers. `--target` keeps
# build scripts and proc macros out of the sanitizer.
set -euo pipefail
cd "$(dirname "$0")/.."
host=$(rustc -vV | sed -n 's/^host: //p')
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/asan}"
export CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_INCREMENTAL=0
# Heap and globals only: LLVM cannot lay out the sanitizer's stack frames in
# the VM's tail-calling (`preserve_none`) handlers.
export RUSTFLAGS="-Zsanitizer=address -Cllvm-args=-asan-stack=0 -Cforce-frame-pointers=yes ${RUSTFLAGS:-}"
cargo build -p php-cli --bin php --target "$host" \
    --no-default-features --features zts,all-extensions "$@"
echo "$CARGO_TARGET_DIR/$host/debug/php"
