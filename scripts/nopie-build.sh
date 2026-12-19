#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# Builds the release `php` (the multicall binary that is also php-cgi, php-fpm and
# php-server) and the php-shims beside it as non-PIE
# executables (`-C relocation-model=static`): opt-in, the default build stays
# position-independent.
#
# Why: in a PIE every `match` jump table takes `lea`, `movslq`, `add` before
# its `jmp` (relative entries); without PIE it is one `jmp *table(,i,8)`. The
# tape's dispatch and the value-tag matches are such tables throughout.
# Measured 6 Dec 2026 (callgrind): WordPress -3.1%, MediaWiki -2.7%,
# Zend/bench.php -5.0% (perf/REDESIGN-FRAMES.md, "Statics through the GOT").
# Cost: the executable's image is not randomised (no ASLR for it).
#
# `--target` keeps RUSTFLAGS off build scripts and proc-macros, which must stay
# position-independent; php-sapi-apache2 (a shared module) is not built here.
#
# Usage: scripts/nopie-build.sh [cargo build options, e.g. --profile profiling]
# Output: $CARGO_TARGET_DIR (default target/nopie)/x86_64-unknown-linux-gnu/<profile>/php
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
host=$(rustc -vV | sed -n 's/^host: //p')
case "$host" in
    x86_64-*-linux-gnu) ;;
    *) echo "nopie-build: measured on x86_64 Linux only (host $host)" >&2; exit 2 ;;
esac
cd "$root"
RUSTFLAGS="${RUSTFLAGS:-} -C relocation-model=static" \
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/nopie}" \
    cargo build --release -p php-cli -p php-shims --target "$host" "$@"
