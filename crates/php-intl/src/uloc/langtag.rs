// Derived from ICU 74.2 icu4c/source/common/uloc_tag.cpp (the subtag
// validators, _addVariantToList, _addAttributeToList, _addExtensionToList,
// _sortVariants, _appendLDMLExtensionAsKeywords, _appendKeywords,
// ultag_parse, ulocimp_forLanguageTag and the LEGACY and REDUNDANT tables).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2009-2015, International Business Machines Corporation and
//   others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! BCP 47 language tags to ICU locale IDs: `ulocimp_forLanguageTag`, which
//! `uloc.cpp` sends IDs with a BCP 47 extension through.

use super::keytype::{to_legacy_key, to_legacy_type};
use crate::error::UErrorCode;

/// `MINLEN`, `SEP`, `PRIVATEUSE`, `LDMLEXT`.
const MINLEN: usize = 2;
const SEP: u8 = b'-';
const PRIVATEUSE: u8 = b'x';
const LDMLEXT: u8 = b'u';
/// `LANG_UND`, `PRIVATEUSE_KEY`, `_POSIX`, `POSIX_KEY`, `POSIX_VALUE`,
/// `LOCALE_ATTRIBUTE_KEY`, `PRIVUSE_VARIANT_PREFIX`, `LOCALE_TYPE_YES`.
const LANG_UND: &[u8] = b"und";
const PRIVATEUSE_KEY: &[u8] = b"x";
const POSIX: &[u8] = b"_POSIX";
const POSIX_KEY: &[u8] = b"va";
const POSIX_VALUE: &[u8] = b"posix";
const LOCALE_ATTRIBUTE_KEY: &[u8] = b"attribute";
const PRIVUSE_VARIANT_PREFIX: &[u8] = b"lvariant";
const LOCALE_TYPE_YES: &[u8] = b"yes";
/// `MAXEXTLANG`, `ULOC_KEYWORD_AND_VALUES_CAPACITY`.
const MAXEXTLANG: usize = 3;
const KEYWORD_AND_VALUES_CAPACITY: usize = 100;

/// The parser states of `ultag_parse`.
const LANG: u32 = 0x0001;
const EXTL: u32 = 0x0002;
const SCRT: u32 = 0x0004;
const REGN: u32 = 0x0008;
const VART: u32 = 0x0010;
const EXTS: u32 = 0x0020;
const EXTV: u32 = 0x0040;
const PRIV: u32 = 0x0080;

/// `LEGACY`: legacy ("grandfathered") tags and their replacements.
const LEGACY: &[(&str, &str)] = &[
    ("art-lojban", "jbo"),
    ("en-gb-oed", "en-gb-oxendict"),
    ("i-ami", "ami"),
    ("i-bnn", "bnn"),
    ("i-hak", "hak"),
    ("i-klingon", "tlh"),
    ("i-lux", "lb"),
    ("i-navajo", "nv"),
    ("i-pwn", "pwn"),
    ("i-tao", "tao"),
    ("i-tay", "tay"),
    ("i-tsu", "tsu"),
    ("no-bok", "nb"),
    ("no-nyn", "nn"),
    ("sgn-be-fr", "sfb"),
    ("sgn-be-nl", "vgt"),
    ("sgn-ch-de", "sgg"),
    ("zh-guoyu", "cmn"),
    ("zh-hakka", "hak"),
    ("zh-min-nan", "nan"),
    ("zh-xiang", "hsn"),
    ("i-default", "en-x-i-default"),
    ("i-enochian", "und-x-i-enochian"),
    ("i-mingo", "see-x-i-mingo"),
    ("zh-min", "nan-x-zh-min"),
];

