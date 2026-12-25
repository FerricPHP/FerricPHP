// Derived from php-src ext/mbstring/php_mbregex.c. Similarity metric to original: 38%
//   Copyright © The PHP Group and Contributors.
//   Author: Tsukada Takuya <tsukada@fminn.nagano.nagano.jp>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Oniguruma, the regex engine behind `mb_ereg*` (ref:
//! `ext/mbstring/php_mbregex.c`; API of `oniguruma.h` 6.9.x), on ferroni, a
//! pure-Rust port of Oniguruma vendored in `ferroni/` (`PATCHES.md` lists
//! the changes made to it for PHP).  No C library is linked.
//!
//! PHP calls Oniguruma directly on the subject bytes in the regex encoding
//! (`mb_regex_encoding()`), so offsets are byte offsets into the original
//! string and no transcoding takes place. This module exposes exactly the
//! calls `php_mbregex.c` makes:
//!
//! * [`Regex::new`] — `onig_new` with PHP's option bits
//!   ([`crate::mbregex::OPTION_IGNORECASE`] …), an encoding from
//!   [`crate::mbregex::ENC_NAME_MAP`] (by index) and a [`Syntax`]; errors
//!   carry `onig_error_code_to_str`'s text (`onig_error.rs`);
//! * [`Regex::search`] / [`Regex::match_at`] — `onig_search_with_param` /
//!   `onig_match_with_param` with a match-stack and retry limit
//!   (`mbstring.regex_stack_limit` / `mbstring.regex_retry_limit`), counted
//!   as Oniguruma 6.9.9 counts them;
//! * [`Regex::names`] — `onig_foreach_name`, in the order of 6.9.9's `st.c`
//!   name table;
//! * the syntax tables `onig_new` reads are 6.9.9's (`onig_syntax.rs`), and
//!   so are the encodings: the single-byte ones (`onig_enc.rs`), EUC-JP,
//!   `Shift_JIS`, Big5, EUC-KR, EUC-CN and EUC-TW (`onig_enc_mb.rs`), and
//!   UTF-16 and UTF-32 (`onig_enc_uni.rs`), plugged into ferroni through its
//!   `Encoding` trait; UTF-8 is ferroni's own;
//! * [`Regex::options`], [`Regex::noname_group_capture_is_active`].

use std::fmt;

use ferroni::oniguruma::{
    OnigMetaCharTableType, OnigOptionType, OnigSyntaxType, RegexType, ONIGERR_MEMORY, ONIG_MISMATCH,
};
use ferroni::regenc::OnigEncoding;
use ferroni::regexec::{self as exec, OnigMatchParam};

use crate::mbregex::Syntax;

/// The Oniguruma version PHP reports as `MB_ONIGURUMA_VERSION`: the
/// behaviour kept is 6.9.9's, the version C PHP links here.
pub fn version() -> String {
    "6.9.9".to_string()
}

#[path = "onig_enc.rs"]
mod enc;

/// The encoding of an [`crate::mbregex::ENC_NAME_MAP`] index: ferroni's
/// UTF-8, and the Rust tables of `onig_enc.rs`, `onig_enc_mb.rs` and
/// `onig_enc_uni.rs` for the others.
fn encoding(mbctype: usize) -> OnigEncoding {
    match mbctype {
        0 => &enc::mb::EUC_JP,
        1 => &ferroni::encodings::ONIG_ENCODING_UTF8,
        2 => &enc::uni::UTF16_BE,
        3 => &enc::uni::UTF16_LE,
        4 => &enc::uni::UTF32_BE,
        5 => &enc::uni::UTF32_LE,
        6 => &enc::mb::SHIFT_JIS,
        7 => &enc::mb::BIG5_ENC,
        8 => &enc::mb::EUC_CN,
        9 => &enc::mb::EUC_TW,
        10 => &enc::mb::EUC_KR,
        // 11 to 27: KOI8-R, ISO-8859-x, ASCII; past them, ASCII as well.
        _ => &enc::ENCODINGS[(mbctype - enc::FIRST).min(enc::ENCODINGS.len() - 1)],
    }
}

/// The C-layout table of an [`crate::mbregex::ENC_NAME_MAP`] index, as
/// the tests hand it to the C functions.
#[cfg(all(test, feature = "onig-oracle"))]
fn encoding_table(mbctype: usize) -> *mut ffi::OnigEncodingType {
    let e: &'static enc::EncodingType = match mbctype {
        0 => &enc::mb::EUC_JP,
        1 => &enc::uni::UTF8,
        2 => &enc::uni::UTF16_BE,
        3 => &enc::uni::UTF16_LE,
        4 => &enc::uni::UTF32_BE,
        5 => &enc::uni::UTF32_LE,
        6 => &enc::mb::SHIFT_JIS,
        7 => &enc::mb::BIG5_ENC,
        8 => &enc::mb::EUC_CN,
        9 => &enc::mb::EUC_TW,
        10 => &enc::mb::EUC_KR,
        _ => &enc::ENCODINGS[(mbctype - enc::FIRST).min(enc::ENCODINGS.len() - 1)],
    };
    std::ptr::from_ref(e)
        .cast::<ffi::OnigEncodingType>()
        .cast_mut()
}

/// The library's `OnigEncoding` of an [`crate::mbregex::ENC_NAME_MAP`]
/// index: the tests' oracle.
#[cfg(all(test, feature = "onig-oracle"))]
fn c_encoding(mbctype: usize) -> *const ffi::OnigEncodingType {
    match mbctype {
        0 => &raw const ffi::OnigEncodingEUC_JP,
        1 => &raw const ffi::OnigEncodingUTF8,
        2 => &raw const ffi::OnigEncodingUTF16_BE,
        3 => &raw const ffi::OnigEncodingUTF16_LE,
        4 => &raw const ffi::OnigEncodingUTF32_BE,
        5 => &raw const ffi::OnigEncodingUTF32_LE,
        6 => &raw const ffi::OnigEncodingSJIS,
        7 => &raw const ffi::OnigEncodingBIG5,
        8 => &raw const ffi::OnigEncodingEUC_CN,
        9 => &raw const ffi::OnigEncodingEUC_TW,
        10 => &raw const ffi::OnigEncodingEUC_KR,
        11 => &raw const ffi::OnigEncodingKOI8_R,
        12 => &raw const ffi::OnigEncodingISO_8859_1,
        13 => &raw const ffi::OnigEncodingISO_8859_2,
        14 => &raw const ffi::OnigEncodingISO_8859_3,
        15 => &raw const ffi::OnigEncodingISO_8859_4,
        16 => &raw const ffi::OnigEncodingISO_8859_5,
        17 => &raw const ffi::OnigEncodingISO_8859_6,
        18 => &raw const ffi::OnigEncodingISO_8859_7,
        19 => &raw const ffi::OnigEncodingISO_8859_8,
        20 => &raw const ffi::OnigEncodingISO_8859_9,
        21 => &raw const ffi::OnigEncodingISO_8859_10,
        22 => &raw const ffi::OnigEncodingISO_8859_11,
        23 => &raw const ffi::OnigEncodingISO_8859_13,
        24 => &raw const ffi::OnigEncodingISO_8859_14,
        25 => &raw const ffi::OnigEncodingISO_8859_15,
        26 => &raw const ffi::OnigEncodingISO_8859_16,
        // 27: "ASCII".
        _ => &raw const ffi::OnigEncodingASCII,
    }
}

/// `OnigSyntaxType`: the operators a syntax has, its behaviour flags, the
/// options it implies and its meta characters.  The tables themselves are
/// Rust statics (`onig_syntax.rs`, dumped from Oniguruma 6.9.9 by
/// `gen/gen_onig_syntax.c`), converted to ferroni's type.
#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SyntaxType {
    op: u32,
    op2: u32,
    behavior: u32,
    options: u32,
    meta_char_table: [u32; 6],
}

#[rustfmt::skip]
#[allow(clippy::unreadable_literal)]
#[path = "onig_syntax.rs"]
mod syntax_tables;

/// A 6.9.9 table as ferroni's `OnigSyntaxType`.
const fn ferroni_syntax(t: &SyntaxType) -> OnigSyntaxType {
    let m = &t.meta_char_table;
    OnigSyntaxType {
        op: t.op,
        op2: t.op2,
        behavior: t.behavior,
        options: OnigOptionType::from_bits_retain(t.options),
        meta_char_table: OnigMetaCharTableType {
            esc: m[0],
            anychar: m[1],
            anytime: m[2],
            zero_or_one_time: m[3],
            one_or_more_time: m[4],
            anychar_anytime: m[5],
        },
    }
}

