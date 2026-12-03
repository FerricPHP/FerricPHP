// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A `TypeDecl` is moved by value all through the compiler (parameters,
//! return types, properties): past 128 bytes each move is a `memcpy`
//! call instead of a few inline stores (Laravel PHPUnit +3.7M when it was
//! 144). Grow it only knowingly.

#[test]
fn type_decl_moves_inline() {
    assert!(std::mem::size_of::<php_vm::types::TypeDecl>() <= 128);
}
