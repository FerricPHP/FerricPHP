// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The UTS #46 port on names whose results are ICU 74.2's.

use super::*;

#[test]
fn known_names() {
    let a = name_to_ascii(0, "Bücher.DE".as_bytes());
    assert_eq!(a.bytes, b"xn--bcher-kva.de");
    assert_eq!(a.errors, 0);
    let u = name_to_unicode(0, b"xn--bcher-kva.de");
    assert_eq!(u.bytes, "bücher.de".as_bytes());
    let t = name_to_ascii(0, "faß.de".as_bytes());
    assert_eq!(t.bytes, b"fass.de");
    assert!(t.is_transitional_different);
    let n = name_to_ascii(options::NONTRANSITIONAL_TO_ASCII, "faß.de".as_bytes());
    assert_eq!(n.bytes, b"xn--fa-hia.de");
    assert_eq!(name_to_ascii(0, b"a..b").errors, errors::EMPTY_LABEL);
    assert_eq!(name_to_ascii(0, b"").errors, errors::EMPTY_LABEL);
}