/// `REDUNDANT`: redundant tags and their preferred values.
const REDUNDANT: &[(&str, &str)] = &[
    ("sgn-br", "bzs"),
    ("sgn-co", "csn"),
    ("sgn-de", "gsg"),
    ("sgn-dk", "dsl"),
    ("sgn-es", "ssp"),
    ("sgn-fr", "fsl"),
    ("sgn-gb", "bfi"),
    ("sgn-gr", "gss"),
    ("sgn-ie", "isg"),
    ("sgn-it", "ise"),
    ("sgn-jp", "jsl"),
    ("sgn-mx", "mfs"),
    ("sgn-ni", "ncs"),
    ("sgn-nl", "dse"),
    ("sgn-no", "nsl"),
    ("sgn-pt", "psr"),
    ("sgn-se", "swl"),
    ("sgn-us", "ase"),
    ("sgn-za", "sfs"),
    ("zh-cmn", "cmn"),
    ("zh-cmn-hans", "cmn-hans"),
    ("zh-cmn-hant", "cmn-hant"),
    ("zh-gan", "gan"),
    ("zh-wuu", "wuu"),
    ("zh-yue", "yue"),
    ("ja-latn-hepburn-heploc", "ja-latn-alalc97"),
];

fn is_alpha(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_alphabetic)
}

fn is_numeric(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_digit)
}

fn is_alnum(s: &[u8]) -> bool {
    s.iter().all(u8::is_ascii_alphanumeric)
}

/// `_isAlphaNumericStringLimitedLength`.
fn is_alnum_len(s: &[u8], min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && is_alnum(s)
}

/// `ultag_isLanguageSubtag`.
fn is_language_subtag(s: &[u8]) -> bool {
    (2..=8).contains(&s.len()) && is_alpha(s)
}

/// `_isExtlangSubtag`.
fn is_extlang_subtag(s: &[u8]) -> bool {
    s.len() == 3 && is_alpha(s)
}

/// `ultag_isScriptSubtag`.
fn is_script_subtag(s: &[u8]) -> bool {
    s.len() == 4 && is_alpha(s)
}

/// `ultag_isRegionSubtag`.
fn is_region_subtag(s: &[u8]) -> bool {
    (s.len() == 2 && is_alpha(s)) || (s.len() == 3 && is_numeric(s))
}

/// `_isVariantSubtag`.
fn is_variant_subtag(s: &[u8]) -> bool {
    is_alnum_len(s, 5, 8) || (s.len() == 4 && s[0].is_ascii_digit() && is_alnum(&s[1..]))
}

/// `_isPrivateuseVariantSubtag`, `_isPrivateuseValueSubtag`.
fn is_privateuse_subtag(s: &[u8]) -> bool {
    is_alnum_len(s, 1, 8)
}

/// `_isExtensionSingleton`.
fn is_extension_singleton(s: &[u8]) -> bool {
    s.len() == 1 && s[0].is_ascii_alphanumeric() && s[0].to_ascii_lowercase() != PRIVATEUSE
}

/// `_isExtensionSubtag`.
fn is_extension_subtag(s: &[u8]) -> bool {
    is_alnum_len(s, 2, 8)
}

/// `ultag_isUnicodeLocaleKey`.
fn is_unicode_locale_key(s: &[u8]) -> bool {
    s.len() == 2 && s[0].is_ascii_alphanumeric() && s[1].is_ascii_alphabetic()
}

/// The parsed tag (`ULanguageTag`).
#[derive(Debug, Default)]
struct LanguageTag {
    language: Vec<u8>,
    extlang: Vec<Vec<u8>>,
    script: Vec<u8>,
    region: Vec<u8>,
    /// In order, without duplicates (`_addVariantToList`).
    variants: Vec<Vec<u8>>,
    /// Sorted by key, without duplicate keys (`_addExtensionToList`).
    extensions: Vec<(Vec<u8>, Vec<u8>)>,
    privateuse: Vec<u8>,
}

/// `_addExtensionToList(first, ext, false)`: a sorted insert, false for a
/// key already there.
fn add_extension(list: &mut Vec<(Vec<u8>, Vec<u8>)>, key: Vec<u8>, value: Vec<u8>) -> bool {
    match list.binary_search_by(|(k, _)| k.cmp(&key)) {
        Ok(_) => false,
        Err(i) => {
            list.insert(i, (key, value));
            true
        }
    }
}

