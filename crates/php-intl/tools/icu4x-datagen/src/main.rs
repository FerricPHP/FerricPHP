// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Bakes ICU4X data for php-intl from ICU 74.2's icuexportdata and CLDR 44.1 JSON:
//!
//! ```sh
//! phpintl-datagen ICUEXPORT CLDR OUT collator|segmenter|datetime
//! ```
//!
//! For `datetime`, CLDR is the unpacked JSON after `../cldr_for_icu4x.py`.
use icu::collator::provider::*;
use icu::datetime::provider::{names::*, semantic_skeletons::*};
use icu::decimal::provider::{DecimalDigitsV1, DecimalSymbolsV1};
use icu::segmenter::provider::*;
use icu_provider::prelude::*;
use icu_provider_export::baked_exporter::{BakedExporter, Options};
use icu_provider_export::prelude::*;
use icu_provider_source::{CollationRootHan, SourceDataProvider};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (icuexport, cldr, out, what) = (&a[1], &a[2], &a[3], a[4].as_str());
    let provider = SourceDataProvider::new_custom()
        .with_icuexport(Path::new(icuexport))
        .expect("icuexport")
        .with_cldr(Path::new(cldr))
        .expect("cldr")
        // ICU4C's root orders Han by radical and stroke, not by code point.
        .with_collation_root_han(CollationRootHan::Unihan);
    let markers: Vec<DataMarkerInfo> = match what {
        "collator" => vec![
            CollationRootV1::INFO,
            CollationTailoringV1::INFO,
            CollationDiacriticsV1::INFO,
            CollationJamoV1::INFO,
            CollationMetadataV1::INFO,
            CollationReorderingV1::INFO,
            CollationSpecialPrimariesV1::INFO,
        ],
        "segmenter" => vec![
            SegmenterBreakWordV1::INFO,
            SegmenterBreakWordOverrideV1::INFO,
            SegmenterBreakLineV1::INFO,
            SegmenterBreakSentenceV1::INFO,
            SegmenterBreakSentenceOverrideV1::INFO,
            SegmenterBreakGraphemeClusterV1::INFO,
            SegmenterDictionaryAutoV1::INFO,
            SegmenterDictionaryExtendedV1::INFO,
        ],
        "datetime" => vec![
            DecimalDigitsV1::INFO,
            DecimalSymbolsV1::INFO,
            DatetimeNamesDayperiodV1::INFO,
            DatetimeNamesWeekdayV1::INFO,
            DatetimeNamesYearBuddhistV1::INFO,
            DatetimeNamesYearChineseV1::INFO,
            DatetimeNamesYearCopticV1::INFO,
            DatetimeNamesYearDangiV1::INFO,
            DatetimeNamesYearEthiopianV1::INFO,
            DatetimeNamesYearGregorianV1::INFO,
            DatetimeNamesYearHebrewV1::INFO,
            DatetimeNamesYearHijriV1::INFO,
            DatetimeNamesYearIndianV1::INFO,
            DatetimeNamesYearJapaneseV1::INFO,
            DatetimeNamesYearPersianV1::INFO,
            DatetimeNamesYearRocV1::INFO,
            DatetimeNamesMonthBuddhistV1::INFO,
            DatetimeNamesMonthChineseV1::INFO,
            DatetimeNamesMonthCopticV1::INFO,
            DatetimeNamesMonthDangiV1::INFO,
            DatetimeNamesMonthEthiopianV1::INFO,
            DatetimeNamesMonthGregorianV1::INFO,
            DatetimeNamesMonthHebrewV1::INFO,
            DatetimeNamesMonthHijriV1::INFO,
            DatetimeNamesMonthIndianV1::INFO,
            DatetimeNamesMonthJapaneseV1::INFO,
            DatetimeNamesMonthPersianV1::INFO,
            DatetimeNamesMonthRocV1::INFO,
            DatetimePatternsGlueV1::INFO,
            DatetimePatternsTimeV1::INFO,
            DatetimePatternsDateGregorianV1::INFO,
        ],
        _ => panic!("what?"),
    };
    let fallbacker =
        icu::locale::fallback::LocaleFallbacker::try_new_unstable(&provider).expect("fallbacker");
    let mut opts = Options::default();
    opts.overwrite = true;
    opts.use_internal_fallback = true;
    opts.use_separate_crates = true;
    let exporter = BakedExporter::new(out.into(), opts).expect("exporter");
    ExportDriver::new(
        [DataLocaleFamily::FULL],
        DeduplicationStrategy::None.into(),
        fallbacker,
    )
    .with_markers(markers)
    .with_additional_collations(["search*".to_string()])
    .export(&provider, exporter)
    .expect("export");
    eprintln!("done");
}
