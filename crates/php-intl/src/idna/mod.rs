// Derived from ICU 74.2 icu4c/source/common/uts46.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2010-2015, International Business Machines Corporation and others.
//   All Rights Reserved. Created by Markus W. Scherer.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! UTS #46 IDNA processing in safe Rust: what ICU's
//! `uidna_nameToASCII_UTF8` and `uidna_nameToUnicodeUTF8` compute,
//! including their ASCII fast path, their error bits and the U+FFFD
//! markers they leave in a failed result. The mapping is the UTS #46 form
//! of [`crate::norm`]; the `BiDi`, CONTEXTJ and CONTEXTO rules read
//! [`crate::uprops`].

pub mod punycode;

use crate::error::UErrorCode;
use crate::norm::{self, Form};
use crate::uprops;

/// `UIDNA_*` options.
pub mod options {
    /// `UIDNA_USE_STD3_RULES`
    pub const USE_STD3_RULES: u32 = 2;
    /// `UIDNA_CHECK_BIDI`
    pub const CHECK_BIDI: u32 = 4;
    /// `UIDNA_CHECK_CONTEXTJ`
    pub const CHECK_CONTEXTJ: u32 = 8;
    /// `UIDNA_NONTRANSITIONAL_TO_ASCII`
    pub const NONTRANSITIONAL_TO_ASCII: u32 = 0x10;
    /// `UIDNA_NONTRANSITIONAL_TO_UNICODE`
    pub const NONTRANSITIONAL_TO_UNICODE: u32 = 0x20;
    /// `UIDNA_CHECK_CONTEXTO`
    pub const CHECK_CONTEXTO: u32 = 0x40;
}

/// `UIDNA_ERROR_*` bits.
pub mod errors {
    /// `UIDNA_ERROR_EMPTY_LABEL`
    pub const EMPTY_LABEL: u32 = 1;
    /// `UIDNA_ERROR_LABEL_TOO_LONG`
    pub const LABEL_TOO_LONG: u32 = 2;
    /// `UIDNA_ERROR_DOMAIN_NAME_TOO_LONG`
    pub const DOMAIN_NAME_TOO_LONG: u32 = 4;
    /// `UIDNA_ERROR_LEADING_HYPHEN`
    pub const LEADING_HYPHEN: u32 = 8;
    /// `UIDNA_ERROR_TRAILING_HYPHEN`
    pub const TRAILING_HYPHEN: u32 = 0x10;
    /// `UIDNA_ERROR_HYPHEN_3_4`
    pub const HYPHEN_3_4: u32 = 0x20;
    /// `UIDNA_ERROR_LEADING_COMBINING_MARK`
    pub const LEADING_COMBINING_MARK: u32 = 0x40;
    /// `UIDNA_ERROR_DISALLOWED`
    pub const DISALLOWED: u32 = 0x80;
    /// `UIDNA_ERROR_PUNYCODE`
    pub const PUNYCODE: u32 = 0x100;
    /// `UIDNA_ERROR_LABEL_HAS_DOT`
    pub const LABEL_HAS_DOT: u32 = 0x200;
    /// `UIDNA_ERROR_INVALID_ACE_LABEL`
    pub const INVALID_ACE_LABEL: u32 = 0x400;
    /// `UIDNA_ERROR_BIDI`
    pub const BIDI: u32 = 0x800;
    /// `UIDNA_ERROR_CONTEXTJ`
    pub const CONTEXTJ: u32 = 0x1000;
    /// `UIDNA_ERROR_CONTEXTO_PUNCTUATION`
    pub const CONTEXTO_PUNCTUATION: u32 = 0x2000;
    /// `UIDNA_ERROR_CONTEXTO_DIGITS`
    pub const CONTEXTO_DIGITS: u32 = 0x4000;
}

use errors::{
    BIDI, CONTEXTJ, CONTEXTO_DIGITS, CONTEXTO_PUNCTUATION, DISALLOWED, DOMAIN_NAME_TOO_LONG,
    EMPTY_LABEL, HYPHEN_3_4, INVALID_ACE_LABEL, LABEL_HAS_DOT, LABEL_TOO_LONG,
    LEADING_COMBINING_MARK, LEADING_HYPHEN, PUNYCODE, TRAILING_HYPHEN,
};

/// Severe errors, which usually leave a U+FFFD in the result.
const SEVERE_ERRORS: u32 =
    LEADING_COMBINING_MARK | DISALLOWED | PUNYCODE | LABEL_HAS_DOT | INVALID_ACE_LABEL;

