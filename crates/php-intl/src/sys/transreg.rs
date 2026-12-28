// Derived from ICU 74.2 icu4c/source/i18n/transreg.cpp (TransliteratorSpec,
// TransliteratorRegistry::find), i18n/tridpars.cpp (IDtoSTV) and
// i18n/anytrans.cpp (scriptNameToCode, AnyTransliterator::registerIDs).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (c) 2001-2014, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (c) 2002-2014, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! What a `Source-Target/Variant` id names: one of the transliterators in
//! code (`Any-Upper`), a rule set of CLDR's, which ICU4X has under a BCP 47
//! id, or `Any-Script`, which picks a rule set for each script in the text.
//! A script may be written by its long or short name, or as a locale that
//! uses it (`ru-Latin` is `Cyrillic-Latin`).

use crate::uloc::script_codes;
use crate::uprops::{prop, property_value_enum, property_value_name};

/// `U_LONG_PROPERTY_NAME`.
const LONG_NAME: i32 = 1;

/// What an id names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A transliterator in code, by its id in lower case.
    Code(String),
    /// A rule set, by its BCP 47 id.
    Rules(&'static str),
    /// A rule set ICU4X has no id for, as rules.
    Text(&'static str),
    /// To `target` from any script but `script`, its own.
    AnyScript { target: String, script: i32 },
}

/// The transliterators in code.
const CODE: [&str; 25] = [
    "any-hex",
    "any-hex/c",
    "any-hex/java",
    "any-hex/perl",
    "any-hex/unicode",
    "any-hex/xml",
    "any-hex/xml10",
    "any-lower",
    "any-name",
    "any-nfc",
    "any-nfd",
    "any-nfkc",
    "any-nfkd",
    "any-null",
    "any-remove",
    "any-title",
    "any-upper",
    "hex-any",
    "hex-any/c",
    "hex-any/java",
    "hex-any/perl",
    "hex-any/unicode",
    "hex-any/xml",
    "hex-any/xml10",
    "name-any",
];

/// The tones of Pinyin (CLDR's Pinyin-NumericPinyin.xml).
const DIGITS_TO_TONES: &str = "1 > \u{304}; 2 > \u{301}; 3 > \u{30C}; 4 > \u{300}; 5 > ;";
const TONES_TO_DIGITS: &str = "\u{304} > 1; \u{301} > 2; \u{30C} > 3; \u{300} > 4;";

/// `IDtoSTV()` of an id in the form `S-T` or `S-T/V`.
fn pieces(id: &str) -> (&str, &str, &str) {
    let (source, rest) = id.split_once('-').unwrap_or(("any", id));
    let (target, variant) = rest.split_once('/').unwrap_or((rest, ""));
    (source, target, variant)
}

/// The entry registered under just this id (in lower case).
fn exact(id: &str) -> Option<Entry> {
    if CODE.contains(&id) {
        return Some(Entry::Code(id.to_owned()));
    }
    if let Some(bcp) = rule_set(id) {
        return Some(Entry::Rules(bcp));
    }
    match id {
        "digit-tone" | "numericpinyin-pinyin" => return Some(Entry::Text(DIGITS_TO_TONES)),
        "tone-digit" | "pinyin-numericpinyin" => return Some(Entry::Text(TONES_TO_DIGITS)),
        _ => {}
    }
    let (source, target, variant) = pieces(id);
    if source != "any" {
        return None;
    }
    let script = any_script(target, Some(variant))?;
    Some(Entry::AnyScript {
        target: id["any-".len()..].to_owned(),
        script,
    })
}

fn rule_set(id: &str) -> Option<&'static str> {
    RULE_SETS
        .binary_search_by_key(&id, |r| r.0)
        .ok()
        .map(|i| RULE_SETS[i].1)
}

/// The script of `target` if `Any-target` exists: a script's name, or a
/// locale with one script, that some rule set leads to (with `variant`, if
/// one is asked for).
fn any_script(target: &str, variant: Option<&str>) -> Option<i32> {
    if target == "any" {
        // ICU takes it for the language of that code, written in Latin.
        return variant
            .is_none_or(str::is_empty)
            .then(|| property_value_enum(prop::SCRIPT, b"Latn"));
    }
    let long = script_name(property_value_enum(prop::SCRIPT, target.as_bytes()));
    if long.as_deref() == Some("latin") && variant.is_some_and(|v| !v.is_empty()) {
        // ICU asks the first source it finds, which has no variant.
        return None;
    }
    let found = RULE_SETS.iter().any(|(id, _)| {
        let (s, t, v) = pieces(id);
        s != "any"
            && (t == target || Some(t) == long.as_deref())
            && variant.is_none_or(|want| want == v)
    });
    match script_codes(target.as_bytes())[..] {
        [script] if found => Some(script),
        _ => None,
    }
}