/// `strnicmp(a, b, a.len()) == 0` for a pattern without NULs.
fn starts_with_ignore_case(s: &[u8], prefix: &str) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// The subtag at `start`: its end, and where the next one starts.
fn subtag_end(buf: &[u8], start: usize) -> (usize, Option<usize>) {
    match buf[start..].iter().position(|&c| c == SEP) {
        Some(i) => (start + i, Some(start + i + 1)),
        None => (buf.len(), None),
    }
}

/// `ultag_parse(tag, -1, &parsedLen, status)`: the tag and the parsed
/// length.
#[allow(clippy::too_many_lines)]
fn parse(tag: &[u8]) -> (LanguageTag, usize) {
    let mut t = LanguageTag::default();
    if tag.len() < MINLEN {
        return (t, 0);
    }
    let mut buf = tag.to_vec();
    let mut delta: isize = 0;
    let mut legacy_len = 0;
    for &(legacy, preferred) in LEGACY {
        let len = legacy.len();
        if tag.len() < len || (tag.len() > len && tag[len] != SEP) {
            continue;
        }
        if starts_with_ignore_case(tag, legacy) {
            legacy_len = len;
            buf = preferred.as_bytes().to_vec();
            buf.extend_from_slice(&tag[len..]);
            delta =
                isize::try_from(len).unwrap_or(0) - isize::try_from(preferred.len()).unwrap_or(0);
            break;
        }
    }
    if legacy_len == 0 {
        for &(redundant, preferred) in REDUNDANT {
            let len = redundant.len();
            if starts_with_ignore_case(&buf, redundant) && (buf.len() == len || buf[len] == SEP) {
                let mut b = preferred.as_bytes().to_vec();
                b.extend_from_slice(&buf[len..]);
                buf = b;
                delta = isize::try_from(len - preferred.len()).unwrap_or(0);
                break;
            }
        }
    }

    let mut next = LANG | PRIV;
    let mut p_next = Some(0);
    let mut last_good = 0;
    let mut extension: Option<Vec<u8>> = None;
    let mut ext_value: Option<(usize, usize)> = None;
    let mut privateuse_var = false;

    // Ends the pending extension: false when it is incomplete or a
    // duplicate (parsing stops), else true with `last_good` moved past it.
    let finish = |t: &mut LanguageTag,
                  extension: &mut Option<Vec<u8>>,
                  ext_value: Option<(usize, usize)>,
                  last_good: &mut usize,
                  buf: &[u8]| {
        let Some(key) = extension.take() else {
            return true;
        };
        let Some((vs, ve)) = ext_value else {
            return false;
        };
        if add_extension(&mut t.extensions, key, buf[vs..ve].to_ascii_lowercase()) {
            *last_good = ve;
            true
        } else {
            false
        }
    };

    while let Some(start) = p_next {
        let (end, after) = subtag_end(&buf, start);
        p_next = after;
        let sub = &buf[start..end];
        if next & LANG != 0 && is_language_subtag(sub) {
            t.language = sub.to_ascii_lowercase();
            last_good = end;
            next = SCRT | REGN | VART | EXTS | PRIV;
            if sub.len() <= 3 {
                next |= EXTL;
            }
            continue;
        }
        if next & EXTL != 0 && is_extlang_subtag(sub) {
            t.extlang.push(sub.to_ascii_lowercase());
            last_good = end;
            next = if t.extlang.len() < MAXEXTLANG {
                EXTL | SCRT | REGN | VART | EXTS | PRIV
            } else {
                SCRT | REGN | VART | EXTS | PRIV
            };
            continue;
        }
        if next & SCRT != 0 && is_script_subtag(sub) {
            let mut s = sub.to_ascii_lowercase();
            s[0] = s[0].to_ascii_uppercase();
            t.script = s;
            last_good = end;
            next = REGN | VART | EXTS | PRIV;
            continue;
        }
        if next & REGN != 0 && is_region_subtag(sub) {
            t.region = sub.to_ascii_uppercase();
            last_good = end;
            next = VART | EXTS | PRIV;
            continue;
        }
        if next & VART != 0
            && (is_variant_subtag(sub) || (privateuse_var && is_privateuse_subtag(sub)))
        {
            let v = sub.to_ascii_uppercase();
            if t.variants.contains(&v) {
                break;
            }
            t.variants.push(v);
            last_good = end;
            next = VART | EXTS | PRIV;
            continue;
        }
        if next & EXTS != 0 && is_extension_singleton(sub) {
            if extension.is_some()
                && !finish(&mut t, &mut extension, ext_value, &mut last_good, &buf)
            {
                break;
            }
            extension = Some(sub.to_ascii_lowercase());
            ext_value = None;
            next = EXTV;
            continue;
        }
        if next & EXTV != 0 && is_extension_subtag(sub) {
            ext_value = Some((ext_value.map_or(start, |(s, _)| s), end));
            next = EXTS | EXTV | PRIV;
            continue;
        }
        if next & PRIV != 0 && sub.len() == 1 && sub[0].to_ascii_lowercase() == PRIVATEUSE {
            if extension.is_some()
                && !finish(&mut t, &mut extension, ext_value, &mut last_good, &buf)
            {
                break;
            }
            let Some(priv_start) = p_next else {
                // An empty private use subtag.
                break;
            };
            let mut lvariant = false;
            while let Some(s2) = p_next {
                let (e2, after2) = subtag_end(&buf, s2);
                p_next = after2;
                if buf[s2..].starts_with(PRIVUSE_VARIANT_PREFIX) {
                    lvariant = true;
                    privateuse_var = true;
                    break;
                } else if is_privateuse_subtag(&buf[s2..e2]) {
                    last_good = e2;
                } else {
                    break;
                }
            }
            if lvariant {
                next = VART;
                continue;
            }
            if last_good > priv_start {
                t.privateuse = buf[priv_start..last_good].to_ascii_lowercase();
            }
        }
        // A subtag that fits nowhere ends the parse.
        break;
    }
    if extension.is_some() {
        finish(&mut t, &mut extension, ext_value, &mut last_good, &buf);
    }
    let parsed = isize::try_from(last_good).unwrap_or(0) + delta;
    (t, usize::try_from(parsed).unwrap_or(0))
}

