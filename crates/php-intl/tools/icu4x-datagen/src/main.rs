// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Bakes ICU4X data for php-intl from ICU 74.2's icuexportdata and CLDR 44.1 JSON.
use icu::collator::provider::*;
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
        _ => panic!("what?"),
    };
    let fallbacker = icu::locale::fallback::LocaleFallbacker::try_new_unstable(&provider).expect("fallbacker");
    let mut opts = Options::default();
    opts.overwrite = true;
    opts.use_internal_fallback = true;
    opts.use_separate_crates = true;
    let exporter = BakedExporter::new(out.into(), opts).expect("exporter");
    ExportDriver::new([DataLocaleFamily::FULL], DeduplicationStrategy::None.into(), fallbacker)
        .with_markers(markers)
        .with_additional_collations(["search*".to_string()])
        .export(&provider, exporter)
        .expect("export");
    eprintln!("done");
}