/// The long name of a script, in lower case.
fn script_name(script: i32) -> Option<String> {
    property_value_name(prop::SCRIPT, script, LONG_NAME).map(str::to_ascii_lowercase)
}

/// `TransliteratorSpec`: what a source or target is looked up as, in turn.
fn names(spec: &str) -> Vec<String> {
    let script = if spec == "any" {
        Some("latin".to_owned())
    } else {
        script_codes(spec.as_bytes())
            .first()
            .and_then(|&s| script_name(s))
    };
    let mut out = Vec::with_capacity(2);
    // The locales with rule sets of their own, and two that ICU takes for
    // such because their parent is the root.
    if matches!(spec, "el" | "en" | "ky_latn" | "sr_latn") || script.is_none() {
        out.push(spec.to_owned());
    }
    out.extend(script);
    out
}

/// `TransliteratorRegistry::find()`: the entry of an id `S-T` or `S-T/V`,
/// else of the scripts behind S and T, with the variant, then without.
pub fn find(id: &str) -> Option<Entry> {
    let id = id.to_ascii_lowercase();
    if let Some(entry) = exact(&id) {
        return Some(entry);
    }
    let (source, target, variant) = pieces(&id);
    let (sources, targets) = (names(source), names(target));
    if !variant.is_empty() {
        let id = format!("{}-{}/{variant}", sources.first()?, targets.first()?);
        if let Some(entry) = exact(&id) {
            return Some(entry);
        }
    }
    targets
        .iter()
        .flat_map(|t| sources.iter().map(move |s| format!("{s}-{t}")))
        .find_map(|id| exact(&id))
}

/// The target registered as the inverse of `Any-target`, where that isn't
/// `target-Any`.
pub fn special_inverse(target: &str) -> Option<&'static str> {
    let target = target.to_ascii_lowercase();
    Some(match target.as_str() {
        "null" | "remove" => "Null",
        "lower" => "Upper",
        "upper" | "title" => "Lower",
        "nfc" | "fcc" => "NFD",
        "nfd" => "NFC",
        "nfkc" => "NFKD",
        "nfkd" => "NFKC",
        "fcd" => "FCD",
        _ => {
            any_script(&target, None)?;
            "Null"
        }
    })
}

