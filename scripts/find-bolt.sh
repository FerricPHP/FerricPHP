#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# Prints the llvm-bolt to use (exit 1: none): $BOLT, `llvm-bolt`, or the newest versioned one
# from 18 on. The version does not matter: 1 Jan 2027, one executable and one profile laid out
# by 18.1.3, 21.1.8, 22.1.8 and 23.1.8 ran scripts/train/eval.php in 1.19 to 1.20 G cycles
# (without the layout: 1.47 G), with 62 to 63 M instruction cache misses (115 M).
# Ubuntu 24.04: `apt install bolt-18` (it has `llvm-bolt-18` only).
if [ -n "${BOLT:-}" ]; then
    [ -x "$BOLT" ] && echo "$BOLT"
    exit
fi
for b in llvm-bolt llvm-bolt-{30..18}; do
    command -v "$b" && exit
done
exit 1