static JAVA: OnigSyntaxType = ferroni_syntax(&syntax_tables::JAVA);
static GNU_REGEX: OnigSyntaxType = ferroni_syntax(&syntax_tables::GNU_REGEX);
static GREP: OnigSyntaxType = ferroni_syntax(&syntax_tables::GREP);
static EMACS: OnigSyntaxType = ferroni_syntax(&syntax_tables::EMACS);
static RUBY: OnigSyntaxType = ferroni_syntax(&syntax_tables::RUBY);
static PERL: OnigSyntaxType = ferroni_syntax(&syntax_tables::PERL);
static POSIX_BASIC: OnigSyntaxType = ferroni_syntax(&syntax_tables::POSIX_BASIC);
static POSIX_EXTENDED: OnigSyntaxType = ferroni_syntax(&syntax_tables::POSIX_EXTENDED);

/// The 6.9.9 table of a [`Syntax`].
#[cfg(all(test, feature = "onig-oracle"))]
fn syntax_table(syntax: Syntax) -> &'static SyntaxType {
    match syntax {
        Syntax::Java => &syntax_tables::JAVA,
        Syntax::GnuRegex => &syntax_tables::GNU_REGEX,
        Syntax::Grep => &syntax_tables::GREP,
        Syntax::Emacs => &syntax_tables::EMACS,
        Syntax::Ruby => &syntax_tables::RUBY,
        Syntax::Perl => &syntax_tables::PERL,
        Syntax::PosixBasic => &syntax_tables::POSIX_BASIC,
        Syntax::PosixExtended => &syntax_tables::POSIX_EXTENDED,
    }
}

/// The `OnigSyntaxType` of a [`Syntax`] for `onig_new`.
fn syntax_type(syntax: Syntax) -> &'static OnigSyntaxType {
    match syntax {
        Syntax::Java => &JAVA,
        Syntax::GnuRegex => &GNU_REGEX,
        Syntax::Grep => &GREP,
        Syntax::Emacs => &EMACS,
        Syntax::Ruby => &RUBY,
        Syntax::Perl => &PERL,
        Syntax::PosixBasic => &POSIX_BASIC,
        Syntax::PosixExtended => &POSIX_EXTENDED,
    }
}

/// `onig_error_code_to_str` (`onig_error.rs`) for a failed `onig_new` of
/// `pattern` in encoding `mbctype`, quoting the name the error names.
fn compile_error_message(
    code: i32,
    pattern: &[u8],
    par: Option<&[u8]>,
    par_at: Option<usize>,
    mbctype: usize,
) -> Vec<u8> {
    let units = crate::onig_error::Units::of(mbctype);
    let par = par.map(|name| match par_at {
        // The name lies in the pattern, as `einfo->par` points there in C:
        // the decoders may read the pattern past it.
        Some(at) if at + name.len() <= pattern.len() => crate::onig_error::Par {
            pattern,
            start: at,
            end: at + name.len(),
            units,
        },
        _ => crate::onig_error::Par {
            pattern: name,
            start: 0,
            end: name.len(),
            units,
        },
    });
    let mut text = crate::onig_error::error_code_to_str(code, par);
    // PHP prints the buffer with `%s`: a NUL in a quoted name ends it.
    if let Some(nul) = text.iter().position(|&b| b == 0) {
        text.truncate(nul);
    }
    text
}

/// An Oniguruma error code returned by a search (`<= -2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnigError(pub i32);

impl OnigError {
    /// `ONIGERR_MATCH_STACK_LIMIT_OVER`.
    pub const MATCH_STACK_LIMIT_OVER: Self = Self(-15);
    /// `ONIGERR_RETRY_LIMIT_IN_MATCH_OVER`.
    pub const RETRY_LIMIT_IN_MATCH_OVER: Self = Self(-17);
    /// `ONIG_NO_SUPPORT_CONFIG` (`err = -2` in `mb_split`).
    pub const NO_SUPPORT_CONFIG: Self = Self(-2);

    /// The error text (`onig_error_code_to_str`), e.g.
    /// `"match-stack limit over"`.
    pub fn message(self) -> Vec<u8> {
        crate::onig_error::error_code_to_str(self.0, None)
    }
}

/// Per-search limits (`OnigMatchParam`); `None` keeps the library default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MatchLimits {
    /// `onig_set_match_stack_limit_size_of_match_param` (0 = unlimited).
    pub stack: Option<u32>,
    /// `onig_set_retry_limit_in_match_of_match_param`: an `unsigned long`.
    pub retry: Option<std::ffi::c_ulong>,
}

/// `DEFAULT_RETRY_LIMIT_IN_MATCH` of Oniguruma 6.9.9.
const DEFAULT_RETRY_LIMIT_IN_MATCH: u64 = 10_000_000;

impl MatchLimits {
    /// The `OnigMatchParam` of these limits.
    ///
    /// The retry limit is counted as 6.9.9 counts it: a match fails once
    /// the retries exceed the limit (`++counter > limit`), so a limit of 0
    /// fails at the first retry.  Ferroni counts as 6.9.10 does (it fails
    /// when the count reaches the limit, and 0 is unlimited), so it is
    /// given the limit plus one; `u64::MAX`, which 6.9.9 never exceeds,
    /// becomes 0.
    fn param(self) -> OnigMatchParam {
        let mut mp = exec::onig_new_match_param();
        exec::onig_set_match_stack_limit_size_of_match_param(&mut mp, self.stack.unwrap_or(0));
        let retry = self.retry.map_or(DEFAULT_RETRY_LIMIT_IN_MATCH, u64::from);
        exec::onig_set_retry_limit_in_match_of_match_param(&mut mp, retry.wrapping_add(1));
        exec::onig_set_retry_limit_in_search_of_match_param(&mut mp, 0);
        mp
    }
}

/// Match registers: `(beg, end)` byte offsets per group, `None` for a
/// group that did not participate (`ONIG_REGION_NOTPOS`).
pub type Captures = Vec<Option<(usize, usize)>>;

/// Group names in `onig_foreach_name` order with their group numbers.
pub type NameList = Vec<(Vec<u8>, Vec<usize>)>;

/// `str_end_hash` of Oniguruma's `regparse.c`, as `st.c` reduces it.
fn st_hash(name: &[u8]) -> u32 {
    let mut val: u32 = 0;
    for &b in name {
        val = val.wrapping_mul(997).wrapping_add(u32::from(b));
    }
    val.wrapping_add(val >> 5)
}

/// `new_size` of `st.c`: the first prime of its table above `size`.
fn st_new_size(size: usize) -> usize {
    const PRIMES: [usize; 28] = [
        8 + 3,
        16 + 3,
        32 + 5,
        64 + 3,
        128 + 3,
        256 + 27,
        512 + 9,
        1024 + 9,
        2048 + 5,
        4096 + 3,
        8192 + 27,
        16384 + 43,
        32768 + 3,
        65536 + 45,
        131_072 + 29,
        262_144 + 3,
        524_288 + 21,
        1_048_576 + 7,
        2_097_152 + 17,
        4_194_304 + 15,
        8_388_608 + 9,
        16_777_216 + 43,
        33_554_432 + 35,
        67_108_864 + 15,
        134_217_728 + 29,
        268_435_456 + 3,
        536_870_912 + 11,
        1_073_741_824 + 85,
    ];
    let mut newsize = 8;
    for p in PRIMES {
        if newsize > size {
            return p;
        }
        newsize <<= 1;
    }
    PRIMES[PRIMES.len() - 1]
}