/// UTS #46 data for ASCII: -1 disallowed (under STD3 rules), 0 valid,
/// 1 mapped (an uppercase letter).
#[rustfmt::skip]
static ASCII_DATA: [i8; 128] = [
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,  0,  0, -1,
     0,  0,  0,  0,  0,  0,  0,  0,  0,  0, -1, -1, -1, -1, -1, -1,
    -1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1,
     1,  1,  1,  1,  1,  1,  1,  1,  1,  1,  1, -1, -1, -1, -1, -1,
    -1,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0,
     0,  0,  0,  0,  0,  0,  0,  0,  0,  0,  0, -1, -1, -1, -1, -1,
];

fn ascii_data(c: u16) -> i8 {
    ASCII_DATA.get(usize::from(c)).copied().unwrap_or(0)
}

/// `IDNAInfo`.
#[derive(Debug)]
struct Info {
    errors: u32,
    label_errors: u32,
    is_trans_diff: bool,
    is_bidi: bool,
    is_ok_bidi: bool,
}

/// What `uidna_nameTo{ASCII,Unicode}UTF8` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// Every byte ICU appends to the destination (the capacity aside).
    pub bytes: Vec<u8>,
    /// `UIDNAInfo.errors`
    pub errors: u32,
    /// `UIDNAInfo.isTransitionalDifferent`
    pub is_transitional_different: bool,
    /// The `UErrorCode`: a failure only when a label is too long to
    /// Punycode-encode.
    pub status: UErrorCode,
}

/// `uidna_nameToASCII_UTF8(uidna_openUTS46(options), name)`.
#[must_use]
pub fn name_to_ascii(options: u32, name: &[u8]) -> Converted {
    Uts46 { options }.process_utf8(name, true)
}

/// `uidna_nameToUnicodeUTF8(uidna_openUTS46(options), name)`.
#[must_use]
pub fn name_to_unicode(options: u32, name: &[u8]) -> Converted {
    Uts46 { options }.process_utf8(name, false)
}

fn utf16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn is_lead(c: u16) -> bool {
    (0xD800..=0xDBFF).contains(&c)
}

fn is_trail(c: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&c)
}

/// `U16_NEXT`: the code point at `i` and the index after it.
fn next_cp(s: &[u16], i: usize) -> (u32, usize) {
    let c = s[i];
    if is_lead(c) {
        if let Some(&t) = s.get(i + 1).filter(|&&t| is_trail(t)) {
            let cp = 0x10000 + ((u32::from(c) - 0xD800) << 10) + (u32::from(t) - 0xDC00);
            return (cp, i + 2);
        }
    }
    (u32::from(c), i + 1)
}

/// `U16_PREV`: the code point before `i` and its index.
fn prev_cp(s: &[u16], i: usize) -> (u32, usize) {
    let c = s[i - 1];
    if is_trail(c) && i >= 2 && is_lead(s[i - 2]) {
        let l = s[i - 2];
        let cp = 0x10000 + ((u32::from(l) - 0xD800) << 10) + (u32::from(c) - 0xDC00);
        return (cp, i - 2);
    }
    (u32::from(c), i - 1)
}

/// `dest.replace(start, length, label)`; the new label length.
fn replace_label(dest: &mut Vec<u16>, start: usize, length: usize, label: &[u16]) -> usize {
    dest.splice(start..start + length, label.iter().copied());
    label.len()
}

struct Uts46 {
    options: u32,
}

