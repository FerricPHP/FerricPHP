// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// The data is Unicode's (Unicode-3.0).
//! CLDR 44.1's names of the parts of a date, its Gregorian patterns and its
//! digits, for `icu_datetime`: what ICU 74.2, which C PHP links here, has.
//! ICU4X's own data is of a later CLDR.
//!
//! `data` is written by `../tools/icu4x-datagen`. It is a crate of its own
//! because its macros' names are those of php-intl's collation data.
#![allow(
    clippy::all,
    clippy::pedantic,
    clippy::undocumented_unsafe_blocks,
    missing_docs,
    unreachable_pub,
    unsafe_code,
    unused_qualifications
)]

extern crate alloc;

use icu_datetime::provider::time_zones as tz;
use icu_provider::prelude::*;

/// The data provider.
#[derive(Debug, Clone, Copy)]
pub struct Dates;

mod data {
    use super::alloc;
    include!("data/mod.rs");
    // SAFETY: the tables were validated when the exporter wrote them.
    impl_data_provider!(super::Dates);
}

/// The time zones' names are php-intl's own (`src/sys/zone_names.rs`), read
/// from ICU's bundles; `icu_datetime` wants a provider of them all the same.
macro_rules! no_data {
    ($($marker:path),* $(,)?) => {$(
        impl DataProvider<$marker> for Dates {
            fn load(&self, req: DataRequest) -> Result<DataResponse<$marker>, DataError> {
                Err(DataErrorKind::MarkerNotFound.with_req(<$marker>::INFO, req))
            }
        }
    )*};
}
no_data!(
    tz::TimezoneNamesEssentialsV1,
    tz::TimezoneNamesLocationsOverrideV1,
    tz::TimezoneNamesLocationsRootV1,
    tz::TimezoneNamesCitiesOverrideV1,
    tz::TimezoneNamesCitiesRootV1,
    tz::TimezoneNamesGenericLongV1,
    tz::TimezoneNamesGenericShortV1,
    tz::TimezoneNamesStandardLongV1,
    tz::TimezoneNamesSpecificLongV1,
    tz::TimezoneNamesSpecificShortV1,
    icu_time::provider::TimezonePeriodsV1,
);