/// The order `onig_foreach_name` visits names in Oniguruma 6.9.9: its name
/// table is an `st.c` hash table (`onig_st_init_strend_table_with_size(5)`,
/// `str_end_hash`), which `st_foreach` walks bin by bin, each bin's chain
/// from its newest entry; a table holding more than five entries per bin
/// before an insertion is rehashed into the next prime number of bins.
/// Names are inserted when the parser first meets them, which is the order
/// of their first group numbers.
fn st_order(mut names: NameList) -> NameList {
    names.sort_by_key(|(_, groups)| groups.iter().copied().min().unwrap_or(usize::MAX));
    let mut bins: Vec<Vec<usize>> = vec![Vec::new(); st_new_size(5)];
    let hashes: Vec<u32> = names.iter().map(|(n, _)| st_hash(n)).collect();
    let bin_of = |h: u32, n: usize| usize::try_from(h).unwrap_or(0) % n;
    for (i, &h) in hashes.iter().enumerate() {
        if i / bins.len() > 5 {
            let old = std::mem::take(&mut bins);
            let mut new: Vec<Vec<usize>> = vec![Vec::new(); st_new_size(old.len() + 1)];
            for chain in old {
                // Each chain is kept newest first; rehashing walks it so and
                // pushes each entry at the head of its new chain.
                for e in chain {
                    let b = bin_of(hashes[e], new.len());
                    new[b].insert(0, e);
                }
            }
            bins = new;
        }
        let b = bin_of(h, bins.len());
        bins[b].insert(0, i);
    }
    let mut slots: Vec<Option<(Vec<u8>, Vec<usize>)>> = names.into_iter().map(Some).collect();
    bins.iter()
        .flatten()
        .filter_map(|&i| slots[i].take())
        .collect()
}

/// A compiled Oniguruma regex (`php_mb_regex_t`).
pub struct Regex {
    reg: RegexType,
    mbctype: usize,
    syntax: Syntax,
}

impl fmt::Debug for Regex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Regex")
            .field("mbctype", &self.mbctype)
            .field("syntax", &self.syntax)
            .field("options", &self.options())
            .finish_non_exhaustive()
    }
}

impl Regex {
    /// `onig_new(pattern, options, encoding, syntax)`; `Err` is the
    /// `onig_error_code_to_str` message PHP prints after
    /// `"mbregex compile err: "`. `mbctype` indexes
    /// [`crate::mbregex::ENC_NAME_MAP`].
    pub fn new(
        pattern: &[u8],
        options: u32,
        mbctype: usize,
        syntax: Syntax,
    ) -> Result<Self, Vec<u8>> {
        ferroni::regcomp::onig_new_with_einfo(
            pattern,
            OnigOptionType::from_bits_retain(options),
            encoding(mbctype),
            syntax_type(syntax),
        )
        .map(|reg| Self {
            reg,
            mbctype,
            syntax,
        })
        .map_err(|e| compile_error_message(e.code, pattern, e.par.as_deref(), e.par_at, mbctype))
    }

    /// The [`crate::mbregex::ENC_NAME_MAP`] index it was compiled for
    /// (`onig_get_encoding`).
    pub fn mbctype(&self) -> usize {
        self.mbctype
    }

    /// The syntax it was compiled with (`onig_get_syntax`).
    pub fn syntax(&self) -> Syntax {
        self.syntax
    }

    /// `onig_get_options`: the compile options, including the syntax's
    /// default options that `onig_new` merges in.
    pub fn options(&self) -> u32 {
        exec::onig_get_options(&self.reg).bits()
    }

    /// `onig_noname_group_capture_is_active`: whether plain `(...)` groups
    /// capture (they do not once the pattern has named groups).
    pub fn noname_group_capture_is_active(&self) -> bool {
        exec::onig_noname_group_capture_is_active(&self.reg)
    }

    /// `onig_foreach_name`: every group name with its group numbers, in
    /// the order Oniguruma 6.9.9 visits them (empty without named groups).
    pub fn names(&self) -> NameList {
        let mut out = NameList::new();
        exec::onig_foreach_name(&self.reg, |name, groups| {
            let groups = groups
                .iter()
                .filter_map(|&g| usize::try_from(g).ok())
                .collect();
            out.push((name.to_vec(), groups));
            0
        });
        st_order(out)
    }

    /// `onig_search_with_param(reg, str, end, str + start, end, region, 0,
    /// mp)`: `Ok(None)` is `ONIG_MISMATCH` (also for `start > len`, which
    /// Oniguruma reports as a mismatch), `Err` an error such as
    /// [`OnigError::MATCH_STACK_LIMIT_OVER`].
    pub fn search(
        &self,
        s: &[u8],
        start: usize,
        limits: MatchLimits,
    ) -> Result<Option<Captures>, OnigError> {
        if start > s.len() {
            return Ok(None);
        }
        let mp = limits.param();
        let (code, region) = exec::onig_search_with_param(
            &self.reg,
            s,
            s.len(),
            start,
            s.len(),
            Some(exec::onig_region_new()),
            OnigOptionType::NONE,
            &mp,
        );
        match code {
            ONIG_MISMATCH => Ok(None),
            code if code < 0 => Err(OnigError(code)),
            _ => {
                let Some(region) = region else {
                    return Err(OnigError(ONIGERR_MEMORY));
                };
                let num_regs = usize::try_from(region.num_regs).unwrap_or(0);
                Ok(Some(
                    region
                        .beg
                        .iter()
                        .zip(&region.end)
                        .take(num_regs)
                        .map(
                            |(&beg, &end)| match (usize::try_from(beg), usize::try_from(end)) {
                                (Ok(beg), Ok(end)) => Some((beg, end)),
                                _ => None,
                            },
                        )
                        .collect(),
                ))
            }
        }
    }

    /// `onig_match_with_param(reg, str, end, str + at, NULL, 0, mp)`: the
    /// match length at `at`, `Ok(None)` on a mismatch.
    pub fn match_at(
        &self,
        s: &[u8],
        at: usize,
        limits: MatchLimits,
    ) -> Result<Option<usize>, OnigError> {
        if at > s.len() {
            return Ok(None);
        }
        let mp = limits.param();
        let (r, _) =
            exec::onig_match_with_param(&self.reg, s, s.len(), at, None, OnigOptionType::NONE, &mp);
        match r {
            ONIG_MISMATCH => Ok(None),
            r if r < 0 => Err(OnigError(r)),
            n => Ok(usize::try_from(n).ok()),
        }
    }
}

/// Raw declarations from `oniguruma.h` (6.9.x), for the tests that compare
/// the Rust code with the system libonig (feature `onig-oracle`, which makes
/// `build.rs` link it).
///
/// `unsafe` is needed to call into C; every call site in this file states
/// why its arguments are valid. The encoding and syntax tables are
/// declared `safe`: only their addresses are taken (the types are opaque
/// to Rust), which never reads them; the syntax tables are read only by
/// the test that compares them with the Rust ones.
#[cfg(all(test, feature = "onig-oracle"))]
#[allow(non_camel_case_types, non_upper_case_globals, dead_code)]
mod ffi {
    use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

    /// `OnigEncodingType` (opaque here).
    #[repr(C)]
    pub struct OnigEncodingType {
        _private: [u8; 0],
    }

    /// `OnigSyntaxType` (opaque here).
    #[repr(C)]
    pub struct OnigSyntaxType {
        _private: [u8; 0],
    }

    /// `struct re_pattern_buffer` / `regex_t` (opaque).
    #[repr(C)]
    pub struct OnigRegexType {
        _private: [u8; 0],
    }

    /// `OnigMatchParam` (opaque).
    #[repr(C)]
    pub struct OnigMatchParam {
        _private: [u8; 0],
    }

    /// `struct re_registers` / `OnigRegion`.
    #[repr(C)]
    pub struct OnigRegion {
        pub allocated: c_int,
        pub num_regs: c_int,
        pub beg: *mut c_int,
        pub end: *mut c_int,
        /// `OnigCaptureTreeNode* history_root`.
        pub history_root: *mut c_void,
    }

    /// `OnigErrorInfo`.
    #[repr(C)]
    pub struct OnigErrorInfo {
        pub enc: *mut OnigEncodingType,
        pub par: *mut u8,
        pub par_end: *mut u8,
    }

    /// `ONIG_NORMAL`.
    pub const ONIG_NORMAL: c_int = 0;
    /// `ONIG_MISMATCH`.
    pub const ONIG_MISMATCH: c_int = -1;
    /// `ONIGERR_MEMORY`.
    pub const ONIGERR_MEMORY: c_int = -5;
    /// `ONIG_MAX_ERROR_MESSAGE_LEN`.
    pub const ONIG_MAX_ERROR_MESSAGE_LEN: usize = 90;

    /// The `onig_foreach_name` callback.
    pub type NameFunc = extern "C" fn(
        name: *const u8,
        name_end: *const u8,
        ngroup_num: c_int,
        group_nums: *mut c_int,
        reg: *mut OnigRegexType,
        arg: *mut c_void,
    ) -> c_int;

