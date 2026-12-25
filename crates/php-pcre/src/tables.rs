// Derived from php-src ext/pcre/pcre2lib/pcre2_maketables.c (PCRE2). Similarity metric to original: 76%
//   Written by Philip Hazel. Original API code Copyright (c) 1997-2012 University of Cambridge;
//   New API code Copyright (c) 2016-2020 University of Cambridge.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `pcre2_maketables()`: PCRE2's character tables for the current `LC_CTYPE`
//! locale, which `php_pcre.c` builds for every pattern compiled under a
//! locale other than C.
//!
//! libpcre2 10.42's `pcre2_maketables()` builds the same block, which the
//! tests check (the C library is a test-only dependency).
//! It has PCRE2's layout (`pcre2_internal.h`): the lower-casing
//! table, the case-flipping table, the character class bitmaps and the
//! character type table, filled from the C library's `<ctype.h>` answers.

use std::sync::Arc;

use crate::ctype::{ctype, CType};

/// Offsets of the class bitmaps inside the class table (`cbit_*`).
const CBIT_SPACE: usize = 0;
const CBIT_XDIGIT: usize = 32;
const CBIT_DIGIT: usize = 64;
const CBIT_UPPER: usize = 96;
const CBIT_LOWER: usize = 128;
const CBIT_WORD: usize = 160;
const CBIT_GRAPH: usize = 192;
const CBIT_PRINT: usize = 224;
const CBIT_PUNCT: usize = 256;
const CBIT_CNTRL: usize = 288;
const CBIT_LENGTH: usize = 320;

/// Bits of the character type table (`ctype_*`).
const CTYPE_SPACE: u8 = 0x01;
const CTYPE_LETTER: u8 = 0x02;
const CTYPE_LCLETTER: u8 = 0x04;
const CTYPE_DIGIT: u8 = 0x08;
const CTYPE_WORD: u8 = 0x10;

/// Where each table starts (`lcc_offset` ...).
const LCC_OFFSET: usize = 0;
const FCC_OFFSET: usize = 256;
const CBITS_OFFSET: usize = 512;
const CTYPES_OFFSET: usize = CBITS_OFFSET + CBIT_LENGTH;
/// Size of the whole block (`TABLES_LENGTH`).
pub(crate) const TABLES_LENGTH: usize = CTYPES_OFFSET + 256;

/// Character tables for one locale, shared by the patterns compiled with
/// them (each holds a reference).
#[derive(Debug)]
pub(crate) struct Tables(Arc<[u8; TABLES_LENGTH]>);

impl Tables {
    /// Builds the tables from the calling thread's `LC_CTYPE` locale.
    pub(crate) fn for_current_locale() -> Self {
        Self(Arc::from(make_tables()))
    }

    /// The tables for `pcre2_set_character_tables()`.
    pub(crate) fn shared(&self) -> pcre2_oxide::raw::Tables {
        pcre2_oxide::raw::Tables::Shared(Arc::clone(&self.0))
    }
}

/// The low byte of a `<ctype.h>` result, as C's store into a `uint8_t` keeps.
fn low_byte(c: i32) -> u8 {
    c.to_le_bytes()[0]
}