impl Uts46 {
    /// `UTS46::processUTF8(src, isLabel=false, toASCII, …)`.
    #[allow(clippy::too_many_lines)]
    fn process_utf8(&self, src: &[u8], to_ascii: bool) -> Converted {
        let mut info = Info {
            errors: 0,
            label_errors: 0,
            is_trans_diff: false,
            is_bidi: false,
            is_ok_bidi: true,
        };
        let mut status = UErrorCode::ZERO;
        let mut out: Vec<u8> = Vec::with_capacity(src.len() + 8);
        if src.is_empty() {
            info.errors |= EMPTY_LABEL;
            return finish(out, &info, status);
        }
        let mut dest: Vec<u16>;
        let mut label_start = 0;
        if src.len() <= 256 {
            // ASCII fast path.
            let mut dest_array = vec![0u8; src.len()];
            let disallow_non_ldh_dot = self.options & options::USE_STD3_RULES != 0;
            let mut i = 0;
            loop {
                if i == src.len() {
                    if to_ascii {
                        if i - label_start > 63 {
                            info.label_errors |= LABEL_TOO_LONG;
                        }
                        // There is a trailing dot if label_start == i.
                        if i >= 254 && (i > 254 || label_start < i) {
                            info.errors |= DOMAIN_NAME_TOO_LONG;
                        }
                    }
                    info.errors |= info.label_errors;
                    out.extend_from_slice(&dest_array[..i]);
                    return finish(out, &info, status);
                }
                let c = src[i];
                if c > 0x7F {
                    break;
                }
                let c_data = ascii_data(u16::from(c));
                if c_data > 0 {
                    dest_array[i] = c + 0x20;
                } else if c_data < 0 && disallow_non_ldh_dot {
                    break;
                } else {
                    dest_array[i] = c;
                    if c == b'-' {
                        if i == label_start + 3 && src[i - 1] == b'-' {
                            // "??--..." is Punycode or forbidden.
                            break;
                        }
                        if i == label_start {
                            info.label_errors |= LEADING_HYPHEN;
                        }
                        if i + 1 == src.len() || src[i + 1] == b'.' {
                            info.label_errors |= TRAILING_HYPHEN;
                        }
                    } else if c == b'.' {
                        if i == label_start {
                            info.label_errors |= EMPTY_LABEL;
                        }
                        if to_ascii && i - label_start > 63 {
                            info.label_errors |= LABEL_TOO_LONG;
                        }
                        info.errors |= info.label_errors;
                        info.label_errors = 0;
                        label_start = i + 1;
                    }
                }
                i += 1;
            }
            info.errors |= info.label_errors;
            // The processed ASCII prefix of the current label, in UTF-16.
            let mapping_start = i - label_start;
            dest = dest_array[label_start..i]
                .iter()
                .map(|&b| u16::from(b))
                .collect();
            // The previous ASCII labels go out as they are.
            out.extend_from_slice(&dest_array[..label_start]);
            self.process_unicode(
                &utf16(&src[label_start..]),
                mapping_start,
                to_ascii,
                &mut dest,
                &mut info,
                &mut status,
            );
        } else {
            dest = Vec::new();
            self.process_unicode(&utf16(src), 0, to_ascii, &mut dest, &mut info, &mut status);
        }
        out.extend_from_slice(String::from_utf16_lossy(&dest).as_bytes());
        if to_ascii {
            // length == label_start == 254 means a trailing dot (ok) and
            // an empty dest.
            let length = label_start + dest.len();
            if length >= 254
                && dest.iter().all(|&c| c <= 0x7F)
                && (length > 254 || (label_start < 254 && dest[253 - label_start] != 0x2E))
            {
                info.errors |= DOMAIN_NAME_TOO_LONG;
            }
        }
        if info.is_bidi
            && status.is_success()
            && info.errors & SEVERE_ERRORS == 0
            && (!info.is_ok_bidi || (label_start > 0 && !is_ascii_ok_bidi(&src[..label_start])))
        {
            info.errors |= BIDI;
        }
        finish(out, &info, status)
    }

