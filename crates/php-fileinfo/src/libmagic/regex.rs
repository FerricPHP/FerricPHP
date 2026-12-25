// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/softmagic.c (file 5.48, the copy PHP bundles)
// and funcs.c, where PHP replaced regcomp()/regexec() by PCRE.
//
// Derived from php-src ext/fileinfo/php_libmagic.c. Similarity metric to original: 57%
//   Copyright © The PHP Group and Contributors. Authors: Anatol Belski <ab@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause AND BSD-3-Clause

//! PHP's libmagic runs its regular expressions on PCRE:
//! `convert_libmagic_pattern()` (`php_libmagic.c`) wraps a magic pattern
//! in `~` delimiters, and the compiled patterns are cached like
//! `pcre_get_compiled_regex_cache()` does.

use std::cell::RefCell;
use std::collections::HashMap;

use php_pcre::{MatchConfig, Regex, Replacement};

use super::file::MagicSet;
use crate::Warning;

/// PHP's `PCRE_CACHE_SIZE`.
const CACHE_SIZE: usize = 4096;

thread_local! {
    static CACHE: RefCell<HashMap<Vec<u8>, Regex>> = RefCell::new(HashMap::new());
}

/// `convert_libmagic_pattern()`: `~val~` with `~` escaped and NUL as
/// `\x00`, then `i` for `PCRE2_CASELESS` and `m` for `PCRE2_MULTILINE`.
pub(crate) fn convert_libmagic_pattern(val: &[u8], caseless: bool, multiline: bool) -> Vec<u8> {
    let mut t = Vec::with_capacity(val.len() + 4);
    t.push(b'~');
    for &c in val {
        match c {
            b'~' => t.extend_from_slice(b"\\~"),
            0 => t.extend_from_slice(b"\\x00"),
            _ => t.push(c),
        }
    }
    t.push(b'~');
    if caseless {
        t.push(b'i');
    }
    if multiline {
        t.push(b'm');
    }
    t
}

/// `pcre_get_compiled_regex_cache()` of the converted `val`: the compiled
/// pattern, or `None` after queuing PCRE's warning.
pub(crate) fn compile(
    ms: &mut MagicSet,
    val: &[u8],
    caseless: bool,
    multiline: bool,
) -> Option<Regex> {
    let pattern = convert_libmagic_pattern(val, caseless, multiline);
    if let Some(re) = CACHE.with(|c| c.borrow().get(&pattern).cloned()) {
        return Some(re);
    }
    match Regex::compile(&pattern) {
        Ok(re) => {
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() >= CACHE_SIZE {
                    c.clear();
                }
                c.insert(pattern, re.clone());
            });
            Some(re)
        }
        Err(e) => {
            let msg = e.message();
            ms.warnings
                .push(Warning::new(String::from_utf8_lossy(&msg).into_owned()));
            None
        }
    }
}

/// `check_fmt()`: whether `fmt` has a `%s` conversion (PHP matches
/// `~%[-0-9\.]*s~`).
pub(crate) fn check_fmt(fmt: &[u8]) -> bool {
    let fmt = super::file::cstr(fmt);
    fmt.iter().enumerate().any(|(i, &c)| {
        c == b'%'
            && fmt[i + 1..]
                .iter()
                .find(|&&d| !(d == b'-' || d == b'.' || d.is_ascii_digit()))
                == Some(&b's')
    })
}

/// `FILE_REGEX`'s `php_pcre_match_impl()`: the offset and length of the
/// first match in `haystack`, `None` when there is none (or matching
/// failed, which C reads as no match).
pub(crate) fn search(re: &Regex, haystack: &[u8]) -> Option<(usize, usize)> {
    let spans = php_pcre::match_one_spans(re, &MatchConfig::default(), haystack, true, 0, 0);
    match spans.result() {
        Ok(n) if n > 0 => spans
            .matches()
            .next()
            .and_then(|m| m.span(0))
            .map(|(s, e)| (s, e - s)),
        _ => None,
    }
}

/// `php_pcre_replace_impl()` with no limit: the result and the count, or
/// `None` on a matching error.
pub(crate) fn replace(re: &Regex, subject: &[u8], rep: &[u8]) -> Option<(Vec<u8>, usize)> {
    let out = php_pcre::replace(
        re,
        &MatchConfig::default(),
        subject,
        &Replacement::parse(rep),
        php_pcre::limit_from_php(-1),
    );
    out.result.ok().map(|r| (r, out.count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_patterns() {
        assert_eq!(
            convert_libmagic_pattern(b"a~b\0", true, true),
            b"~a\\~b\\x00~im"
        );
        assert_eq!(convert_libmagic_pattern(b"x", false, false), b"~x~");
    }

    #[test]
    fn finds_string_conversions() {
        assert!(check_fmt(b"version %s"));
        assert!(check_fmt(b"%-10.3s"));
        assert!(!check_fmt(b"version %d"));
        assert!(!check_fmt(b"100%"));
        assert!(!check_fmt(b"%x s"));
    }
}
