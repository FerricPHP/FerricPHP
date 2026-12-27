// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The name tables against libcrypto's.

use super::*;
use crate::ffi;

#[test]
fn legacy_and_provided_match_libcrypto() {
    for l in names::LEGACY {
        let c = ffi::cipher_by_name(l.name.as_bytes()).expect(l.name);
        let r = Cipher::by_name(l.name.as_bytes()).expect(l.name);
        assert_eq!(
            (
                r.nid(),
                r.mode(),
                r.key_length(),
                r.iv_length(),
                r.block_size()
            ),
            (
                c.nid(),
                c.mode(),
                c.key_length(),
                c.iv_length(),
                c.block_size()
            ),
            "{}",
            l.name
        );
    }
    for (alias, _) in names::ALIASES {
        let c = ffi::cipher_by_name(alias.as_bytes()).expect(alias);
        let r = Cipher::by_name(alias.as_bytes()).expect(alias);
        assert_eq!(
            (r.nid(), r.key_length()),
            (c.nid(), c.key_length()),
            "{alias}"
        );
    }
    for p in names::PROVIDED {
        for n in p.names {
            let c = ffi::cipher_by_name(n.as_bytes()).expect(n);
            let r = Cipher::by_name(n.as_bytes()).expect(n);
            assert_eq!(
                (
                    r.nid(),
                    r.mode(),
                    r.key_length(),
                    r.iv_length(),
                    r.block_size()
                ),
                (
                    c.nid(),
                    c.mode(),
                    c.key_length(),
                    c.iv_length(),
                    c.block_size()
                ),
                "{n}"
            );
        }
    }
    ffi::err_clear();
}

#[test]
fn unknown_names_raise_unsupported() {
    ffi::err_clear();
    assert!(Cipher::by_name(b"no-such-cipher").is_none());
    assert_eq!(err_get_error(), 0x0308_010C);
    assert_eq!(err_get_error(), 0);
}

#[test]
fn errors_keep_the_order_they_were_raised_in() {
    ffi::err_clear();
    // A libcrypto error, then one raised here, then libcrypto again.
    assert!(ffi::cipher_by_name(b"no-such-cipher").is_none());
    let first = crate::ffi::err_get_error();
    assert_ne!(first, 0);
    assert!(ffi::cipher_by_name(b"no-such-cipher").is_none());
    evp_err(reason::EVP_INVALID_KEY_LENGTH);
    assert!(ffi::cipher_by_name(b"no-such-cipher").is_none());
    assert_eq!(err_get_error(), first);
    assert_eq!(err_get_error(), 0x0300_0082);
    assert_eq!(err_get_error(), first);
    assert_eq!(err_get_error(), 0);
}