    /// `UTS46::processUnicode(src, labelStart=0, mappingStart, …)`: maps
    /// `src[mapping_start..]` onto `dest` (its already-mapped ASCII
    /// prefix), then checks and converts each label.
    fn process_unicode(
        &self,
        src: &[u16],
        mapping_start: usize,
        to_ascii: bool,
        dest: &mut Vec<u16>,
        info: &mut Info,
        status: &mut UErrorCode,
    ) {
        if mapping_start == 0 {
            *dest = norm::normalize(Form::Uts46, src);
        } else {
            // normalizeSecondAndAppend: the ASCII prefix is normalized.
            dest.extend_from_slice(&src[mapping_start..]);
            *dest = norm::normalize(Form::Uts46, dest);
        }
        let mut do_map_dev_chars = if to_ascii {
            self.options & options::NONTRANSITIONAL_TO_ASCII == 0
        } else {
            self.options & options::NONTRANSITIONAL_TO_UNICODE == 0
        };
        let mut label_start = 0;
        let mut label_limit = 0;
        while label_limit < dest.len() {
            let c = dest[label_limit];
            if c == 0x2E {
                let label_length = label_limit - label_start;
                let new_length =
                    self.process_label(dest, label_start, label_length, to_ascii, info, status);
                info.errors |= info.label_errors;
                info.label_errors = 0;
                if status.is_failure() {
                    return;
                }
                label_start += new_length + 1;
                label_limit = label_start;
                continue;
            } else if c < 0xDF {
                // pass
            } else if c <= 0x200D && (c == 0xDF || c == 0x3C2 || c >= 0x200C) {
                info.is_trans_diff = true;
                if do_map_dev_chars {
                    map_dev_chars(dest, label_start, label_limit);
                    // All deviation characters are mapped now.
                    do_map_dev_chars = false;
                    // c may have been removed: look at label_limit again.
                    continue;
                }
            } else if (0xD800..=0xDFFF).contains(&c) {
                let unpaired = if is_lead(c) {
                    label_limit + 1 == dest.len() || !is_trail(dest[label_limit + 1])
                } else {
                    label_limit == label_start || !is_lead(dest[label_limit - 1])
                };
                if unpaired {
                    info.label_errors |= DISALLOWED;
                    dest[label_limit] = 0xFFFD;
                }
            }
            label_limit += 1;
        }
        // An empty label is fine at the end (0 < label_start == length),
        // nowhere else, nor as the whole name.
        if label_start == 0 || label_start < label_limit {
            self.process_label(
                dest,
                label_start,
                label_limit - label_start,
                to_ascii,
                info,
                status,
            );
            info.errors |= info.label_errors;
        }
    }

    /// `UTS46::processLabel`: checks the label at `dest[start..start +
    /// length]` and replaces it with its result; the new label length.
    #[allow(clippy::too_many_lines)]
    fn process_label(
        &self,
        dest: &mut Vec<u16>,
        start: usize,
        length: usize,
        to_ascii: bool,
        info: &mut Info,
        status: &mut UErrorCode,
    ) -> usize {
        let orig = &dest[start..start + length];
        let was_punycode;
        let mut label: Vec<u16>;
        if length >= 4 && orig[..4] == [0x78, 0x6E, 0x2D, 0x2D] {
            // "xn--": un-Punycode it. "xn--" and "xn--ASCII-" fail the
            // round trip in IDNA2008; "xn---" fails the decoding.
            if length == 4 || (length > 5 && orig[length - 1] == 0x2D) {
                info.label_errors |= INVALID_ACE_LABEL;
                return self.mark_bad_ace_label(dest, start, length, to_ascii, info);
            }
            was_punycode = true;
            let Ok(decoded) = punycode::decode(&orig[4..]) else {
                info.label_errors |= PUNYCODE;
                return self.mark_bad_ace_label(dest, start, length, to_ascii, info);
            };
            // NFC, and only valid or deviation characters: else the
            // mapping changes it.
            if !norm::is_normalized(Form::Uts46, &decoded) {
                info.label_errors |= INVALID_ACE_LABEL;
                return self.mark_bad_ace_label(dest, start, length, to_ascii, info);
            }
            label = decoded;
        } else {
            was_punycode = false;
            label = orig.to_vec();
        }
        if label.is_empty() {
            info.label_errors |= EMPTY_LABEL;
            return replace_label(dest, start, length, &label);
        }
        if label.len() >= 4 && label[2] == 0x2D && label[3] == 0x2D {
            info.label_errors |= HYPHEN_3_4;
        }
        if label[0] == 0x2D {
            info.label_errors |= LEADING_HYPHEN;
        }
        if label[label.len() - 1] == 0x2D {
            info.label_errors |= TRAILING_HYPHEN;
        }
        // STD3 rules, U+FFFD from disallowed characters (or itself in
        // Punycode), and dots from Punycode.
        let disallow_non_ldh_dot = self.options & options::USE_STD3_RULES != 0;
        let mut ored_chars: u16 = 0;
        for c in &mut label {
            if *c <= 0x7F {
                if *c == 0x2E {
                    info.label_errors |= LABEL_HAS_DOT;
                    *c = 0xFFFD;
                } else if disallow_non_ldh_dot && ascii_data(*c) < 0 {
                    info.label_errors |= DISALLOWED;
                    *c = 0xFFFD;
                }
            } else {
                ored_chars |= *c;
                if *c == 0xFFFD {
                    info.label_errors |= DISALLOWED;
                }
            }
        }
        // A leading combining mark, checked last so that its U+FFFD is not
        // reported as disallowed.
        let (c, cp_length) = next_cp(&label, 0);
        if uprops::is_mark(c) {
            info.label_errors |= LEADING_COMBINING_MARK;
            label.splice(0..cp_length, [0xFFFD]);
        }
        if info.label_errors & SEVERE_ERRORS == 0 {
            // Contextual checks only without a severe error's U+FFFD.
            if self.options & options::CHECK_BIDI != 0 && (!info.is_bidi || info.is_ok_bidi) {
                check_label_bidi(&label, info);
            }
            if self.options & options::CHECK_CONTEXTJ != 0
                && ored_chars & 0x200C == 0x200C
                && !is_label_ok_context_j(&label)
            {
                info.label_errors |= CONTEXTJ;
            }
            if self.options & options::CHECK_CONTEXTO != 0 && ored_chars >= 0xB7 {
                check_label_context_o(&label, info);
            }
            if to_ascii {
                if was_punycode {
                    // A Punycode label stays as it is.
                    if length > 63 {
                        info.label_errors |= LABEL_TOO_LONG;
                    }
                    return length;
                } else if ored_chars >= 0x80 {
                    let mut ace = vec![0x78, 0x6E, 0x2D, 0x2D];
                    match punycode::encode(&label) {
                        Ok(p) => ace.extend_from_slice(&p),
                        Err(e) => {
                            *status = e;
                            return length;
                        }
                    }
                    if ace.len() > 63 {
                        info.label_errors |= LABEL_TOO_LONG;
                    }
                    return replace_label(dest, start, length, &ace);
                } else if label.len() > 63 {
                    info.label_errors |= LABEL_TOO_LONG;
                }
            }
        } else if was_punycode {
            // Leave a bad Punycode label, but make sure it looks invalid.
            info.label_errors |= INVALID_ACE_LABEL;
            return self.mark_bad_ace_label(dest, start, length, to_ascii, info);
        }
        replace_label(dest, start, length, &label)
    }