/// The ids of ICU's rule sets, in lower case and sorted, with the ids
/// ICU4X has them under. An id of two short names of scripts (`Cyrl-Latn`)
/// isn't here when it is the same rule set as that of the long names.
#[rustfmt::skip]
pub const RULE_SETS: &[(&str, &str)] = &[
    ("accents-any", "und-t-s0-accents"),
    ("am-am_fonipa", "am-fonipa-t-am"),
    ("am-am_latn/bgn", "am-latn-t-am-m0-bgn"),
    ("am-ar", "ar-t-am"),
    ("am-chr", "chr-t-am"),
    ("am-fa", "fa-t-am"),
    ("am_brai-am_ethi", "am-ethi-t-am-brai"),
    ("am_ethi-am_brai", "am-brai-t-am-ethi"),
    ("am_ethi-am_ethi/geminate", "am-ethi-t-am-ethi-m0-geminate"),
    ("am_ethi-d0_morse", "am-ethi-t-d0-morse"),
    ("am_fonipa-am", "am-t-am-fonipa"),
    ("amharic-amharic/geminate", "am-ethi-t-am-ethi-m0-geminate"),
    ("amharic-latin/bgn", "am-latn-t-am-m0-bgn"),
    ("any-accents", "und-t-d0-accents"),
    ("any-publishing", "und-t-d0-publish"),
    ("ar-ar_latn/bgn", "ar-latn-t-ar-m0-bgn"),
    ("arabic-latin", "und-latn-t-und-arab"),
    ("arabic-latin/bgn", "ar-latn-t-ar-m0-bgn"),
    ("armenian-latin", "und-latn-t-und-armn"),
    ("armenian-latin/bgn", "hy-latn-t-hy-m0-bgn"),
    ("ascii-latin", "und-latn-t-s0-ascii"),
    ("az-lower", "az-t-d0-lower"),
    ("az-title", "az-t-d0-title"),
    ("az-upper", "az-t-d0-upper"),
    ("az_cyrl-az/bgn", "az-t-az-cyrl-m0-bgn"),
    ("azerbaijani-latin/bgn", "az-t-az-cyrl-m0-bgn"),
    ("be-be_latn/bgn", "be-latn-t-be-m0-bgn"),
    ("belarusian-latin/bgn", "be-latn-t-be-m0-bgn"),
    ("beng-ur", "ur-t-und-beng"),
    ("bengali-arabic", "und-arab-t-und-beng"),
    ("bengali-devanagari", "und-deva-t-und-beng"),
    ("bengali-gujarati", "und-gujr-t-und-beng"),
    ("bengali-gurmukhi", "und-guru-t-und-beng"),
    ("bengali-kannada", "und-knda-t-und-beng"),
    ("bengali-latin", "und-latn-t-und-beng"),
    ("bengali-malayalam", "und-mlym-t-und-beng"),
    ("bengali-oriya", "und-orya-t-und-beng"),
    ("bengali-tamil", "und-taml-t-und-beng"),
    ("bengali-telugu", "und-telu-t-und-beng"),
    ("bg-bg_latn/bgn", "bg-latn-t-bg-m0-bgn"),
    ("blt-blt_fonipa", "blt-fonipa-t-blt"),
    ("bopomofo-latin", "und-latn-t-und-bopo"),
    ("braille-ethiopic/amharic", "am-ethi-t-am-brai"),
    ("bulgarian-latin/bgn", "bg-latn-t-bg-m0-bgn"),
    ("burmese-latin", "my-latn-t-my"),
    ("byn_ethi-byn_latn/tekie_alibekit", "byn-latn-t-byn-ethi-m0-tekieali"),
    ("byn_ethi-byn_latn/xaleget", "byn-latn-t-byn-ethi-m0-xaleget"),
    ("byn_latn-byn_ethi/tekie_alibekit", "byn-ethi-t-byn-latn-m0-tekieali"),
    ("byn_latn-byn_ethi/xaleget", "byn-ethi-t-byn-latn-m0-xaleget"),
    ("canadianaboriginal-latin", "und-latn-t-und-cans"),
    ("ch-am", "am-t-ch"),
    ("ch-ar", "ar-t-ch"),
    ("ch-ch_fonipa", "ch-fonipa-t-ch"),
    ("ch-chr", "chr-t-ch"),
    ("ch-fa", "fa-t-ch"),
    ("chr-chr_fonipa", "chr-fonipa-t-chr"),
    ("cs-am", "am-t-cs"),
    ("cs-ar", "ar-t-cs"),
    ("cs-chr", "chr-t-cs"),
    ("cs-cs_fonipa", "cs-fonipa-t-cs"),
    ("cs-fa", "fa-t-cs"),
    ("cs-ja", "ja-t-cs"),
    ("cs-ko", "ko-t-cs"),
    ("cs_fonipa-ja", "ja-t-cs-fonipa"),
    ("cs_fonipa-ko", "ko-t-cs-fonipa"),
    ("cy-cy_fonipa", "cy-fonipa-t-cy"),
    ("cyrillic-ethiopic/gutgarts", "und-ethi-t-und-cyrl-m0-gutgarts"),
    ("cyrillic-latin", "und-latn-t-und-cyrl"),
    ("d0_morse-am_ethi", "am-ethi-t-s0-morse"),
    ("de-ascii", "de-t-de-d0-ascii"),
    ("deva-ur", "ur-t-und-deva"),
    ("devanagari-arabic", "und-arab-t-und-deva"),
    ("devanagari-bengali", "und-beng-t-und-deva"),
    ("devanagari-gujarati", "und-gujr-t-und-deva"),
    ("devanagari-gurmukhi", "und-guru-t-und-deva"),
    ("devanagari-kannada", "und-knda-t-und-deva"),
    ("devanagari-latin", "und-latn-t-und-deva"),
    ("devanagari-malayalam", "und-mlym-t-und-deva"),
    ("devanagari-oriya", "und-orya-t-und-deva"),
    ("devanagari-tamil", "und-taml-t-und-deva"),
    ("devanagari-telugu", "und-telu-t-und-deva"),
    ("dsb-dsb_fonipa", "dsb-fonipa-t-dsb"),
    ("dv-dv_latn/bgn", "dv-latn-t-dv-m0-bgn"),
    ("el-el_latn/bgn", "el-latn-t-el-m0-bgn"),
    ("el-latin", "und-latn-t-und-grek-m0-ungegn"),
    ("el-lower", "el-t-d0-lower"),
    ("el-upper", "el-t-d0-upper"),
    ("eo-am", "am-t-eo"),
    ("eo-ar", "ar-t-eo"),
    ("eo-chr", "chr-t-eo"),
    ("eo-eo_fonipa", "eo-fonipa-t-eo"),
    ("eo-fa", "fa-t-eo"),
    ("es-am", "am-t-es"),
    ("es-ar", "ar-t-es"),
    ("es-chr", "chr-t-es"),
    ("es-es_fonipa", "es-fonipa-t-es"),
    ("es-fa", "fa-t-es"),
    ("es-ja", "ja-t-es"),
    ("es-zh", "zh-t-es"),
    ("es_419-am", "am-t-es-419"),
    ("es_419-ar", "ar-t-es-419"),
    ("es_419-chr", "chr-t-es-419"),
    ("es_419-fa", "fa-t-es-419"),
    ("es_419-ja", "ja-t-es-419"),
    ("es_419-zh", "zh-t-es-419"),
    ("es_fonipa-am", "am-t-es-fonipa"),
    ("es_fonipa-es_419_fonipa", "es-419-fonipa-t-es-fonipa"),
    ("es_fonipa-ja", "ja-t-es-fonipa"),
    ("es_fonipa-zh", "zh-t-es-fonipa"),
    ("ethi-latn/aethiopi", "und-latn-t-und-ethi-m0-aethiopi"),
    ("ethi-latn/aethiopi_geminate", "und-latn-t-und-ethi-m0-aethiopi-geminate"),
    ("ethi-latn/beta_metsehaf_geminate", "und-latn-t-und-ethi-m0-betamets-geminate"),
    ("ethi-sgw_ethi/gurage_2013", "sgw-ethi-t-und-ethi-m0-gurage-2013"),
    ("ethiopic-braille/amharic", "am-brai-t-am-ethi"),
    ("ethiopic-cyrillic/gutgarts", "und-cyrl-t-und-ethi-m0-gutgarts"),
    ("ethiopic-ethiopic/gurage", "sgw-ethi-t-und-ethi-m0-gurage-2013"),
    ("ethiopic-latin", "und-latn-t-und-ethi"),
    ("ethiopic-latin/aethiopica", "und-latn-t-und-ethi-m0-aethiopi"),
    ("ethiopic-latin/aethiopica_geminate", "und-latn-t-und-ethi-m0-aethiopi-geminate"),
    ("ethiopic-latin/alaloc", "und-latn-t-und-ethi-m0-alaloc"),
    ("ethiopic-latin/alaloc_geminate", "und-latn-t-und-ethi-m0-alaloc-geminate"),
    ("ethiopic-latin/beta_metsehaf", "und-latn-t-und-ethi-m0-betamets"),
    ("ethiopic-latin/betametsehaf_geminate", "und-latn-t-und-ethi-m0-betamets-geminate"),
    ("ethiopic-latin/es3842", "und-latn-t-und-ethi-m0-es3842"),
    ("ethiopic-latin/ies_jes_1964", "und-latn-t-und-ethi-m0-iesjes-1964"),
    ("ethiopic-latin/ies_jes_1964_geminate", "und-latn-t-und-ethi-m0-iesjes-1964-geminate"),
    ("ethiopic-latin/lambdin", "und-latn-t-und-ethi-m0-lambdin"),
    ("ethiopic-latin/sera", "und-latn-t-und-ethi-m0-sera"),
    ("ethiopic-latin/williamson", "und-latn-t-und-ethi-m0-williams"),
    ("fa-fa_fonipa", "fa-fonipa-t-fa"),
    ("fa-fa_latn/bgn", "fa-latn-t-fa-m0-bgn"),
    ("fullwidth-halfwidth", "und-t-d0-hwidth"),
    ("geez-musnad", "und-sarb-t-gz-ethi"),
    ("georgian-latin", "und-latn-t-und-geor"),
    ("georgian-latin/bgn", "ka-latn-t-ka-m0-bgn"),
    ("greek-latin", "und-latn-t-und-grek"),
    ("greek-latin/bgn", "el-latn-t-el-m0-bgn"),
    ("greek-latin/ungegn", "und-latn-t-und-grek-m0-ungegn"),
    ("gujarati-arabic", "und-arab-t-und-gujr"),
    ("gujarati-bengali", "und-beng-t-und-gujr"),
    ("gujarati-devanagari", "und-deva-t-und-gujr"),
    ("gujarati-gurmukhi", "und-guru-t-und-gujr"),
    ("gujarati-kannada", "und-knda-t-und-gujr"),
    ("gujarati-latin", "und-latn-t-und-gujr"),
    ("gujarati-malayalam", "und-mlym-t-und-gujr"),
    ("gujarati-oriya", "und-orya-t-und-gujr"),
    ("gujarati-tamil", "und-taml-t-und-gujr"),
    ("gujarati-telugu", "und-telu-t-und-gujr"),
    ("gujr-ur", "ur-t-und-gujr"),
    ("gurage-ethiopic", "und-ethi-t-sgw-ethi-m0-gurage-2013"),
    ("gurmukhi-arabic", "und-arab-t-und-guru"),
    ("gurmukhi-bengali", "und-beng-t-und-guru"),
    ("gurmukhi-devanagari", "und-deva-t-und-guru"),
    ("gurmukhi-gujarati", "und-gujr-t-und-guru"),
    ("gurmukhi-kannada", "und-knda-t-und-guru"),
    ("gurmukhi-latin", "und-latn-t-und-guru"),
    ("gurmukhi-malayalam", "und-mlym-t-und-guru"),
    ("gurmukhi-oriya", "und-orya-t-und-guru"),
    ("gurmukhi-tamil", "und-taml-t-und-guru"),
    ("gurmukhi-telugu", "und-telu-t-und-guru"),
    ("guru-ur", "ur-t-und-guru"),
    ("gz_ethi-sarb", "und-sarb-t-gz-ethi"),
    ("ha-ha_ne", "ha-ne-t-ha"),
    ("halfwidth-fullwidth", "und-t-d0-fwidth"),
    ("han-latin", "und-latn-t-und-hani-m0-prprname"),
    ("han-latin/names", "und-latn-t-und-hani-m0-prprname"),
    ("hangul-latin", "und-latn-t-und-hang"),
    ("hans-hant", "und-hant-t-und-hans"),
    ("hans-latn", "und-latn-t-und-hans"),
    ("hant-hans", "und-hans-t-und-hant"),
    ("hant-latn", "und-latn-t-und-hant"),
    ("he-he_latn/bgn", "he-latn-t-he-m0-bgn"),
    ("hebrew-latin", "und-latn-t-und-hebr"),
    ("hebrew-latin/bgn", "he-latn-t-he-m0-bgn"),
    ("hiragana-katakana", "und-kana-t-und-hira"),
    ("hiragana-latin", "und-latn-t-und-hira"),
    ("hy-am", "am-t-hy"),
    ("hy-ar", "ar-t-hy"),
    ("hy-chr", "chr-t-hy"),
    ("hy-fa", "fa-t-hy"),
    ("hy-hy_fonipa", "hy-fonipa-t-hy"),
    ("hy-hy_latn/bgn", "hy-latn-t-hy-m0-bgn"),
    ("hy_arevmda-am", "am-t-hy-arevmda"),
    ("hy_arevmda-ar", "ar-t-hy-arevmda"),
    ("hy_arevmda-chr", "chr-t-hy-arevmda"),
    ("hy_arevmda-fa", "fa-t-hy-arevmda"),
    ("hy_arevmda-hy_arevmda_fonipa", "hy-arevmda-fonipa-t-hy-arevmda"),
    ("ia-am", "am-t-ia"),
    ("ia-ar", "ar-t-ia"),
    ("ia-chr", "chr-t-ia"),
    ("ia-fa", "fa-t-ia"),
    ("ia-ia_fonipa", "ia-fonipa-t-ia"),
    ("ipa-xsampa", "und-fonxsamp-t-und-fonipa"),
    ("it-am", "am-t-it"),
    ("it-ja", "ja-t-it"),
    ("ja_hrkt-ja_latn/bgn", "ja-latn-t-ja-hrkt-m0-bgn"),
    ("ja_latn-ko", "ko-t-ja-latn"),
    ("ja_latn-ru", "ru-t-ja-latn"),
    ("jamo-latin", "und-latn-t-und-jamo"),
    ("ka-ka_latn/bgn", "ka-latn-t-ka-m0-bgn"),
    ("ka-ka_latn/bgn_1981", "ka-latn-t-ka-m0-bgn-1981"),
    ("kannada-arabic", "und-arab-t-und-knda"),
    ("kannada-bengali", "und-beng-t-und-knda"),
    ("kannada-devanagari", "und-deva-t-und-knda"),
    ("kannada-gujarati", "und-gujr-t-und-knda"),
    ("kannada-gurmukhi", "und-guru-t-und-knda"),
    ("kannada-latin", "und-latn-t-und-knda"),
    ("kannada-malayalam", "und-mlym-t-und-knda"),
    ("kannada-oriya", "und-orya-t-und-knda"),
    ("kannada-tamil", "und-taml-t-und-knda"),
    ("kannada-telugu", "und-telu-t-und-knda"),
    ("katakana-hiragana", "und-hira-t-und-kana"),
    ("katakana-latin", "und-latn-t-und-kana"),
    ("katakana-latin/bgn", "ja-latn-t-ja-hrkt-m0-bgn"),
    ("kazakh-latin/bgn", "kk-latn-t-kk-m0-bgn"),
    ("kirghiz-latin/bgn", "ky-latn-t-ky-m0-bgn"),
    ("kk-am", "am-t-kk"),
    ("kk-ar", "ar-t-kk"),
    ("kk-chr", "chr-t-kk"),
    ("kk-fa", "fa-t-kk"),
    ("kk-kk_fonipa", "kk-fonipa-t-kk"),
    ("kk-kk_latn/bgn", "kk-latn-t-kk-m0-bgn"),
    ("knda-ur", "ur-t-und-knda"),
    ("ko-ko_latn/bgn", "ko-latn-t-ko-m0-bgn"),
    ("korean-latin/bgn", "ko-latn-t-ko-m0-bgn"),
    ("ky-am", "am-t-ky"),
    ("ky-ar", "ar-t-ky"),
    ("ky-chr", "chr-t-ky"),
    ("ky-fa", "fa-t-ky"),
    ("ky-ky_fonipa", "ky-fonipa-t-ky"),
    ("ky-ky_latn/bgn", "ky-latn-t-ky-m0-bgn"),
    ("la-la_fonipa", "la-fonipa-t-la"),
    ("latin-arabic", "und-arab-t-und-latn"),
    ("latin-armenian", "und-armn-t-und-latn"),
    ("latin-ascii", "und-t-und-latn-d0-ascii"),
    ("latin-bengali", "und-beng-t-und-latn"),
    ("latin-bopomofo", "und-bopo-t-und-latn"),
    ("latin-canadianaboriginal", "und-cans-t-und-latn"),
    ("latin-cyrillic", "und-cyrl-t-und-latn"),
    ("latin-devanagari", "und-deva-t-und-latn"),
    ("latin-el", "und-grek-t-und-latn-m0-ungegn"),
    ("latin-ethiopic/aethiopica", "und-ethi-t-und-latn-m0-aethiopi"),
    ("latin-ethiopic/alaloc", "und-ethi-t-und-latn-m0-alaloc"),
    ("latin-ethiopic/beta_metsehaf", "und-ethi-t-und-latn-m0-betamets"),
    ("latin-ethiopic/ies_jes_1964", "und-ethi-t-und-latn-m0-iesjes-1964"),
    ("latin-ethiopic/lambdin", "und-ethi-t-und-latn-m0-lambdin"),
    ("latin-ethiopic/sera", "und-ethi-t-und-latn-m0-sera"),
    ("latin-ethiopic/williamson", "und-ethi-t-und-latn-m0-williams"),
    ("latin-georgian", "und-geor-t-und-latn"),
    ("latin-greek", "und-grek-t-und-latn"),
    ("latin-greek/ungegn", "und-grek-t-und-latn-m0-ungegn"),
    ("latin-gujarati", "und-gujr-t-und-latn"),
    ("latin-gurmukhi", "und-guru-t-und-latn"),
    ("latin-hangul", "und-hang-t-und-latn"),
    ("latin-hebrew", "und-hebr-t-und-latn"),
    ("latin-hiragana", "und-hira-t-und-latn"),
    ("latin-jamo", "und-jamo-t-und-latn"),
    ("latin-kannada", "und-knda-t-und-latn"),
    ("latin-katakana", "und-kana-t-und-latn"),
    ("latin-malayalam", "und-mlym-t-und-latn"),
    ("latin-numericpinyin", "und-pinyin-t-d0-npinyin"),
    ("latin-oriya", "und-orya-t-und-latn"),
    ("latin-russian/bgn", "ru-t-ru-latn-m0-bgn"),
    ("latin-syriac", "und-syrc-t-und-latn"),
    ("latin-tamil", "und-taml-t-und-latn"),
    ("latin-telugu", "und-telu-t-und-latn"),
    ("latin-thaana", "und-thaa-t-und-latn"),
    ("latin-thai", "und-thai-t-und-latn"),
    ("latn-ethi/aethiopi", "und-ethi-t-und-latn-m0-aethiopi"),
    ("lt-lower", "lt-t-d0-lower"),
    ("lt-title", "lt-t-d0-title"),
    ("lt-upper", "lt-t-d0-upper"),
    ("macedonian-latin/bgn", "mk-latn-t-mk-m0-bgn"),
    ("malayalam-arabic", "und-arab-t-und-mlym"),
    ("malayalam-bengali", "und-beng-t-und-mlym"),
    ("malayalam-devanagari", "und-deva-t-und-mlym"),
    ("malayalam-gujarati", "und-gujr-t-und-mlym"),
    ("malayalam-gurmukhi", "und-guru-t-und-mlym"),
    ("malayalam-kannada", "und-knda-t-und-mlym"),
    ("malayalam-latin", "und-latn-t-und-mlym"),
    ("malayalam-oriya", "und-orya-t-und-mlym"),
    ("malayalam-tamil", "und-taml-t-und-mlym"),
    ("malayalam-telugu", "und-telu-t-und-mlym"),
    ("maldivian-latin/bgn", "dv-latn-t-dv-m0-bgn"),
    ("mk-mk_latn/bgn", "mk-latn-t-mk-m0-bgn"),
    ("mlym-ur", "ur-t-und-mlym"),
    ("mn-mn_latn/bgn", "mn-latn-t-mn-m0-bgn"),
    ("mn-mn_latn/mns", "mn-latn-t-mn-m0-mns"),
    ("mongolian-latin/bgn", "mn-latn-t-mn-m0-bgn"),
    ("my-am", "am-t-my"),
    ("my-ar", "ar-t-my"),
    ("my-chr", "chr-t-my"),
    ("my-fa", "fa-t-my"),
    ("my-my_fonipa", "my-fonipa-t-my"),
    ("my-my_latn", "my-latn-t-my"),
    ("my-zawgyi", "my-t-my-d0-zawgyi"),
    ("myanmar-latin", "my-latn-t-my"),
    ("numericpinyin-latin", "und-pinyin-t-s0-npinyin"),
    ("nv-nv_fonipa", "nv-fonipa-t-nv"),
    ("oriya-arabic", "und-arab-t-und-orya"),
    ("oriya-bengali", "und-beng-t-und-orya"),
    ("oriya-devanagari", "und-deva-t-und-orya"),
    ("oriya-gujarati", "und-gujr-t-und-orya"),
    ("oriya-gurmukhi", "und-guru-t-und-orya"),
    ("oriya-kannada", "und-knda-t-und-orya"),
    ("oriya-latin", "und-latn-t-und-orya"),
    ("oriya-malayalam", "und-mlym-t-und-orya"),
    ("oriya-tamil", "und-taml-t-und-orya"),
    ("oriya-telugu", "und-telu-t-und-orya"),
    ("orya-ur", "ur-t-und-orya"),
    ("pashto-latin/bgn", "ps-latn-t-ps-m0-bgn"),
    ("persian-latin/bgn", "fa-latn-t-fa-m0-bgn"),
    ("pl-am", "am-t-pl"),
    ("pl-ar", "ar-t-pl"),
    ("pl-chr", "chr-t-pl"),
    ("pl-fa", "fa-t-pl"),
    ("pl-ja", "ja-t-pl"),
    ("pl-pl_fonipa", "pl-fonipa-t-pl"),
    ("pl_fonipa-ja", "ja-t-pl-fonipa"),
    ("ps-ps_latn/bgn", "ps-latn-t-ps-m0-bgn"),
    ("publishing-any", "und-t-s0-publish"),
    ("rm_sursilv-am", "am-t-rm-sursilv"),
    ("rm_sursilv-ar", "ar-t-rm-sursilv"),
    ("rm_sursilv-chr", "chr-t-rm-sursilv"),
    ("rm_sursilv-fa", "fa-t-rm-sursilv"),
    ("rm_sursilv-rm_fonipa_sursilv", "rm-fonipa-sursilv-t-rm-sursilv"),
    ("ro-am", "am-t-ro"),
    ("ro-ar", "ar-t-ro"),
    ("ro-chr", "chr-t-ro"),
    ("ro-fa", "fa-t-ro"),
    ("ro-ja", "ja-t-ro"),
    ("ro-ro_fonipa", "ro-fonipa-t-ro"),
    ("ro_fonipa-ja", "ja-t-ro-fonipa"),
    ("ru-ja", "ja-t-ru"),
    ("ru-ru_latn/bgn", "ru-latn-t-ru-m0-bgn"),
    ("ru-zh", "zh-t-ru"),
    ("ru_latn-ru/bgn", "ru-t-ru-latn-m0-bgn"),
    ("russian-latin/bgn", "ru-latn-t-ru-m0-bgn"),
    ("sarb-gz_ethi", "gz-ethi-t-und-sarb"),
    ("sat-am", "am-t-sat"),
    ("sat-ar", "ar-t-sat"),
    ("sat-chr", "chr-t-sat"),
    ("sat-fa", "fa-t-sat"),
    ("sat_olck-sat_fonipa", "sat-fonipa-t-sat-olck"),
    ("serbian-latin/bgn", "sr-latn-t-sr-m0-bgn"),
    ("sgw_ethi-ethi/gurage_2013", "und-ethi-t-sgw-ethi-m0-gurage-2013"),
    ("si-am", "am-t-si"),
    ("si-ar", "ar-t-si"),
    ("si-chr", "chr-t-si"),
    ("si-fa", "fa-t-si"),
    ("si-si_fonipa", "si-fonipa-t-si"),
    ("si-si_latn", "si-latn-t-si"),
    ("simplified-traditional", "und-hant-t-und-hans"),
    ("sk-am", "am-t-sk"),
    ("sk-ar", "ar-t-sk"),
    ("sk-chr", "chr-t-sk"),
    ("sk-fa", "fa-t-sk"),
    ("sk-ja", "ja-t-sk"),
    ("sk-sk_fonipa", "sk-fonipa-t-sk"),
    ("sk_fonipa-ja", "ja-t-sk-fonipa"),
    ("sr-sr_latn/bgn", "sr-latn-t-sr-m0-bgn"),
    ("syriac-latin", "und-latn-t-und-syrc"),
    ("ta-ta_fonipa", "ta-fonipa-t-ta"),
    ("tamil-arabic", "und-arab-t-und-taml"),
    ("tamil-bengali", "und-beng-t-und-taml"),
    ("tamil-devanagari", "und-deva-t-und-taml"),
    ("tamil-gujarati", "und-gujr-t-und-taml"),
    ("tamil-gurmukhi", "und-guru-t-und-taml"),
    ("tamil-kannada", "und-knda-t-und-taml"),
    ("tamil-latin", "und-latn-t-und-taml"),
    ("tamil-malayalam", "und-mlym-t-und-taml"),
    ("tamil-oriya", "und-orya-t-und-taml"),
    ("tamil-telugu", "und-telu-t-und-taml"),
    ("taml-ur", "ur-t-und-taml"),
    ("telu-ur", "ur-t-und-telu"),
    ("telugu-arabic", "und-arab-t-und-telu"),
    ("telugu-bengali", "und-beng-t-und-telu"),
    ("telugu-devanagari", "und-deva-t-und-telu"),
    ("telugu-gujarati", "und-gujr-t-und-telu"),
    ("telugu-gurmukhi", "und-guru-t-und-telu"),
    ("telugu-kannada", "und-knda-t-und-telu"),
    ("telugu-latin", "und-latn-t-und-telu"),
    ("telugu-malayalam", "und-mlym-t-und-telu"),
    ("telugu-oriya", "und-orya-t-und-telu"),
    ("telugu-tamil", "und-taml-t-und-telu"),
    ("thaana-latin", "und-latn-t-und-thaa"),
    ("tk_cyrl-tk/bgn", "tk-t-tk-cyrl-m0-bgn"),
    ("tlh-am", "am-t-tlh"),
    ("tlh-ar", "ar-t-tlh"),
    ("tlh-chr", "chr-t-tlh"),
    ("tlh-fa", "fa-t-tlh"),
    ("tlh-tlh_fonipa", "tlh-fonipa-t-tlh"),
    ("traditional-simplified", "und-hans-t-und-hant"),
    ("turkmen-latin/bgn", "tk-t-tk-cyrl-m0-bgn"),
    ("ug-ug_fonipa", "ug-fonipa-t-ug"),
    ("uk-uk_latn/bgn", "uk-latn-t-uk-m0-bgn"),
    ("ukrainian-latin/bgn", "uk-latn-t-uk-m0-bgn"),
    ("und_fonipa-ar", "ar-t-und-fonipa"),
    ("und_fonipa-chr", "chr-t-und-fonipa"),
    ("und_fonipa-fa", "fa-t-und-fonipa"),
    ("und_fonipa-und_fonxsamp", "und-fonxsamp-t-und-fonipa"),
    ("und_fonxsamp-und_fonipa", "und-fonipa-t-und-fonxsamp"),
    ("uz_cyrl-uz/bgn", "uz-t-uz-cyrl-m0-bgn"),
    ("uz_cyrl-uz_latn", "uz-latn-t-uz-cyrl"),
    ("uz_latn-uz_cyrl", "uz-cyrl-t-uz-latn"),
    ("uzbek-latin/bgn", "uz-t-uz-cyrl-m0-bgn"),
    ("vec-vec_fonipa", "vec-fonipa-t-vec"),
    ("xh-am", "am-t-xh"),
    ("xh-ar", "ar-t-xh"),
    ("xh-chr", "chr-t-xh"),
    ("xh-fa", "fa-t-xh"),
    ("xh-xh_fonipa", "xh-fonipa-t-xh"),
    ("xsampa-ipa", "und-fonipa-t-und-fonxsamp"),
    ("yo-yo_bj", "yo-bj-t-yo"),
    ("zawgyi-my", "my-t-my-s0-zawgyi"),
    ("zh_latn_pinyin-ru", "ru-t-zh-latn-pinyin"),
    ("zu-am", "am-t-zu"),
    ("zu-ar", "ar-t-zu"),
    ("zu-chr", "chr-t-zu"),
    ("zu-fa", "fa-t-zu"),
    ("zu-zu_fonipa", "zu-fonipa-t-zu"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_sets_are_sorted() {
        assert!(RULE_SETS.is_sorted_by_key(|r| r.0));
    }

    /// Which ids `php8.5` finds, and as what.
    #[test]
    fn lookup() {
        let rules = |id: &str| match find(id) {
            Some(Entry::Rules(r)) => Some(r),
            _ => None,
        };
        let ascii = rules("Latin-ASCII");
        assert_eq!(ascii, Some("und-t-und-latn-d0-ascii"));
        for id in [
            "Latn-ASCII",
            "Any-ASCII",
            "de_AT-ASCII",
            "de-ascii/x",
            "Latin-ASCII/Foo",
        ] {
            assert_eq!(rules(id), ascii, "{id}");
        }
        assert_eq!(rules("ru_RU-Latin"), rules("Cyrillic-Latin"));
        assert_eq!(rules("Grek-Latn/UNGEGN"), rules("Greek-Latin/UNGEGN"));
        assert!(matches!(find("Any-Cyrl"), Some(Entry::AnyScript { .. })));
        for id in [
            "Any-Latin/BGN",
            "Any-Latin/Foo",
            "Latin-Latin",
            "Any-Lower/Foo",
            "de-Lower",
            "Latin-Lower",
            "Any-Foo",
            "RulesTransPHP-Any",
            "Any-de",
        ] {
            assert_eq!(find(id), None, "{id}");
        }
        assert_eq!(special_inverse("Grek"), Some("Null"));
        assert_eq!(special_inverse("Title"), Some("Lower"));
        assert_eq!(special_inverse("ASCII"), None);
    }
}
