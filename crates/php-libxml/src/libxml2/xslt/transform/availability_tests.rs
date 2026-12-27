// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! element-available(), function-available() and system-property() as
//! libxslt's functions.c answers them: the QName argument's prefix
//! resolves through the instruction's namespaces (an unprefixed element
//! name takes its default namespace), and the registries answer: the
//! XSLT instructions every transform context registers, the extension
//! elements and functions of the modules, the core and XSLT functions.
//! With them, the errors of a wrong argument count or type, and the
//! node-set() function of the libxslt, saxon and xt namespaces.

use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_with, Want};

/// A case: its name, the stylesheet's document URL, the stylesheet, and
/// php8.5's output and messages.
type Case = (
    &'static str,
    Option<&'static str>,
    &'static str,
    Want,
    &'static [&'static str],
);

include!("availability_table.rs");

#[test]
fn availability_as_php85() {
    crate::libxml2::exslt::register_all();
    for (name, url, xsl, want, messages) in TABLE {
        // SAFETY: run_with makes and frees everything it uses.
        let (got, said) = capture_messages(|| unsafe {
            run_with(xsl, "<r a=\"xsl:version\">xsl:value-of</r>", *url, true)
        });
        assert_eq!(&got, want, "{name}");
        let said: Vec<&str> = said
            .iter()
            .map(|m| m.strip_suffix('\n').unwrap_or(m))
            .collect();
        assert_eq!(said, *messages, "{name}");
    }
}
