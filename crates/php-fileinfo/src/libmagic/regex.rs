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
//! in `~` delimiters, and the patterns go through ext/pcre's
//! `pcre_get_compiled_regex_cache()`, its match context (the
//! `pcre.backtrack_limit` and `pcre.recursion_limit` settings) and its
//! `PCRE_G(error_code)`, which `preg_last_error()` then reports. The
//! binding supplies those as a [`PcreHost`] for the duration of each call;
//! without one (this crate's own tests) a private cache and PCRE's default
//! limits stand in.

use std::cell::RefCell;
use std::collections::HashMap;

use php_pcre::{MatchConfig, PregError, Regex, Replacement};

use super::file::MagicSet;
use crate::Warning;

/// PHP's `PCRE_CACHE_SIZE`.
const CACHE_SIZE: usize = 4096;

/// What [`PcreHost::compile`] returns: the compiled pattern or the compile
/// error's message, then the warnings the compilation queued.
pub type Compiled = (Result<Regex, Vec<u8>>, Vec<Vec<u8>>);

/// ext/pcre's state as libmagic uses it (`php_pcre.h`).
#[derive(Clone, Copy, Debug)]
pub struct PcreHost {
    /// `pcre_get_compiled_regex_cache_ex(pattern, locale_aware)`.
    pub compile: fn(&[u8], bool) -> Compiled,
    /// `php_pcre_mctx()`'s limits.
    pub config: MatchConfig,
    /// `PCRE_G(error_code) = error`.
    pub set_last_error: fn(PregError),
}

thread_local! {
    static CACHE: RefCell<HashMap<Vec<u8>, Regex>> = RefCell::new(HashMap::new());
    static HOST: RefCell<Option<PcreHost>> = const { RefCell::new(None) };
}

/// Runs `f` with `host` as the PCRE state libmagic uses, as each of
/// ext/fileinfo's functions does in C, where the state is global.
pub fn with_pcre_host<R>(host: PcreHost, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<PcreHost>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            HOST.with(|h| *h.borrow_mut() = previous);
        }
    }
    let _restore = Restore(HOST.with(|h| h.borrow_mut().replace(host)));
    f()
}

fn host() -> Option<PcreHost> {
    HOST.with(|h| *h.borrow())
}

/// The match limits: ext/pcre's, else PCRE's defaults.
fn config() -> MatchConfig {
    host().map_or_else(MatchConfig::default, |h| h.config)
}

/// `PCRE_G(error_code) = error`, when there is a host.
fn set_last_error(error: PregError) {
    if let Some(h) = host() {
        (h.set_last_error)(error);
    }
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
    compile_converted(ms, &pattern, true)
}

/// `pcre_get_compiled_regex_cache_ex(pattern, locale_aware)` of a pattern
/// already in PHP's syntax.
fn compile_converted(ms: &mut MagicSet, pattern: &[u8], locale_aware: bool) -> Option<Regex> {
    let (result, warnings) = match host() {
        Some(h) => (h.compile)(pattern, locale_aware),
        None => (compile_private(pattern), Vec::new()),
    };
    for w in warnings {
        ms.warnings
            .push(Warning::new(String::from_utf8_lossy(&w).into_owned()));
    }
    match result {
        Ok(re) => Some(re),
        Err(msg) => {
            ms.warnings
                .push(Warning::new(String::from_utf8_lossy(&msg).into_owned()));
            None
        }
    }
}

/// The stand-in cache when no [`PcreHost`] is installed.
fn compile_private(pattern: &[u8]) -> Result<Regex, Vec<u8>> {
    if let Some(re) = CACHE.with(|c| c.borrow().get(pattern).cloned()) {
        return Ok(re);
    }
    let re = Regex::compile(pattern).map_err(|e| e.message())?;
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= CACHE_SIZE {
            c.clear();
        }
        c.insert(pattern.to_vec(), re.clone());
    });
    Ok(re)
}

/// `check_fmt()`: whether `fmt` has a `%s` conversion, by matching
/// `~%[-0-9\.]*s~` under PHP's match limits: 1 or 0, or -1 when the
/// pattern does not compile. A match that fails on a limit counts as no
/// conversion (`pcre2_match() > 0`), and leaves `preg_last_error()` alone.
pub(crate) fn check_fmt(ms: &mut MagicSet, fmt: &[u8]) -> i32 {
    let fmt = super::file::cstr(fmt);
    if !fmt.contains(&b'%') {
        return 0;
    }
    let Some(re) = compile_converted(ms, b"~%[-0-9\\.]*s~", false) else {
        return -1;
    };
    let spans = php_pcre::match_one_spans(&re, &config(), fmt, false, 0, 0);
    i32::from(matches!(spans.result(), Ok(n) if n > 0))
}

/// `FILE_REGEX`'s `php_pcre_match_impl()`: the offset and length of the
/// first match in `haystack`, `Ok(None)` when there is none. It clears
/// `preg_last_error()` and sets it on a failed match, which is `Err`.
///
/// On a failed match C returns `false` and `magiccheck()` then tests
/// `Z_LVAL(retval)`, which nothing set. It is in practice non-zero, and
/// any non-zero value makes `magiccheck()` return -1 (a positive one finds
/// no match array and takes `error_out`), so a failed match is an error
/// here: a binary test then fails the whole identification ("Failed
/// identify data 0:(null)"), and a text test ends the text tests, as C's
/// output shows with `pcre.backtrack_limit=1`.
pub(crate) fn search(re: &Regex, haystack: &[u8]) -> Result<Option<(usize, usize)>, PregError> {
    set_last_error(PregError::NoError);
    let spans = php_pcre::match_one_spans(re, &config(), haystack, true, 0, 0);
    if let Some(e) = spans.last_error() {
        set_last_error(e);
    }
    match spans.result() {
        Err(_) => Err(spans.last_error().unwrap_or(PregError::Internal)),
        Ok(n) if n > 0 => Ok(spans
            .matches()
            .next()
            .and_then(|m| m.span(0))
            .map(|(s, e)| (s, e - s))),
        Ok(_) => Ok(None),
    }
}

/// `php_pcre_replace_impl()` with no limit: the result and the count, or
/// `None` on a matching error. It clears `preg_last_error()` and sets it
/// on a failed match.
pub(crate) fn replace(re: &Regex, subject: &[u8], rep: &[u8]) -> Option<(Vec<u8>, usize)> {
    let out = php_pcre::replace(
        re,
        &config(),
        subject,
        &Replacement::parse(rep),
        php_pcre::limit_from_php(-1),
    );
    set_last_error(out.last_error());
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
        let mut ms = super::super::apprentice::file_ms_alloc(0).expect("magic set");
        for (fmt, want) in [
            (&b"version %s"[..], 1),
            (b"%-10.3s", 1),
            (b"version %d", 0),
            (b"100%", 0),
            (b"%x s", 0),
            (b"no conversion", 0),
            (b"%s\0ignored", 1),
            (b"before\0%s", 0),
        ] {
            assert_eq!(
                check_fmt(&mut ms, fmt),
                want,
                "{:?}",
                String::from_utf8_lossy(fmt)
            );
        }
    }
}