    /// `UTS46::markBadACELabel`: appends U+FFFD to an all-LDH ACE label
    /// (and, under STD3 rules, replaces disallowed ASCII with it).
    fn mark_bad_ace_label(
        &self,
        dest: &mut Vec<u16>,
        start: usize,
        length: usize,
        to_ascii: bool,
        info: &mut Info,
    ) -> usize {
        let disallow_non_ldh_dot = self.options & options::USE_STD3_RULES != 0;
        let mut is_ascii = true;
        let mut only_ldh = true;
        for s in &mut dest[start + 4..start + length] {
            let c = *s;
            if c <= 0x7F {
                if c == 0x2E {
                    info.label_errors |= LABEL_HAS_DOT;
                    *s = 0xFFFD;
                    is_ascii = false;
                    only_ldh = false;
                } else if ascii_data(c) < 0 {
                    only_ldh = false;
                    if disallow_non_ldh_dot {
                        *s = 0xFFFD;
                        is_ascii = false;
                    }
                }
            } else {
                is_ascii = false;
                only_ldh = false;
            }
        }
        if only_ldh {
            dest.insert(start + length, 0xFFFD);
            length + 1
        } else {
            if to_ascii && is_ascii && length > 63 {
                info.label_errors |= LABEL_TOO_LONG;
            }
            length
        }
    }
}

fn finish(bytes: Vec<u8>, info: &Info, status: UErrorCode) -> Converted {
    Converted {
        bytes,
        errors: info.errors,
        is_transitional_different: info.is_trans_diff,
        status,
    }
}

/// `UTS46::mapDevChars`: maps the deviation characters from
/// `mapping_start` on (ß to ss, ς to σ, ZWJ and ZWNJ removed), then
/// normalizes again from `label_start`.
fn map_dev_chars(dest: &mut Vec<u16>, label_start: usize, mapping_start: usize) {
    let mut mapped = Vec::with_capacity(dest.len() + 1);
    mapped.extend_from_slice(&dest[..mapping_start]);
    let mut did_map = false;
    for &c in &dest[mapping_start..] {
        match c {
            0xDF => {
                did_map = true;
                mapped.extend_from_slice(&[0x73, 0x73]);
            }
            0x3C2 => {
                did_map = true;
                mapped.push(0x3C3);
            }
            0x200C | 0x200D => did_map = true,
            _ => mapped.push(c),
        }
    }
    *dest = mapped;
    if did_map {
        // The mapping may have made the text un-NFC.
        let normalized = norm::normalize(Form::Uts46, &dest[label_start..]);
        dest.truncate(label_start);
        dest.extend_from_slice(&normalized);
    }
}