/// `_appendLDMLExtensionAsKeywords`: the keywords of a `-u-` extension
/// value, merged into `append_to`.  `posix_variant` comes in true when
/// the tag has variants, and goes out true for a `va-posix` to write as a
/// variant.
fn append_ldml_extension_as_keywords(
    ldmlext: &[u8],
    append_to: &mut Vec<(Vec<u8>, Vec<u8>)>,
    posix_variant: &mut bool,
) -> Result<(), UErrorCode> {
    let variant_exists = *posix_variant;
    *posix_variant = false;
    let mut kwds: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let subtags: Vec<&[u8]> = if ldmlext.is_empty() {
        Vec::new()
    } else {
        ldmlext.split(|&c| c == SEP).collect()
    };
    // Attributes, before the first key.
    let mut attrs: Vec<&[u8]> = Vec::new();
    let mut attr_buf_used = 0;
    let mut i = 0;
    while i < subtags.len() {
        let tag = subtags[i];
        if is_unicode_locale_key(tag) {
            break;
        }
        if tag.len() < KEYWORD_AND_VALUES_CAPACITY - attr_buf_used {
            attr_buf_used += tag.len() + 1;
        } else {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        // `_addAttributeToList`: sorted, a duplicate dropped.
        if let Err(at) = attrs.binary_search(&tag) {
            attrs.insert(at, tag);
        }
        i += 1;
    }
    if !attrs.is_empty() {
        let value = attrs.join(&SEP);
        if !add_extension(&mut kwds, LOCALE_ATTRIBUTE_KEY.to_vec(), value) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
    }
    // Key-type pairs.
    while i < subtags.len() {
        let bcp_key = subtags[i];
        i += 1;
        let type_start = i;
        while i < subtags.len() && !is_unicode_locale_key(subtags[i]) {
            i += 1;
        }
        let bcp_type = subtags[type_start..i].join(&SEP);
        if bcp_key.len() >= 3 {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        // ICU lowercases a key or type only when it is the (already lower
        // case) input itself; one from the data keeps its case.
        let key = to_legacy_key(bcp_key).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
        let ty = if type_start < i {
            if bcp_type.len() >= 128 {
                return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
            }
            to_legacy_type(&key, &bcp_type).ok_or(UErrorCode::ILLEGAL_ARGUMENT_ERROR)?
        } else {
            LOCALE_TYPE_YES.to_vec()
        };
        if !variant_exists && key == POSIX_KEY && ty == POSIX_VALUE {
            *posix_variant = true;
        } else {
            add_extension(&mut kwds, key, ty);
        }
    }
    for (k, v) in kwds {
        add_extension(append_to, k, v);
    }
    Ok(())
}

/// `_appendKeywords`: the `_POSIX` variant and `@key=value;...` the
/// extensions and private use make.
fn append_keywords(t: &LanguageTag, out: &mut Vec<u8>) -> Result<(), UErrorCode> {
    let mut kwds: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut posix_variant = false;
    for (key, value) in &t.extensions {
        if key.first() == Some(&LDMLEXT) {
            if !t.variants.is_empty() {
                posix_variant = true;
            }
            append_ldml_extension_as_keywords(value, &mut kwds, &mut posix_variant)?;
        } else if !add_extension(&mut kwds, key.clone(), value.clone()) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
    }
    if !t.privateuse.is_empty()
        && !add_extension(&mut kwds, PRIVATEUSE_KEY.to_vec(), t.privateuse.clone())
    {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    if posix_variant {
        out.extend_from_slice(POSIX);
    }
    for (n, (k, v)) in kwds.iter().enumerate() {
        out.push(if n == 0 { b'@' } else { b';' });
        out.extend_from_slice(k);
        out.push(b'=');
        out.extend_from_slice(v);
    }
    Ok(())
}

/// `ulocimp_forLanguageTag(tag, -1, sink, &parsedLength, status)`: the
/// locale ID and the parsed length.  On an error the ID written so far
/// comes with it, as ICU leaves it in the sink.
pub fn for_language_tag(tag: &[u8]) -> (Vec<u8>, usize, UErrorCode) {
    let (mut t, parsed) = parse(tag);
    let mut out = Vec::new();
    let mut is_empty = true;
    let language = t.extlang.first().unwrap_or(&t.language);
    if language.as_slice() != LANG_UND && !language.is_empty() {
        out.extend_from_slice(language);
        is_empty = false;
    }
    if !t.script.is_empty() {
        out.push(b'_');
        is_empty = false;
        out.push(t.script[0].to_ascii_uppercase());
        out.extend_from_slice(&t.script[1..]);
    }
    let no_region = t.region.is_empty();
    if !no_region {
        out.push(b'_');
        is_empty = false;
        out.extend(t.region.iter().map(u8::to_ascii_uppercase));
    }
    // `_sortVariants`.
    t.variants.sort();
    if !t.variants.is_empty() {
        if no_region {
            out.push(b'_');
            is_empty = false;
        }
        for v in &t.variants {
            out.push(b'_');
            out.extend(v.iter().map(u8::to_ascii_uppercase));
        }
    }
    let mut status = UErrorCode::ZERO;
    if !t.extensions.is_empty() || !t.privateuse.is_empty() {
        if is_empty && !t.extensions.is_empty() {
            out.extend_from_slice(LANG_UND);
        }
        if let Err(e) = append_keywords(&t, &mut out) {
            status = e;
        }
    }
    (out, parsed, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tags built from pieces, by a fixed linear congruential sequence.
    #[allow(clippy::too_many_lines)]
    fn generated(n: usize) -> Vec<String> {
        let pieces: &[&str] = &[
            "en",
            "EN",
            "de",
            "zh",
            "und",
            "i",
            "x",
            "u",
            "t",
            "a",
            "1",
            "q",
            "sgn",
            "zh-min",
            "i-default",
            "art-lojban",
            "no-bok",
            "zh-cmn",
            "ja-latn-hepburn-heploc",
            "yue",
            "abc",
            "abcd",
            "abcdefgh",
            "abcdefghi",
            "Latn",
            "hant",
            "US",
            "419",
            "001",
            "1234",
            "1994",
            "posix",
            "fonipa",
            "valencia",
            "lvariant",
            "LVARIANT",
            "lvariantx",
            "ca",
            "co",
            "nu",
            "kn",
            "va",
            "tz",
            "rg",
            "sd",
            "vt",
            "kr",
            "ks",
            "gregory",
            "japanese",
            "phonebk",
            "arab",
            "usnyc",
            "aqams",
            "level4",
            "gbzzzz",
            "0041",
            "latn-digit",
            "true",
            "false",
            "islamicc",
            "attr",
            "zzzz",
            "yes",
            "ab",
            "h0",
            "hybrid",
            "s0",
            "ascii",
            "m0",
            "bgn",
            "x0",
            "foo",
            "",
            "-",
            "--",
            "_",
            "a1",
            "1a",
            "123456789",
        ];
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let parts = 1 + (seed >> 60) as usize;
            let mut tag = String::new();
            let mut s = seed;
            for p in 0..parts {
                s = s
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(p as u64 + 1);
                if p > 0 {
                    tag.push('-');
                }
                tag.push_str(pieces[(s >> 33) as usize % pieces.len()]);
            }
            out.push(tag);
        }
        out
    }

    #[test]
    fn matches_icu4c() {
        let mut tags: Vec<String> = LEGACY
            .iter()
            .chain(REDUNDANT)
            .flat_map(|(a, b)| {
                [
                    (*a).to_owned(),
                    (*b).to_owned(),
                    format!("{a}-u-ca-gregory"),
                ]
            })
            .collect();
        tags.extend(generated(30_000));
        let mut differences = Vec::new();
        for tag in &tags {
            let (v, parsed, st) = for_language_tag(tag.as_bytes());
            let ours = if st.is_failure() {
                Err(st)
            } else {
                Ok((
                    String::from_utf8(v).unwrap(),
                    i32::try_from(parsed).unwrap(),
                ))
            };
            let theirs = crate::sys::loc::for_language_tag(tag);
            if ours != theirs {
                differences.push(format!("{tag:?}: ours {ours:?}, ICU4C {theirs:?}"));
            }
        }
        assert!(
            differences.is_empty(),
            "{} differences:\n{}",
            differences.len(),
            differences[..differences.len().min(40)].join("\n")
        );
    }

    fn id(tag: &str) -> (String, usize, UErrorCode) {
        let (v, n, st) = for_language_tag(tag.as_bytes());
        (String::from_utf8(v).unwrap(), n, st)
    }

    #[test]
    fn tags() {
        let ok = UErrorCode::ZERO;
        assert_eq!(id("en-US"), ("en_US".into(), 5, ok));
        assert_eq!(id("zh-Hant-TW"), ("zh_Hant_TW".into(), 10, ok));
        assert_eq!(
            id("de-DE-u-co-phonebk"),
            ("de_DE@collation=phonebook".into(), 18, ok)
        );
        assert_eq!(id("i-default"), ("en@x=i-default".into(), 9, ok));
        assert_eq!(id("en-u-va-posix"), ("en_POSIX".into(), 13, ok));
        assert_eq!(id("x-abc"), ("@x=abc".into(), 5, ok));
        assert_eq!(id("en-a-bb-x-c"), ("en@a=bb;x=c".into(), 11, ok));
        assert_eq!(
            id("ja-JP-u-ca-japanese"),
            ("ja_JP@calendar=japanese".into(), 19, ok)
        );
        assert_eq!(
            id("en-u-attr-ca-gregory-kn"),
            (
                "en@attribute=attr;calendar=gregorian;colnumeric=yes".into(),
                23,
                ok
            )
        );
    }
}
