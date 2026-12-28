// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! ext/intl services on [ICU4X] (Unicode's Rust ICU, 2.4, Unicode-3.0),
//! fed with ICU 74.2's own data so that output matches the ICU4C that C
//! PHP links here byte for byte.
//!
//! # Data
//!
//! ICU4X 2.4's compiled data is CLDR 49 / Unicode 18 (ICU 79); C PHP here
//! has ICU 74.2 (CLDR 44.1, Unicode 15.1), and the php-src tests gate on
//! `INTL_ICU_VERSION` (sort keys, for one, changed at 76.1).  So the data
//! is rebuilt with ICU4X's own exporter (`tools/icu4x-datagen`, on
//! `icu_provider_source` 2.4) from ICU 74.2's `icuexportdata_release-74-2`
//! and CLDR 44.1.0's JSON:
//!
//! * collation: all of ICU 74.2's tailorings, search ones included, over
//!   the radical-stroke ("unihan") root ICU4C uses, not ICU4X's default
//!   code-point ("implicithan") one (`data/collator`);
//! * normalization: ICU 74.2's export predates the format ICU4X 2.x reads
//!   (it lacks `cap`, and the trie values changed in 2.0), so the
//!   collator's NFD comes from ICU4X's compiled data (Unicode 18); the
//!   difference shows only for code points Unicode 15.1 leaves unassigned;
//! * segmentation: ICU4X's datagen fixes the rules (`word.toml`,
//!   `line.toml`, `sentence.toml`, ICU4X's own, not ICU4C's
//!   `brkitr/rules/*.txt`) and their character properties (Unicode 17,
//!   or 15.1 for the V1 line data); only the dictionaries can come from
//!   ICU 74.2.
//!
//! What `ucol_open()` reads from ICU's resource bundles beyond the
//! compiled tailorings (the bundle tree, aliases, default types and rule
//! strings) is generated from ICU 74.2's `data/coll/*.txt` by
//! `tools/gen_coll_bundles.py` ([`coll_bundles`]).
//!
//! # ICU4C functions php-intl calls, and their ICU4X 2.4 counterparts
//!
//! "ICU4X" names the counterpart; "partial" says what it lacks; "missing"
//! means ICU4X has nothing for it; "ours" marks what is already safe Rust
//! here.  Tests are ext/intl's `.phpt` files whose code uses the class
//! (one file can use several).
//!
//! * **Collator** (52 tests; `ucol_*` 11 functions): `icu_collator`
//!   (compare, sort keys, strength, alternate, case first, case level,
//!   numeric) — **moved, see [`collator`]**.  Partial: no French or
//!   normalization setter (French is set through the metadata the
//!   collator resolves its default from; normalization off is not
//!   possible, ICU4X always works on NFD), no rule strings or
//!   valid/actual locales (generated from ICU's sources), no
//!   `big5han`/`gb2312han` preference (served by data identifier).
//! * **`grapheme_*`** (39): grapheme breaks and counting ours (`brk`);
//!   `grapheme_stri*` need `usearch_*` (8 functions: `StringSearch` over
//!   collation elements) — missing (ICU4X has no string search and does
//!   not expose collation elements).
//! * **`IntlBreakIterator`** (40; `ubrk_*` 19, `utext_*` 11): tried on
//!   `icu_segmenter` and dropped: its rules are its own (UAX #14 and #29
//!   at Unicode 17 without CLDR's tailorings, so the colon stays a
//!   `MidLetter` in root word breaks, and there is no `word_POSIX` or
//!   `lw=phrase`), it cannot load ICU's compiled rules, and its
//!   dictionaries are CLDR 49's.  On 2,000 random strings of the
//!   characters the rules distinguish it differed from ICU 74.2 in 51% of
//!   word results (33% in boundaries), 9% of line, 8% of sentence and 0%
//!   of character results.  ICU's own engine is ported instead
//!   ([`crate::rbbi`]): its state machine over ICU 74.2's compiled rules.
//! * **Normalizer** (6), **`idn_*`** (5), **`IntlChar`** (10): ours (`norm`,
//!   `idna`, `uprops`); `icu_normalizer`, `icu_properties` would be
//!   Unicode 18.
//! * **Locale** (58; `uloc_*` 34, `uldn_*`, `ulocdata_*`):
//!   `icu_locale_core` (BCP 47 parse and serialise), `icu_locale`
//!   (`LocaleExpander`: `addLikelySubtags`/`minimizeSubtags`;
//!   `LocaleCanonicalizer`; `LocaleDirectionality`: `isRightToLeft`;
//!   `icu_locale::names`: language, script, region, variant display
//!   names) — partial: ICU's legacy IDs (`de_DE@collation=phonebook`,
//!   `uloc_getName`, `uloc_canonicalize`, keyword APIs,
//!   `toLegacyKey/Type`), `getISO3*`, `getLCID`, `acceptLanguage`,
//!   `getAvailable`, keyword display names — missing.  ICU 74.2's ID
//!   parser is ported instead ([`crate::uloc`]: the getters, `getName`,
//!   `getBaseName`, `canonicalize`, `getParent`, keywords, the ISO
//!   tables and `Locale::init`); IDs with a BCP 47 extension still pass
//!   through ICU4C's `uloc_forLanguageTag` first, as ICU does.  The
//!   display names are ICU 74.2's too ([`crate::locdisp`], over ICU's
//!   `lang`, `region` and `curr` bundles): ICU4X's are CLDR 46+ and have
//!   no keyword names, ICU's fallback chains or its capacity effects.
//! * **`NumberFormatter`** (52; `unum_*` 24, `ufmt_*` 6, `ucurr_*`,
//!   `unumsys_*`): `icu_decimal` (digits, separators, grouping sizes,
//!   compact notation), `fixed_decimal` (rounding modes, increments,
//!   digit limits), `icu_experimental::dimension` (percent and currency
//!   patterns, symbols, fraction digits) — **moved, see [`numfmt`]**.
//!   ICU4X has no `DecimalFormat` patterns, attributes, padding,
//!   scientific notation or parsing, and no RBNF: ICU 74.2's
//!   `DecimalFormat` property model is ported over those crates
//!   ([`numpat`], [`numfmt`]), and its `RuleBasedNumberFormat` engine
//!   with its rule data ([`rbnf`]: spellout, ordinal, duration,
//!   numbering systems).
//! * **`Intl\NumberFormatter` / `NumberRangeFormatter`** (10; `unumf_*` 8,
//!   `unumrf_*` 7): skeletons and range formatting — missing.
//! * **`IntlDateFormatter`** (78; `udat_*` 15): `icu_datetime` (semantic
//!   field sets, `DateTimeNames` with patterns, time zone names) — partial:
//!   ICU pattern semantics, lenient flag, capitalization context;
//!   parsing (`udat_parse*`) — missing.
//! * **`IntlDatePatternGenerator`** (8; `udatpg_*` 6): missing (ICU4X keeps
//!   skeleton matching internal to `icu_datetime`).
//! * **`MessageFormatter`** (53; `umsg_*` 5): pattern parser ours
//!   (`msgpattern`); `MessageFormat` 1 formatting and parsing (choice,
//!   plural, select, nested number/date formats) — missing.
//!   `uplrules_*` (4) behind plural arguments: `icu_plurals` — ICU4X.
//! * **`IntlCalendar` / `IntlGregorianCalendar`** (104; `ucal_*` 44):
//!   `icu_calendar` (dates in the Gregorian, Buddhist, Japanese, Chinese,
//!   Dangi, Hebrew, Islamic, Indian, Persian, Coptic, Ethiopic and ROC
//!   calendars, Temporal-style arithmetic, week information) — partial:
//!   ICU's field model (set, add, roll, clear, lenient, fieldDifference,
//!   limits), milliseconds, the Julian–Gregorian switch
//!   (`setGregorianChange`), `getKeywordValuesForLocale` — missing.
//! * **`IntlTimeZone`** (64; the `ucal_*` time zone functions): `icu_time`
//!   (IANA ↔ BCP 47 ids, canonical ids, Windows → IANA, offsets from 2015
//!   on) — partial: full transition history, DST savings, IANA → Windows,
//!   country lists, the tz data version; display names via
//!   `icu_datetime` — partial.
//! * **`IntlRelativeDateTimeFormatter`** (19; `ureldatefmt_*` 5,
//!   `ucasemap_*` 4): `icu_experimental::relativetime` — partial
//!   (`combineDateAndTime` missing); title-casing: `icu_casemap` — ICU4X.
//! * **`IntlListFormatter`** (9; `ulistfmt_*` 3): `icu_list` has its own
//!   data and pattern conditions, so ICU 74.2's `ListFormatter` is ported
//!   instead (`crate::listfmt`: the `listPattern` data, the bundle chain,
//!   the Spanish and Hebrew handlers) — done.
//! * **Transliterator** (18; `utrans_*` 8): the rule sets of
//!   `icu_experimental::transliterate` (CLDR transforms, runtime rules
//!   through `RuleCollection`), not its engine: they run on a port of ICU's
//!   (`crate::sys::rbt`), under ICU's own ids, whose parser and registry
//!   are ported too (`crate::sys::tridpars`, `crate::sys::transreg`) —
//!   partial: `toRules` of CLDR's rule sets, and
//!   those ICU4X lacks (`Thai-Latin`, `Latin-Ethiopic`, `tr-Lower`).
//! * **Spoofchecker** (24; `uspoof_*` 19, `uset_*` 6): missing (outside
//!   ICU4X's charter), so ICU 74.2's spoof checker is ported instead
//!   (`crate::spoof`, over ICU's `confusables.cfu` and `Script_Extensions`
//!   data), with `UnicodeSet`'s pattern parser for `setAllowedChars()`
//!   (`crate::sys::uset`) and `unicode-bidi` for the bidi skeletons.
//! * **`UConverter`** (26): on the `encoding_rs` crate (`crate::cnv`), not
//!   on ICU: the WHATWG encodings and labels, not ICU's converters.
//! * **`ResourceBundle`** (16; `ures_*` 15): missing (ICU's binary `.res`
//!   format, which the tests' own bundles use).
//! * Strings (`u_strFromUTF8`, `u_strToUTF8`): std; error names, `u_*`
//!   properties: ours.
//!
//! [ICU4X]: https://github.com/unicode-org/icu4x
#![allow(unsafe_code)]