const fn mask(dir: u8) -> u32 {
    1 << dir
}

const L_MASK: u32 = mask(uprops::bidi::L);
const R_AL_MASK: u32 = mask(uprops::bidi::R) | mask(uprops::bidi::AL);
const L_R_AL_MASK: u32 = L_MASK | R_AL_MASK;
const R_AL_AN_MASK: u32 = R_AL_MASK | mask(uprops::bidi::AN);
const EN_AN_MASK: u32 = mask(uprops::bidi::EN) | mask(uprops::bidi::AN);
const R_AL_EN_AN_MASK: u32 = R_AL_MASK | EN_AN_MASK;
const L_EN_MASK: u32 = L_MASK | mask(uprops::bidi::EN);
const ES_CS_ET_ON_BN_NSM_MASK: u32 = mask(uprops::bidi::ES)
    | mask(uprops::bidi::CS)
    | mask(uprops::bidi::ET)
    | mask(uprops::bidi::ON)
    | mask(uprops::bidi::BN)
    | mask(uprops::bidi::NSM);
const L_EN_ES_CS_ET_ON_BN_NSM_MASK: u32 = L_EN_MASK | ES_CS_ET_ON_BN_NSM_MASK;
const R_AL_AN_EN_ES_CS_ET_ON_BN_NSM_MASK: u32 = R_AL_MASK | EN_AN_MASK | ES_CS_ET_ON_BN_NSM_MASK;

fn dir_mask(c: u32) -> u32 {
    mask(uprops::char_direction(c))
}

/// `UTS46::checkLabelBiDi`: the IDNA2008 `BiDi` rule over the whole label,
/// and whether it is an RTL label.
fn check_label_bidi(label: &[u16], info: &mut Info) {
    let (c, mut i) = next_cp(label, 0);
    let first_mask = dir_mask(c);
    // 1. The first character must be L, R or AL.
    if first_mask & !L_R_AL_MASK != 0 {
        info.is_ok_bidi = false;
    }
    // The last non-NSM character.
    let mut end = label.len();
    let last_mask = loop {
        if i >= end {
            break first_mask;
        }
        let (c, at) = prev_cp(label, end);
        end = at;
        let dir = uprops::char_direction(c);
        if dir != uprops::bidi::NSM {
            break mask(dir);
        }
    };
    // 3. An RTL label ends with R, AL, EN or AN (then NSMs); 6. an LTR
    // label with L or EN.
    let bad_end = if first_mask & L_MASK != 0 {
        last_mask & !L_EN_MASK != 0
    } else {
        last_mask & !R_AL_EN_AN_MASK != 0
    };
    if bad_end {
        info.is_ok_bidi = false;
    }
    // The characters in between.
    let mut m = first_mask | last_mask;
    while i < end {
        let (c, at) = next_cp(label, i);
        i = at;
        m |= dir_mask(c);
    }
    if first_mask & L_MASK != 0 {
        // 5. LTR: only L, EN, ES, CS, ET, ON, BN and NSM.
        if m & !L_EN_ES_CS_ET_ON_BN_NSM_MASK != 0 {
            info.is_ok_bidi = false;
        }
    } else {
        // 2. RTL: only R, AL, AN, EN, ES, CS, ET, ON, BN and NSM; 4. not
        // both EN and AN.
        if m & !R_AL_AN_EN_ES_CS_ET_ON_BN_NSM_MASK != 0 {
            info.is_ok_bidi = false;
        }
        if m & EN_AN_MASK == EN_AN_MASK {
            info.is_ok_bidi = false;
        }
    }
    // A label with R, AL or AN makes the name a BiDi domain name.
    if m & R_AL_AN_MASK != 0 {
        info.is_bidi = true;
    }
}

/// `isASCIIOkBiDi` (UTF-8 version, for the source's ASCII prefix, which
/// ends with a dot): the `BiDi` rule's parts that apply to ASCII labels.
fn is_ascii_ok_bidi(s: &[u8]) -> bool {
    let mut label_start = 0;
    for (i, &c) in s.iter().enumerate() {
        if c == b'.' {
            if i > label_start {
                let c = s[i - 1];
                if !c.is_ascii_alphanumeric() {
                    // The label's last character is not L or EN.
                    return false;
                }
            }
            label_start = i + 1;
        } else if i == label_start {
            if !c.is_ascii_alphabetic() {
                // The label's first character is not L.
                return false;
            }
        } else if c <= 0x20 && (c >= 0x1C || (9..=0xD).contains(&c)) {
            // A B, S or WS character inside the label.
            return false;
        }
    }
    true
}