/// `pcre2_maketables()`.
fn make_tables() -> Box<[u8; TABLES_LENGTH]> {
    let mut t = Box::new([0u8; TABLES_LENGTH]);
    for i in 0..=u8::MAX {
        let c = ctype(i);
        let at = usize::from(i);

        // First the lower casing table, then the case-flipping one.
        t[LCC_OFFSET + at] = low_byte(c.lower);
        let flipped = if c.has(CType::LOWER) {
            c.upper
        } else {
            c.lower
        };
        t[FCC_OFFSET + at] = if flipped < 256 { low_byte(flipped) } else { i };

        // The class bitmaps.  The space class has everything isspace()
        // gives, VT included, and a character can be alnum without being
        // upper or lower case (the ordinals in fr_FR), so word is tested
        // on its own.
        let bit = 1u8 << (i & 7);
        let byte = CBITS_OFFSET + at / 8;
        for (class, cbit) in [
            (CType::DIGIT, CBIT_DIGIT),
            (CType::UPPER, CBIT_UPPER),
            (CType::LOWER, CBIT_LOWER),
            (CType::ALNUM, CBIT_WORD),
            (CType::SPACE, CBIT_SPACE),
            (CType::XDIGIT, CBIT_XDIGIT),
            (CType::GRAPH, CBIT_GRAPH),
            (CType::PRINT, CBIT_PRINT),
            (CType::PUNCT, CBIT_PUNCT),
            (CType::CNTRL, CBIT_CNTRL),
        ] {
            if c.has(class) {
                t[byte + cbit] |= bit;
            }
        }
        if i == b'_' {
            t[byte + CBIT_WORD] |= bit;
        }

        // Finally the character type table.
        let mut x = 0;
        if c.has(CType::SPACE) {
            x += CTYPE_SPACE;
        }
        if c.has(CType::ALPHA) {
            x += CTYPE_LETTER;
        }
        if c.has(CType::LOWER) {
            x += CTYPE_LCLETTER;
        }
        if c.has(CType::DIGIT) {
            x += CTYPE_DIGIT;
        }
        if c.has(CType::ALNUM) || i == b'_' {
            x += CTYPE_WORD;
        }
        t[CTYPES_OFFSET + at] = x;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::{make_tables, TABLES_LENGTH};
    use crate::ctype::with_ctype_locale;

    /// libpcre2's own `pcre2_maketables()` under the calling thread's
    /// locale: the oracle of the Rust port.
    fn c_maketables() -> Vec<u8> {
        // SAFETY: a NULL general context makes PCRE2 use malloc().
        let p = unsafe { pcre2_sys::pcre2_maketables_8(std::ptr::null_mut()) };
        assert!(!p.is_null(), "pcre2_maketables");
        // SAFETY: the block is TABLES_LENGTH bytes long; it is copied, then
        // freed once with the allocator that made it.
        unsafe {
            let v = std::slice::from_raw_parts(p, TABLES_LENGTH).to_vec();
            pcre2_sys::pcre2_maketables_free_8(std::ptr::null_mut(), p);
            v
        }
    }

    /// Set in the child process `latin1_tables_are_pcre2s` starts.
    const CHILD: &str = "PHP_PCRE_TABLES_CHILD";

    fn same_as_pcre2() {
        let ours = make_tables();
        let theirs = c_maketables();
        assert_eq!(theirs.len(), TABLES_LENGTH);
        for (at, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            assert_eq!(a, b, "byte {at} of the tables");
        }
    }

    #[test]
    fn tables_are_pcre2s() {
        same_as_pcre2();
        for name in [c"C", c"C.UTF-8", c"POSIX"] {
            assert!(with_ctype_locale(name, same_as_pcre2), "{name:?} missing");
        }
    }

    /// Runs in the child only: compares under the private Latin-1 locale,
    /// whose bytes above 0x7f have classes and cases.
    #[test]
    fn latin1_child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        assert!(with_ctype_locale(c"fr_FR.ISO-8859-1", || {
            let t = make_tables();
            assert_eq!(t[super::LCC_OFFSET + 0xC9], 0xE9, "tolower(É)");
            same_as_pcre2();
        }));
    }

    /// Builds fr_FR.ISO-8859-1 into a private directory and runs
    /// `latin1_child` with `LOCPATH` pointing at it (setting the variable in
    /// this multithreaded process would race the other tests).  Skips when
    /// `localedef` or the locale sources are missing.
    #[test]
    fn latin1_tables_are_pcre2s() {
        let dir = std::env::temp_dir().join(format!("php-pcre-locale-{}", std::process::id()));
        let built = std::fs::create_dir_all(&dir).is_ok()
            && std::process::Command::new("localedef")
                .args(["-i", "fr_FR", "-f", "ISO-8859-1"])
                .arg(dir.join("fr_FR.ISO-8859-1"))
                .status()
                .is_ok_and(|s| s.success());
        if !built {
            eprintln!("skipped: localedef could not build fr_FR.ISO-8859-1");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let exe = std::env::current_exe().expect("test binary");
        let out = std::process::Command::new(exe)
            .args(["--exact", "tables::tests::latin1_child", "--nocapture"])
            .env(CHILD, "1")
            .env("LOCPATH", &dir)
            .output()
            .expect("child test");
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
