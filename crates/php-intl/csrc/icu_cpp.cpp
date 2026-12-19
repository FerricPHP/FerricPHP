// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// Thin C wrappers over the ICU APIs that exist in C++ only:
// NumberFormatter::toSkeleton() and Calendar::getTemporalMonthCode().

#include <unicode/calendar.h>
#include <unicode/numberformatter.h>
#include <unicode/ucal.h>
#include <unicode/unistr.h>

extern "C" int32_t php_intl_number_to_skeleton(
    const UChar *skeleton,
    int32_t skeleton_len,
    UChar *dest,
    int32_t dest_cap,
    UErrorCode *status)
{
    icu::UnicodeString input(skeleton, skeleton_len);
    icu::number::UnlocalizedNumberFormatter nf =
        icu::number::NumberFormatter::forSkeleton(input, *status);
    if (U_FAILURE(*status)) {
        return 0;
    }
    icu::UnicodeString out = nf.toSkeleton(*status);
    if (U_FAILURE(*status)) {
        return 0;
    }
    return out.extract(dest, dest_cap, *status);
}

// Calendar::getTemporalMonthCode() of the calendar behind a `UCalendar *`
// (the C API hands out `icu::Calendar` objects under that name). Returns a
// static string of ICU's, or null with `*status` set to the failure. The
// condition is the one php-src compiles intlcal_get_temporal_month_code()
// under (ext/intl/calendar/calendar_methods.cpp); without the API the
// function is not registered and this reports U_UNSUPPORTED_ERROR.
extern "C" const char *php_intl_calendar_temporal_month_code(
    const UCalendar *cal,
    UErrorCode *status)
{
#if U_ICU_VERSION_MAJOR_NUM >= 73 && (U_ICU_VERSION_MAJOR_NUM >= 75 || !defined(U_FORCE_HIDE_DRAFT_API))
    return reinterpret_cast<const icu::Calendar *>(cal)->getTemporalMonthCode(*status);
#else
    (void)cal;
    *status = U_UNSUPPORTED_ERROR;
    return nullptr;
#endif
}