pub mod coll_bundles;
#[rustfmt::skip]
mod coll_fastlatin_data;
#[rustfmt::skip]
mod coll_unsafe_data;
pub mod collator;
pub mod decimal;
mod fastlatin;
pub mod loc;
pub mod locale_fallback;
mod locale_fallback_data;
pub mod numdata;
pub mod numfmt;
pub mod numpat;
pub mod plurals;
pub mod rbnf;

/// ICU 74.2's collation data, baked by `tools/icu4x-datagen`.
#[derive(Debug, Clone, Copy)]
pub struct Coll74;

// SAFETY: the baked tables build ICU4X's code point tries with
// `from_parts_unstable_unchecked_v1`, skipping validation of data the
// exporter produced from valid tries and checked on export.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::undocumented_unsafe_blocks,
    missing_docs,
    unreachable_pub,
    unused_qualifications
)]
mod baked {
    include!("data/collator/mod.rs");
}

#[allow(clippy::undocumented_unsafe_blocks)]
const _: () = {
    // Generated ICU4X datagen macros expand `from_parts_unstable_unchecked_v1`
    // and `ZeroVec::from_bytes_unchecked` on exporter-validated tables.
};

#[allow(clippy::undocumented_unsafe_blocks)]
mod baked_impls {
    use super::{Coll74, baked};

    baked::make_provider!(Coll74);
    baked::impl_collation_root_v1!(Coll74);
    baked::impl_collation_tailoring_v1!(Coll74);
    baked::impl_collation_diacritics_v1!(Coll74);
    baked::impl_collation_jamo_v1!(Coll74);
    baked::impl_collation_metadata_v1!(Coll74);
    baked::impl_collation_reordering_v1!(Coll74);
    baked::impl_collation_special_primaries_v1!(Coll74);
}