    unsafe extern "C" {
        pub safe static OnigEncodingASCII: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_1: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_2: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_3: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_4: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_5: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_6: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_7: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_8: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_9: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_10: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_11: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_13: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_14: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_15: OnigEncodingType;
        pub safe static OnigEncodingISO_8859_16: OnigEncodingType;
        pub safe static OnigEncodingUTF8: OnigEncodingType;
        pub safe static OnigEncodingUTF16_BE: OnigEncodingType;
        pub safe static OnigEncodingUTF16_LE: OnigEncodingType;
        pub safe static OnigEncodingUTF32_BE: OnigEncodingType;
        pub safe static OnigEncodingUTF32_LE: OnigEncodingType;
        pub safe static OnigEncodingEUC_JP: OnigEncodingType;
        pub safe static OnigEncodingEUC_TW: OnigEncodingType;
        pub safe static OnigEncodingEUC_KR: OnigEncodingType;
        pub safe static OnigEncodingEUC_CN: OnigEncodingType;
        pub safe static OnigEncodingSJIS: OnigEncodingType;
        pub safe static OnigEncodingKOI8_R: OnigEncodingType;
        pub safe static OnigEncodingBIG5: OnigEncodingType;

        pub safe static OnigSyntaxPosixBasic: OnigSyntaxType;
        pub safe static OnigSyntaxPosixExtended: OnigSyntaxType;
        pub safe static OnigSyntaxEmacs: OnigSyntaxType;
        pub safe static OnigSyntaxGrep: OnigSyntaxType;
        pub safe static OnigSyntaxGnuRegex: OnigSyntaxType;
        pub safe static OnigSyntaxJava: OnigSyntaxType;
        pub safe static OnigSyntaxPerl: OnigSyntaxType;
        pub safe static OnigSyntaxRuby: OnigSyntaxType;

        pub fn onig_init() -> c_int;
        pub fn onig_version() -> *const c_char;
        pub fn onig_error_code_to_str(s: *mut u8, err_code: c_int, ...) -> c_int;
        pub fn onig_error_code_to_format(code: c_int) -> *const c_char;
        pub fn onig_is_error_code_needs_param(code: c_int) -> c_int;
        pub fn onig_new(
            reg: *mut *mut OnigRegexType,
            pattern: *const u8,
            pattern_end: *const u8,
            option: c_uint,
            enc: *mut OnigEncodingType,
            syntax: *mut OnigSyntaxType,
            einfo: *mut OnigErrorInfo,
        ) -> c_int;
        pub fn onig_free(reg: *mut OnigRegexType);
        pub fn onig_search_with_param(
            reg: *mut OnigRegexType,
            str: *const u8,
            end: *const u8,
            start: *const u8,
            range: *const u8,
            region: *mut OnigRegion,
            option: c_uint,
            mp: *mut OnigMatchParam,
        ) -> c_int;
        pub fn onig_match_with_param(
            reg: *mut OnigRegexType,
            str: *const u8,
            end: *const u8,
            at: *const u8,
            region: *mut OnigRegion,
            option: c_uint,
            mp: *mut OnigMatchParam,
        ) -> c_int;
        pub fn onig_region_new() -> *mut OnigRegion;
        pub fn onig_region_free(region: *mut OnigRegion, free_self: c_int);
        pub fn onig_foreach_name(
            reg: *mut OnigRegexType,
            func: NameFunc,
            arg: *mut c_void,
        ) -> c_int;
        pub fn onig_number_of_names(reg: *mut OnigRegexType) -> c_int;
        pub fn onig_noname_group_capture_is_active(reg: *mut OnigRegexType) -> c_int;
        pub fn onig_get_options(reg: *mut OnigRegexType) -> c_uint;
        pub fn onig_new_match_param() -> *mut OnigMatchParam;
        pub fn onig_free_match_param(p: *mut OnigMatchParam);
        pub fn onig_initialize_match_param(mp: *mut OnigMatchParam) -> c_int;
        pub fn onig_set_match_stack_limit_size_of_match_param(
            param: *mut OnigMatchParam,
            limit: c_uint,
        ) -> c_int;
        pub fn onig_set_retry_limit_in_match_of_match_param(
            param: *mut OnigMatchParam,
            limit: c_ulong,
        ) -> c_int;
    }
}

#[cfg(all(test, feature = "onig-oracle"))]
mod oracle_tests {
    use std::ffi::{c_int, CStr};
    use std::ptr;

    use super::*;

