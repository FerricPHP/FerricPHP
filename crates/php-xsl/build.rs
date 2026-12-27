// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Compiles the crate's small C glue (`csrc/glue.c`): the variadic error
//! handlers libxslt/libxml2 require (C-variadic functions cannot be defined
//! in stable Rust) and accessors for libxslt structure fields, so that no
//! libxslt structure layout has to be replicated in Rust.
//!
//! The glue is compiled against the headers vendored in
//! `php-libxml/include`; libxml2, libxslt and libexslt themselves are the
//! Rust implementation in `php_libxml::libxml2`, linked statically, so no
//! system library is linked.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=csrc/glue.c");
    println!("cargo:rerun-if-changed=../php-libxml/include");

    cc::Build::new()
        .file("csrc/glue.c")
        .include("../php-libxml/include")
        .warnings(true)
        .compile("php_xsl_glue");
}
