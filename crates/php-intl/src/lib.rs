// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/intl` for phprust, bound to the system ICU through its C API,
//! with parts of ICU ported to safe Rust and checked against ICU by tests:
//! Unicode normalization ([`norm`]), IDNA and punycode ([`idna`]),
//! grapheme cluster breaks ([`brk`]), message pattern parsing
//! ([`msgpattern`]), the character properties and names behind `IntlChar`
//! ([`uprops`]) and the error code names ([`error`]).
//!
//! The crate exposes plain Rust types mirroring the PHP classes
//! (`NumberFormatter`, `IntlDateFormatter`, `Collator`, …) and functions;
//! the VM wraps them into PHP objects.  Errors follow php-src's intl error
//! model, see [`error`].
#![deny(unsafe_code)]

pub mod error;
pub mod ffi;
pub mod ustr;

pub mod breakiterator;
pub mod brk;
pub mod calendar;
pub mod cnv;
mod cnv_sbcs;
pub mod collator;
pub mod common;
pub mod constants;
pub mod converter;
pub mod dateformat;
pub mod datepatterngenerator;
pub mod grapheme;
pub mod icu4x;
pub mod idn;
pub mod idna;
pub mod intlchar;
pub mod listfmt;
pub mod listformatter;
pub mod locale;
pub mod locdisp;
pub mod msgformat;
pub mod msgpattern;
pub mod norm;
pub mod normalizer;
pub mod numberformatter;
pub mod numfmt;
pub mod rangeformatter;
pub mod rbbi;
pub mod reldateformatter;
pub mod resourcebundle;
pub mod spoof;
pub mod spoofchecker;
pub mod sys;
pub mod timezone;
pub mod transliterator;
pub mod uloc;
pub mod uprops;

pub use error::{Error, ErrorState, IntlError, IntlSettings, Notice, Result, Scope, UErrorCode};