    /// The C `onig_error_code_to_str` for `code`, naming all of `name` in
    /// encoding `mbctype`.  Four zero bytes follow the name: the decoders
    /// may read that far past it.
    fn c_error_message(code: c_int, name: Option<&[u8]>, mbctype: usize) -> Vec<u8> {
        let mut pattern = name.unwrap_or_default().to_vec();
        let len = pattern.len();
        pattern.extend_from_slice(&[0; 4]);
        let mut einfo = ffi::OnigErrorInfo {
            enc: encoding_table(mbctype),
            par: ptr::null_mut(),
            par_end: ptr::null_mut(),
        };
        if name.is_some() {
            einfo.par = pattern.as_mut_ptr();
            einfo.par_end = einfo.par.wrapping_add(len);
        }
        let mut buf = [0u8; ffi::ONIG_MAX_ERROR_MESSAGE_LEN + 1];
        // SAFETY: `buf` holds ONIG_MAX_ERROR_MESSAGE_LEN bytes; `einfo`
        // names a live range of `pattern`, padded for the decoders.
        unsafe {
            ffi::onig_error_code_to_str(buf.as_mut_ptr(), code, ptr::from_mut(&mut einfo));
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        buf[..end].to_vec()
    }

    fn rust_error_message(code: c_int, name: Option<&[u8]>, mbctype: usize) -> Vec<u8> {
        let mut pattern = name.unwrap_or_default().to_vec();
        pattern.extend_from_slice(&[0; 4]);
        compile_error_message(code, &pattern, name, name.map(|_| 0), mbctype)
    }

    #[test]
    fn syntax_tables_are_oniguruma_s() {
        let c: [(Syntax, *const ffi::OnigSyntaxType); 8] = [
            (Syntax::Java, &raw const ffi::OnigSyntaxJava),
            (Syntax::GnuRegex, &raw const ffi::OnigSyntaxGnuRegex),
            (Syntax::Grep, &raw const ffi::OnigSyntaxGrep),
            (Syntax::Emacs, &raw const ffi::OnigSyntaxEmacs),
            (Syntax::Ruby, &raw const ffi::OnigSyntaxRuby),
            (Syntax::Perl, &raw const ffi::OnigSyntaxPerl),
            (Syntax::PosixBasic, &raw const ffi::OnigSyntaxPosixBasic),
            (
                Syntax::PosixExtended,
                &raw const ffi::OnigSyntaxPosixExtended,
            ),
        ];
        for (syntax, table) in c {
            // SAFETY: the library's tables are `OnigSyntaxType`s, whose
            // layout `SyntaxType` repeats; nothing writes them.
            let theirs = unsafe { &*table.cast::<SyntaxType>() };
            assert_eq!(syntax_table(syntax), theirs, "{syntax:?}");
        }
    }

    #[test]
    fn error_texts_are_oniguruma_s() {
        for code in -1000..=1000 {
            // SAFETY: the format table is static, NUL-terminated text.
            let format = unsafe { CStr::from_ptr(ffi::onig_error_code_to_format(code)) };
            assert_eq!(
                crate::onig_error::error_code_to_format(code).as_bytes(),
                format.to_bytes(),
                "{code}"
            );
            // SAFETY: no arguments besides the code.
            let needs = unsafe { ffi::onig_is_error_code_needs_param(code) } != 0;
            assert_eq!(
                crate::onig_error::error_code_needs_param(code),
                needs,
                "{code}"
            );
            assert_eq!(
                rust_error_message(code, None, 1),
                c_error_message(code, None, 1),
                "{code}"
            );
            if !needs {
                assert_eq!(OnigError(code).message(), c_error_message(code, None, 1));
            }
        }
    }

    #[test]
    fn quoted_names_are_oniguruma_s() {
        let mut x: u32 = 0x1234_5678;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let fixed: [&[u8]; 8] = [
            b"",
            b"abc",
            b"0123456789012345678901234567890123456789",
            b"\xd8\x00\xdc\x00\x00\x41",
            b"\xd8\x3d\xde\x00\xd8\x3d\xde\x01\xd8\x3d\xde\x02\xd8\x3d\xde\x03",
            b"\x00\x00\x30\x42\xff\xff\xff\xff\x00\x01\xf6\x00",
            b"\xd8\x00\x41",
            "\u{3042}\u{1f600}name".as_bytes(),
        ];
        let mut names: Vec<Vec<u8>> = fixed.iter().map(|n| n.to_vec()).collect();
        for _ in 0..300 {
            let len = next() % 41;
            names.push((0..len).map(|_| next().to_le_bytes()[1]).collect());
        }
        for code in [-215, -216, -217, -218, -219, -220, -223] {
            for mbctype in 0..crate::mbregex::ENC_NAME_MAP.len() {
                assert_eq!(
                    rust_error_message(code, None, mbctype),
                    c_error_message(code, None, mbctype)
                );
                for name in &names {
                    assert_eq!(
                        rust_error_message(code, Some(name), mbctype),
                        c_error_message(code, Some(name), mbctype),
                        "{code} {mbctype} {name:02x?}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mbregex::{name2mbctype, OPTION_IGNORECASE, OPTION_MULTILINE, OPTION_SINGLELINE};
    use std::fmt::Write as _;

    const DEFAULT: u32 = OPTION_MULTILINE | OPTION_SINGLELINE;

    fn utf8() -> usize {
        name2mbctype(b"UTF-8").unwrap()
    }

    fn re(p: &str) -> Regex {
        Regex::new(p.as_bytes(), DEFAULT, utf8(), Syntax::Ruby).unwrap()
    }

    #[test]
    fn encoding_table_follows_enc_name_map() {
        use crate::mbregex::ENC_NAME_MAP;
        assert_eq!(ENC_NAME_MAP.len(), 28);
        for (name, idx) in [
            ("EUC-JP", 0),
            ("UTF-8", 1),
            ("UTF-16", 2),
            ("UTF-16LE", 3),
            ("UCS-4", 4),
            ("UCS-4LE", 5),
            ("SJIS", 6),
            ("BIG5", 7),
            ("EUC-CN", 8),
            ("EUC-TW", 9),
            ("EUC-KR", 10),
            ("KOI8-R", 11),
            ("ISO-8859-1", 12),
            ("ISO-8859-11", 22),
            ("ISO-8859-13", 23),
            ("ISO-8859-16", 26),
            ("ASCII", 27),
        ] {
            assert_eq!(name2mbctype(name.as_bytes()), Some(idx), "{name}");
        }
        // UTF-16LE: "a" is 61 00; a big-endian pattern would not match it.
        let le = Regex::new(b"a\0", DEFAULT, 3, Syntax::Ruby).unwrap();
        assert!(le
            .search(b"a\0", 0, MatchLimits::default())
            .unwrap()
            .is_some());
    }

    #[test]
    fn reports_version() {
        assert_eq!(version(), "6.9.9");
    }

    #[test]
    fn searches_with_byte_offsets() {
        let r = re("(b)(x)?");
        let caps = r
            .search(b"abc", 0, MatchLimits::default())
            .unwrap()
            .unwrap();
        assert_eq!(caps, vec![Some((1, 2)), Some((1, 2)), None]);
        assert_eq!(r.search(b"abc", 2, MatchLimits::default()), Ok(None));
        assert_eq!(r.search(b"abc", 4, MatchLimits::default()), Ok(None));
        assert!(r.noname_group_capture_is_active());
        assert_eq!(r.names(), NameList::new());
    }

    #[test]
    fn matches_in_the_regex_encoding() {
        let euc = name2mbctype(b"EUC-JP").unwrap();
        // HIRAGANA A in EUC-JP is A4 A2; `.` consumes the whole character.
        let r = Regex::new(b"a.b", DEFAULT, euc, Syntax::Ruby).unwrap();
        let caps = r
            .search(b"xa\xA4\xA2b", 0, MatchLimits::default())
            .unwrap()
            .unwrap();
        assert_eq!(caps, vec![Some((1, 5))]);
        assert_eq!(r.mbctype(), euc);
    }

    #[test]
    fn named_groups_disable_plain_capture() {
        let r = re("(?<x>a)(b)(?<y>c)");
        assert!(!r.noname_group_capture_is_active());
        let mut names = r.names();
        names.sort();
        assert_eq!(
            names,
            vec![(b"x".to_vec(), vec![1]), (b"y".to_vec(), vec![2])]
        );
    }

    #[test]
    fn compile_errors_use_oniguruma_text() {
        let e = Regex::new(b"(", DEFAULT, utf8(), Syntax::Ruby).unwrap_err();
        assert_eq!(e, b"end pattern with unmatched parenthesis");
        let e = Regex::new(b"(?<0>a)", DEFAULT, utf8(), Syntax::Ruby).unwrap_err();
        assert_eq!(e, b"invalid group name <0>");
    }

    #[test]
    fn options_include_syntax_defaults() {
        let r = Regex::new(b"a", OPTION_IGNORECASE, utf8(), Syntax::Ruby).unwrap();
        assert_eq!(r.options() & OPTION_IGNORECASE, OPTION_IGNORECASE);
        // Perl syntax turns SINGLELINE on by default.
        let p = Regex::new(b"a", 0, utf8(), Syntax::Perl).unwrap();
        assert_eq!(p.options() & OPTION_SINGLELINE, OPTION_SINGLELINE);
    }

    #[test]
    fn match_stack_limit_is_enforced() {
        // ext/mbstring/tests/mbregex_stack_limit2.phpt
        let s = vec![b' '; 30000];
        let r = re(r"\s+$");
        let low = MatchLimits {
            stack: Some(10000),
            retry: None,
        };
        let err = r.search(&s, 0, low).unwrap_err();
        assert_eq!(err, OnigError::MATCH_STACK_LIMIT_OVER);
        assert_eq!(err.message(), b"match-stack limit over");
        let high = MatchLimits {
            stack: Some(30001),
            retry: None,
        };
        assert!(r.search(&s, 0, high).unwrap().is_some());
    }

    /// The backtrack stack and the retry count are C's: ferroni compiles to
    /// C's instructions (ferroni/PATCHES.md 3 and 4). Expected values from
    /// C PHP 8.5 with libonig 6.9.9 (`mbstring.regex_stack_limit` and
    /// `mbstring.regex_retry_limit`).
    #[test]
    fn limits_count_as_c() {
        let stack = |n| MatchLimits {
            stack: Some(n),
            retry: None,
        };
        let retry = |n| MatchLimits {
            stack: None,
            retry: Some(n),
        };
        let found = |p: &str, s: &[u8], limits| re(p).search(s, 0, limits).map(|m| m.map(|c| c[0]));
        let spaces = vec![b' '; 30000];
        // C's loop pushes once more at the end of the run.
        for limit in [10000, 30000] {
            let got = found(r"\s+$", &spaces, stack(limit));
            assert_eq!(got, Err(OnigError::MATCH_STACK_LIMIT_OVER), "{limit}");
        }
        assert_eq!(
            found(r"\s+$", &spaces, stack(30001)),
            Ok(Some(Some((0, 30000))))
        );
        // `\s+` alone, `\s*$` and an alternation stop as well.
        for p in [
            r"\s+",
            r"\s*$",
            r"a|\s+$",
            r"(?:\s|a)+$",
            r"[ ]+$",
            r"\s+\z",
        ] {
            assert_eq!(
                found(p, &spaces, stack(10000)),
                Err(OnigError::MATCH_STACK_LIMIT_OVER),
                "{p}"
            );
        }
        // PUSH_OR_JUMP_EXACT1 pushes only while the next byte is its own.
        let spaces = vec![b' '; 3000];
        assert_eq!(
            found(" +$", &spaces, stack(3000)),
            Ok(Some(Some((0, 3000))))
        );
        assert_eq!(
            found(" +$", &spaces, stack(400)),
            Err(OnigError::MATCH_STACK_LIMIT_OVER)
        );
        let a = vec![b'a'; 3000];
        assert_eq!(found("a{2,}$", &a, stack(3000)), Ok(Some(Some((0, 3000)))));
        assert_eq!(
            found("a{2,}$", &a, stack(400)),
            Err(OnigError::MATCH_STACK_LIMIT_OVER)
        );
        // A failed attempt at `x` counts two retries (its alternative and the
        // bottom of the stack); C has no start map for `a|\s+$`.
        for limit in [0, 1] {
            assert_eq!(
                found(r"a|\s+$", b"xaab", retry(limit)),
                Err(OnigError::RETRY_LIMIT_IN_MATCH_OVER),
                "{limit}"
            );
        }
        assert_eq!(found(r"a|\s+$", b"xaab", retry(2)), Ok(Some(Some((1, 2)))));
        assert_eq!(
            found(r"(?<=a)b+$", b"xaab", retry(0)),
            Ok(Some(Some((3, 4))))
        );
    }

    /// Under `i` a positive class gains one alternative for each source of a
    /// multi-character fold it holds (ß and ẞ both give "ss"), each a retry
    /// of its own (ferroni/PATCHES.md 11). The smallest
    /// `mbstring.regex_retry_limit` that lets each search finish, from C PHP
    /// 8.5 with libonig 6.9.9.
    #[test]
    fn case_fold_alternatives_count_as_c() {
        let retry = |n| MatchLimits {
            stack: None,
            retry: Some(n),
        };
        for (p, s, least) in [
            (r"(?~[[^q]])", &b"abc ABC"[..], 106),
            (r"(?~ [[^q]])", b"abc ABC", 109),
            (r"[[^q]]*x", b"xxxx", 210),
        ] {
            let r = Regex::new(p.as_bytes(), OPTION_IGNORECASE, utf8(), Syntax::Ruby).unwrap();
            assert_eq!(
                r.search(s, 0, retry(least - 1)).map(|_| ()),
                Err(OnigError::RETRY_LIMIT_IN_MATCH_OVER),
                "{p}"
            );
            assert!(r.search(s, 0, retry(least)).is_ok(), "{p}");
        }
    }

    /// A search whose optimizer is a start-character map (ferroni makes its
    /// attempts in the VM, PATCHES.md 8) under the limits PHP always sets:
    /// both limits trip where they trip in C (values from C PHP 8.5 with
    /// libonig 6.9.9).
    #[test]
    fn map_searches_count_as_c() {
        let limits = |stack, retry| MatchLimits {
            stack: Some(stack),
            retry: Some(retry),
        };
        let found = |p: &str, s: &[u8], limits| re(p).search(s, 0, limits).map(|m| m.map(|c| c[0]));
        // 602 characters of the class after two that are not: the attempt
        // at the run pushes once per character; a group without a
        // backreference pushes nothing, a repeated one once more each.
        let kana = ["x ", &"あい".repeat(300), "ああ"].concat();
        let all = Ok(Some(Some((2, kana.len()))));
        for (p, last_over) in [
            ("[ぁ-ん]+", 602),
            ("([ぁ-ん]+)", 602),
            ("([ぁ-ん])+$", 1205),
        ] {
            let over = found(p, kana.as_bytes(), limits(last_over, 1_000_000));
            assert_eq!(over, Err(OnigError::MATCH_STACK_LIMIT_OVER), "{p}");
            let ok = found(p, kana.as_bytes(), limits(last_over + 1, 1_000_000));
            assert_eq!(ok, all, "{p}");
        }
        // The retry limit of each attempt, with and without groups.
        for (p, s, last_over, at) in [
            (r"[a-z]+\d", "abc abc1", 1, (4, 8)),
            ("([a-z]+)@x", "ab cd@x", 1, (3, 7)),
            ("(?:[a-z]+)x", "ab cd ex", 0, (6, 8)),
        ] {
            let over = found(p, s.as_bytes(), limits(100_000, last_over));
            assert_eq!(over, Err(OnigError::RETRY_LIMIT_IN_MATCH_OVER), "{p}");
            let ok = found(p, s.as_bytes(), limits(100_000, last_over + 1));
            assert_eq!(ok, Ok(Some(Some(at))), "{p}");
        }
    }

    /// C's loops of one single-byte class, which ferroni runs in one VM step
    /// (`PATCHES.md` 9), push, count retries and trip both limits where C
    /// does (values from C PHP 8.5 with libonig 6.9.9).
    #[test]
    fn class_loops_count_as_c() {
        let limits = |stack, retry| MatchLimits {
            stack: Some(stack),
            retry: Some(retry),
        };
        let found = |p: &str, s: &[u8], limits| re(p).search(s, 0, limits).map(|m| m.map(|c| c[0]));
        let b300 = "b".repeat(300);
        // The greedy loop pushes before each character it takes.
        let folded = ["bB".repeat(200), "c".into()].concat();
        let p = "(?i)[a-z]+[A-C]";
        let over = found(p, folded.as_bytes(), limits(401, 1_000_000));
        assert_eq!(over, Err(OnigError::MATCH_STACK_LIMIT_OVER));
        let ok = found(p, folded.as_bytes(), limits(402, 1_000_000));
        assert_eq!(ok, Ok(Some(Some((0, 401)))));
        // The retry limit of each attempt, greedy and possessive loops.
        let words = ["ab ".repeat(100), "z1".into()].concat();
        let folded_b = ["bB".repeat(150), "3".into()].concat();
        for (p, s, last_over, at) in [
            ("[a-z]+[a-c]", [b300.as_str(), "a"].concat(), 1, (0, 301)),
            ("([b]+)[ab]", [b300.as_str(), "a"].concat(), 0, (0, 301)),
            (p, folded, 1, (0, 401)),
            (r"[a-z]+\d", words, 1, (300, 302)),
            (
                r"([a-z]+)@([a-z]+)\.com",
                "mail john@example.com".into(),
                1,
                (5, 21),
            ),
            (r"(?i)[b]+\d", folded_b, 0, (0, 301)),
        ] {
            let over = found(p, s.as_bytes(), limits(100_000, last_over));
            assert_eq!(over, Err(OnigError::RETRY_LIMIT_IN_MATCH_OVER), "{p}");
            let ok = found(p, s.as_bytes(), limits(100_000, last_over + 1));
            assert_eq!(ok, Ok(Some(Some(at))), "{p}");
        }
    }

    /// Under a stack limit, a search's later attempts run on the stack its
    /// earlier attempts grew (6.9.9's `stack_double` from the alloca stack of
    /// 160 entries, kept in the match argument), not on a fresh one (expected
    /// values from C PHP 8.5 with libonig 6.9.9).
    #[test]
    fn stack_capacity_follows_c_history() {
        let limits = |stack| MatchLimits {
            stack: Some(stack),
            retry: Some(1_000_000),
        };
        let found = |p: &str, s: &str, start, stack| {
            re(p)
                .search(s.as_bytes(), start, limits(stack))
                .map(|m| m.map(|c| c[0]))
        };
        let b = |n| "b".repeat(n);
        let folded = ["AbC dEf9 ", &"Q".repeat(300), "7"].concat();
        for (p, s, start, last_over, at) in [
            (
                "([a-z]*)[ab]",
                ["x ", &b(300), "q"].concat(),
                0,
                302,
                (2, 302),
            ),
            (
                "[a-z]*[ab]",
                ["x ", &b(200), "q"].concat(),
                0,
                202,
                (2, 202),
            ),
            (r"(?i)[a-z]+\d", folded, 8, 300, (9, 310)),
        ] {
            let over = found(p, &s, start, last_over);
            assert_eq!(over, Err(OnigError::MATCH_STACK_LIMIT_OVER), "{p}");
            let ok = found(p, &s, start, last_over + 1);
            assert_eq!(ok, Ok(Some(Some(at))), "{p}");
        }
        // A first attempt doubles the alloca stack to 320 entries unchecked.
        let first = found("[a-z]*[ab]", &[b(200), "q".into()].concat(), 0, 150);
        assert_eq!(first, Ok(Some(Some((0, 200)))));
    }

    /// `onig_foreach_name`'s order is 6.9.9's `st.c` table order, rehash
    /// included (expected values from C PHP 8.5 with libonig 6.9.9).
    #[test]
    fn names_follow_st_c_order() {
        let names: Vec<String> = (0..70).map(|i| format!("n{}x", (i * 37) % 101)).collect();
        let pattern: String = names.iter().fold(String::new(), |mut acc, n| {
            let _ = write!(acc, "(?<{n}>a)");
            acc
        });
        let r = re(&pattern);
        let got: Vec<String> = r
            .names()
            .into_iter()
            .map(|(n, _)| String::from_utf8(n).unwrap())
            .collect();
        let want = "n52x,n26x,n87x,n43x,n9x,n70x,n35x,n0x,n96x,n18x,n79x,n53x,n97x,n62x,\
                    n36x,n19x,n10x,n80x,n45x,n28x,n63x,n37x,n2x,n89x,n72x,n46x,n55x,n3x,n99x,\
                    n90x,n29x,n20x,n47x,n12x,n73x,n56x,n30x,n82x,n74x,n39x,n13x,n92x,n22x,n5x,\
                    n83x,n57x,n49x,n40x,n66x,n84x,n93x,n23x,n67x,n76x,n6x,n32x,n100x,n59x,n50x,\
                    n15x,n33x,n42x,n94x,n86x,n16x,n25x,n77x,n69x,n60x,n8x";
        assert_eq!(got.join(","), want);
        let r = re("(?<b>x)(?<a>y)(?<zz>z)(?<b>w)?");
        let got: Vec<(Vec<u8>, Vec<usize>)> = r.names();
        assert_eq!(
            got,
            vec![
                (b"a".to_vec(), vec![2]),
                (b"b".to_vec(), vec![1, 4]),
                (b"zz".to_vec(), vec![3])
            ]
        );
    }

    fn matches(p: &[u8], s: &[u8], options: u32, mbctype: usize) -> bool {
        let r = Regex::new(p, DEFAULT | options, mbctype, Syntax::Ruby).unwrap();
        r.search(s, 0, MatchLimits::default()).unwrap().is_some()
    }

    /// What 6.9.10 changed and C PHP's 6.9.9 does not have (ferroni/PATCHES.md
    /// 5, 6 and 7; expected values from C PHP 8.5 with libonig 6.9.9).
    #[test]
    fn parser_callouts_and_unicode_are_6_9_9s() {
        let error = |p: &[u8], syntax| Regex::new(p, 0, utf8(), syntax).err();
        let found = |p: &[u8], s: &[u8], syntax| {
            let r = Regex::new(p, 0, utf8(), syntax).unwrap();
            r.search(s, 0, MatchLimits::default())
                .unwrap()
                .map(|c| c[0])
        };
        // No built-in callouts: PHP's onig_init() registers none.
        for p in [
            &b"(*FAIL)|b"[..],
            b"(*MAX{2})a",
            b"a(*SKIP)b|ac",
            b"(*COUNT)a",
        ] {
            assert_eq!(
                error(p, Syntax::Perl).as_deref(),
                Some(&b"undefined callout name"[..])
            );
        }
        assert_eq!(
            error(b"(*1x)", Syntax::Perl).as_deref(),
            Some(&b"invalid callout name"[..])
        );
        // A leading `\{3\}` keeps its bytes; `^*` is an invalid target.
        assert_eq!(found(br"\{3\}x", b"{3}x", Syntax::Grep), None);
        assert_eq!(
            found(br"\{3\}x", br"\{3\}x", Syntax::Grep),
            Some(Some((1, 6)))
        );
        for syntax in [Syntax::Grep, Syntax::Emacs, Syntax::PosixBasic] {
            assert_eq!(
                error(b"^*a", syntax).as_deref(),
                Some(&b"target of repeat operator is invalid"[..])
            );
        }
        // Unicode 15.1: Garay (16.0) is no property, U+10D50 no letter, and
        // U+A7CB (16.0) does not fold to U+0264.
        assert_eq!(
            error(br"\p{Garay}", Syntax::Ruby).as_deref(),
            Some(&b"invalid character property name {Garay}"[..])
        );
        assert_eq!(
            found(br"\p{Kawi}", "\u{11F00}".as_bytes(), Syntax::Ruby),
            Some(Some((0, 4)))
        );
        assert_eq!(
            found(b"[[:alpha:]]", "\u{10D50}".as_bytes(), Syntax::Ruby),
            None
        );
        assert_eq!(
            found(br"(?i)\x{A7CB}", "\u{0264}".as_bytes(), Syntax::Ruby),
            None
        );
    }

    /// Case-insensitive classes fold by the encoding's own tables, not by
    /// Unicode's (ferroni/PATCHES.md 1; expected values from C).
    #[test]
    fn case_insensitive_classes_fold_by_the_encoding() {
        let iso5 = name2mbctype(b"ISO-8859-5").unwrap();
        assert!(matches(b"^[\xB0]$", b"\xD0", OPTION_IGNORECASE, iso5));
        assert!(!matches(b"^[\xB0]$", b"\xE0", OPTION_IGNORECASE, iso5));
        assert!(!matches(b"^[^\xB0]$", b"\xD0", OPTION_IGNORECASE, iso5));
        assert!(matches(b"^(?i)[\xC0-\xC2]+$", b"\xE0\xE1\xE2", 0, iso5));
        let latin1 = name2mbctype(b"ISO-8859-1").unwrap();
        assert!(matches(b"^[\xC0]$", b"\xE0", OPTION_IGNORECASE, latin1));
        assert!(matches(b"^[\xDF]$", b"ss", OPTION_IGNORECASE, latin1));
        assert!(!matches(b"^[^\xDF]$", b"ss", OPTION_IGNORECASE, latin1));
        assert!(matches(b"^\xDF$", b"SS", OPTION_IGNORECASE, latin1));
        let euc = name2mbctype(b"EUC-JP").unwrap();
        assert!(!matches(
            b"^[\xA7\xA1]$",
            b"\xA7\xD1",
            OPTION_IGNORECASE,
            euc
        ));
        assert!(!matches(
            b"^[\xA3\xC1]$",
            b"\xA3\xE1",
            OPTION_IGNORECASE,
            euc
        ));
        assert!(matches(b"^[a]$", b"A", OPTION_IGNORECASE, euc));
        let koi8 = name2mbctype(b"KOI8-R").unwrap();
        assert!(matches(b"^[\xE1]$", b"\xC1", OPTION_IGNORECASE, koi8));
        assert!(matches(b"^\xE1$", b"\xC1", OPTION_IGNORECASE, koi8));
    }

    /// The fuzz-found paths where ferroni differed from C PHP 8.5 with libonig
    /// 6.9.9 (ferroni/PATCHES.md 11; expected values from C).
    #[test]
    #[allow(clippy::too_many_lines)] // one table of C's results
    fn other_encodings_conditionals_and_escapes_follow_c() {
        let first = |p: &[u8], s: &[u8], enc: &str| {
            let mbctype = name2mbctype(enc.as_bytes()).unwrap();
            Regex::new(p, DEFAULT, mbctype, Syntax::Ruby).map(|r| {
                r.search(s, 0, MatchLimits::default())
                    .unwrap()
                    .and_then(|c| c[0])
            })
        };
        let error = |e: &str| Err(e.as_bytes().to_vec());
        // UTF-16 and UTF-32 bytes below 0x80 are halves of characters.
        assert_eq!(
            first(b"[\0a\0-\0c\0]\0", b"b\0", "UTF-16LE"),
            Ok(Some((0, 2)))
        );
        assert_eq!(
            first(b"(\0?\0i\0)\0B\0", b"b\0", "UTF-16LE"),
            Ok(Some((0, 2)))
        );
        // A group at 6.9.9's group head (after `(?~`, a conditional's
        // then-part) is no invalid repeat target; elsewhere it is.
        assert_eq!(first(b"(?~(?:\\b)?)", b"ab", "UTF-8"), Ok(Some((0, 0))));
        assert_eq!(first(b"(?~|(?:\\b)?)", b"ab", "UTF-8"), Ok(Some((0, 0))));
        for p in [
            &b"(?:\\b)?"[..],
            b"(?~a(?:\\b)?)",
            b"(?:(?:\\b)?)",
            b"((?:\\b)?)",
        ] {
            assert_eq!(
                first(p, b"ab", "UTF-8"),
                error("target of repeat operator is invalid")
            );
        }
        for p in [&b"(?~(?:\\b)?"[..], b"(?()(?:()|(?=))*"] {
            assert_eq!(
                first(p, b"ab", "UTF-8"),
                error("end pattern with unmatched parenthesis")
            );
        }
        // Only a call outside a `{0}` makes a group called, as C's tune_call2.
        assert_eq!(
            first(b"(((()))()\\g<1>){0}", b"ab", "UTF-8"),
            Ok(Some((0, 0)))
        );
        assert_eq!(first(b"((?:\\g<1>){0})", b"ab", "UTF-8"), Ok(Some((0, 0))));
        for p in [
            &b"(\\g<1>)"[..],
            b"(?<n>\\g<n>){0}\\g<n>",
            b"(\\g<2>){0}(\\g<1>)",
            // A back-reference's group of no byte, or the group under check.
            b"(((())(:?))|(?=\\2(()\\g<0>())))",
            b"((:?)|(?=\\2\\g<0>))",
            b"(a|\\k<1>\\g<1>)",
        ] {
            assert_eq!(first(p, b"ab", "UTF-8"), error("never ending recursion"));
        }
        // A back-reference to a group of a byte or more is no left recursion.
        for p in [
            &b"(((())(:))|(?=\\2(()\\g<0>())))"[..],
            b"((:)|(?=\\2\\g<0>))",
            b"((:)|(?=\\2\\g<1>))",
        ] {
            assert_eq!(first(p, b"x:", "UTF-8"), Ok(Some((1, 2))));
            assert_eq!(first(p, b"abc", "UTF-8"), Ok(None));
        }
        assert_eq!(
            first(b"((a)|(?=\\2|\\2\\g<1>))", b"abc", "UTF-8"),
            Ok(Some((0, 1)))
        );
        // A conditional's option-only group takes the rest of the branch.
        assert_eq!(first(b"(a)(?(1)(?i))b", b"aB", "UTF-8"), Ok(None));
        assert_eq!(first(b"(a)(?(1)(?i))b", b"ab", "UTF-8"), Ok(Some((0, 2))));
        assert_eq!(
            first(b"(a)(?(1)(?x))b c", b"ab c", "UTF-8"),
            Ok(Some((0, 4)))
        );
        assert_eq!(first(b"(a)(?(1)(?i)b|c)", b"aC", "UTF-8"), Ok(Some((0, 2))));
        // Encodings without ctype ranges: print, graph and word take every
        // multibyte character.
        assert_eq!(
            first(b"\\p{Print}", b"\xC6\xFC", "EUC-JP"),
            Ok(Some((0, 2)))
        );
        // A look-behind whose every element reduces returns 1 from onig_new.
        assert_eq!(
            first(b"(?<![ab]{,2}c*?)", b"x", "UTF-8"),
            error("undefined error code")
        );
        assert_eq!(
            first(b"(?<!a*b?)", b"x", "UTF-8"),
            error("undefined error code")
        );
        assert_eq!(first(b"(?<=a*)", b"x", "UTF-8"), Ok(Some((0, 0))));
        // `\x` and `\u` at the end of the pattern are letters.
        assert_eq!(first(b"\\x", b"x", "UTF-8"), Ok(Some((0, 1))));
        assert_eq!(first(b"\\u", b"u", "UTF-8"), Ok(Some((0, 1))));
        assert_eq!(first(b"\\x", b"x", "SJIS"), Ok(Some((0, 1))));
        assert_eq!(first(b"[\\x]", b"x", "UTF-8"), Ok(None));
        assert_eq!(
            first(b"[\\u]", b"u", "UTF-8"),
            error("invalid code point value")
        );
        assert_eq!(
            first(b"[f-\\x", b"f", "ISO-8859-1"),
            error("premature end of char-class")
        );
        // A code the encoding cannot hold ends no range in Ruby syntax.
        for enc in ["ISO-8859-1", "EUC-JP"] {
            assert_eq!(
                first(b"[a-\\x{3042}]", b"a", enc),
                error("invalid code point value")
            );
        }
        // POSIX brackets are read as characters, and only letters name one.
        assert_eq!(first(b"[[:a1:]]", b":", "UTF-8"), Ok(Some((0, 1))));
        assert_eq!(first(b"[[:al-pha:]]", b"a", "EUC-JP"), Ok(Some((0, 1))));
        assert_eq!(
            first(b"[[:^:]]", b"a", "UTF-8"),
            error("invalid POSIX bracket type")
        );
        assert_eq!(
            first(b"[[:^:]", b"a", "EUC-JP"),
            error("invalid POSIX bracket type")
        );
        let utf16 = |p: &str| {
            p.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<u8>>()
        };
        assert_eq!(
            first(&utf16("[[:t:]"), b"t\0", "UTF-16LE"),
            error("invalid POSIX bracket type")
        );
        assert_eq!(
            first(&utf16("[[:\u{e9}:]]"), b"\xE9\0", "UTF-16LE"),
            error("invalid POSIX bracket type")
        );
        assert_eq!(
            first(&utf16("[[:upper:][:digit:]]"), b"5\0", "UTF-16LE"),
            Ok(Some((0, 2)))
        );
        assert_eq!(
            first(&utf16("[[:^alpha:]]"), b"1\0", "UTF-16LE"),
            Ok(Some((0, 2)))
        );
        // Nested and intersected classes keep multibyte ranges in every
        // multibyte encoding, not only in Unicode ones.
        assert_eq!(first(b"[[^a]]", b"\xC6\xFC", "EUC-JP"), Ok(Some((0, 2))));
        assert_eq!(first(b"[[^a]]", b"\x93\xFA", "SJIS"), Ok(Some((0, 2))));
        assert_eq!(first(b"[^[^a]]", b"\xC6\xFC", "EUC-JP"), Ok(None));
        assert_eq!(
            first(b"[\xC6\xFC&&[^\\S]]", b"\xC6\xFC", "EUC-JP"),
            Ok(None)
        );
        assert_eq!(first(b"[\\W&&[^a]]", b"\xC6\xFC", "EUC-JP"), Ok(None));
        assert_eq!(
            first(b"[^\x93\xFA&&[^a]]", b"\x96\x7B", "SJIS"),
            Ok(Some((0, 2)))
        );
        // C's unsigned range arithmetic: negating ranges from 0 wraps to
        // every code, and a range from a byte to a character keeps its start.
        assert_eq!(
            first(b"[[^\\x00-\\x{e9}]]", "\u{e9}".as_bytes(), "UTF-8"),
            Ok(Some((0, 2)))
        );
        assert_eq!(
            first(b"[^[^\\x00-\\x{e9}]]", "\u{e9}".as_bytes(), "UTF-8"),
            Ok(None)
        );
        assert_eq!(
            first(b"[[^\\x{01}-\\x{e9}]]", "\u{e9}".as_bytes(), "UTF-8"),
            Ok(None)
        );
        assert_eq!(
            first(&utf16("[[^\\W]]"), b" \0", "UTF-16LE"),
            Ok(Some((0, 2)))
        );
        assert_eq!(
            first(&utf16("[^\u{1e9e}[^\\W[:digit:]]]"), b" \0", "UTF-16LE"),
            Ok(None)
        );
        // A literal `-` in a class is two bytes in UTF-16, a code range.
        for p in ["[^-c]", "[^c-]"] {
            assert_eq!(first(&utf16(p), b"-\0", "UTF-16LE"), Ok(None), "{p}");
        }
        assert_eq!(first(&utf16("[-c]"), b"-\0", "UTF-16LE"), Ok(Some((0, 2))));
        assert_eq!(first(&utf16("[!--]"), b"-\0", "UTF-16LE"), Ok(Some((0, 2))));
        assert_eq!(
            first(&utf16("[c--]"), b"-\0", "UTF-16LE"),
            error("empty range in char class")
        );
        // `\R` in UTF-16: the newlines are code ranges there.
        assert_eq!(
            first(&utf16("\\R"), b"a\0\n\0", "UTF-16LE"),
            Ok(Some((2, 4)))
        );
        // Shift_JIS second bytes include ASCII: U+30A2 is 83 41, no "A".
        for p in [&b"A"[..], b"AB", b"\\x41", b"(?<=A)B"] {
            assert_eq!(first(p, b"\x83\x41\x42", "SJIS"), Ok(None));
        }
        assert_eq!(first(b"A", b"\x83\x41A", "SJIS"), Ok(Some((2, 3))));
    }

    #[test]
    fn anchored_match() {
        let r = re("ab");
        assert_eq!(r.match_at(b"abc", 0, MatchLimits::default()), Ok(Some(2)));
        assert_eq!(r.match_at(b"cab", 0, MatchLimits::default()), Ok(None));
    }
}
