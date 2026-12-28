// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! What `xsl:copy-of` and `xsl:copy` give is held against php8.5's results.

use super::copy_table::TABLE;
use crate::libxml2::xslt::php_run::run;

/// The result is written after the transform context is gone, and with it
/// the fragments and the documents that nodes were copied from.
#[test]
fn copies_have_namespaces_of_their_own() {
    crate::libxml2::exslt::register_all();
    for (name, xsl, src, want) in TABLE {
        assert_eq!(run(xsl, src), *want, "{name}");
    }
}