/// `UTS46::isLabelOkContextJ`: RFC 5892 appendix A.1 and A.2.
fn is_label_ok_context_j(label: &[u16]) -> bool {
    const VIRAMA: u8 = 9;
    for i in 0..label.len() {
        if label[i] == 0x200C {
            // ZWNJ: after a virama, or (Joining_Type:{L,D})(Joining_Type:T)*
            // ZWNJ (Joining_Type:T)*(Joining_Type:{R,D}).
            if i == 0 {
                return false;
            }
            let (mut c, mut j) = prev_cp(label, i);
            if norm::combining_class(c) == VIRAMA {
                continue;
            }
            loop {
                let t = uprops::joining_type(c);
                if t == uprops::jt::TRANSPARENT {
                    if j == 0 {
                        return false;
                    }
                    (c, j) = prev_cp(label, j);
                } else if t == uprops::jt::LEFT_JOINING || t == uprops::jt::DUAL_JOINING {
                    break;
                } else {
                    return false;
                }
            }
            let mut j = i + 1;
            loop {
                if j == label.len() {
                    return false;
                }
                let (c, at) = next_cp(label, j);
                j = at;
                let t = uprops::joining_type(c);
                if t == uprops::jt::TRANSPARENT {
                    // skip
                } else if t == uprops::jt::RIGHT_JOINING || t == uprops::jt::DUAL_JOINING {
                    break;
                } else {
                    return false;
                }
            }
        } else if label[i] == 0x200D {
            // ZWJ: only after a virama.
            if i == 0 {
                return false;
            }
            let (c, _) = prev_cp(label, i);
            if norm::combining_class(c) != VIRAMA {
                return false;
            }
        }
    }
    true
}

/// `UTS46::checkLabelContextO`: RFC 5892 appendix A.3 to A.9.
fn check_label_context_o(label: &[u16], info: &mut Info) {
    let label_end = label.len() - 1; // inclusive
    let mut arabic_digits = 0; // -1 for 066x, +1 for 06Fx
    for i in 0..=label_end {
        let c = label[i];
        if c < 0xB7 {
            // ASCII fast path
        } else if c <= 0x6F9 {
            if c == 0xB7 {
                // MIDDLE DOT: between two l.
                if !(0 < i && label[i - 1] == 0x6C && i < label_end && label[i + 1] == 0x6C) {
                    info.label_errors |= CONTEXTO_PUNCTUATION;
                }
            } else if c == 0x375 {
                // GREEK LOWER NUMERAL SIGN (KERAIA): before Greek.
                let greek = i < label_end
                    && uprops::script(next_cp(label, i + 1).0) == uprops::script::GREEK;
                if !greek {
                    info.label_errors |= CONTEXTO_PUNCTUATION;
                }
            } else if c == 0x5F3 || c == 0x5F4 {
                // HEBREW PUNCTUATION GERESH and GERSHAYIM: after Hebrew.
                let hebrew = 0 < i && uprops::script(prev_cp(label, i).0) == uprops::script::HEBREW;
                if !hebrew {
                    info.label_errors |= CONTEXTO_PUNCTUATION;
                }
            } else if 0x660 <= c {
                // ARABIC-INDIC DIGITS and EXTENDED ARABIC-INDIC DIGITS
                // do not mix.
                if c <= 0x669 {
                    if arabic_digits > 0 {
                        info.label_errors |= CONTEXTO_DIGITS;
                    }
                    arabic_digits = -1;
                } else if 0x6F0 <= c {
                    if arabic_digits < 0 {
                        info.label_errors |= CONTEXTO_DIGITS;
                    }
                    arabic_digits = 1;
                }
            }
        } else if c == 0x30FB {
            // KATAKANA MIDDLE DOT: with Hiragana, Katakana or Han.
            let mut j = 0;
            loop {
                if j > label_end {
                    info.label_errors |= CONTEXTO_PUNCTUATION;
                    break;
                }
                let (c, at) = next_cp(label, j);
                j = at;
                let s = uprops::script(c);
                if s == uprops::script::HIRAGANA
                    || s == uprops::script::KATAKANA
                    || s == uprops::script::HAN
                {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
