// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: the procedural functions of the date objects
//! (`date_format()`, `date_add()`, `date_date_set()`, ...).
//!
//! The date extension alone sees the native state of the objects, so each
//! function asks the hook it installs ([`crate::ext::DateInPlaceFn`]); it
//! answers only the shapes whose call reports nothing, and declines
//! (changing nothing) any other, which the framed call then settles.
//! The mutators change the object as they are evaluated: they cannot be
//! asked for their shape alone ([`stateful`]).

use crate::ext::{date_fn, date_in_place};
use crate::vm::Vm;
use php_runtime::{Kind, Value};

/// `date_format(DateTimeInterface $object, string $format)`.
pub(super) fn date_format(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::FORMAT, args)
}

/// `date_timestamp_get(DateTimeInterface $object)`.
pub(super) fn date_timestamp_get(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIMESTAMP_GET, args)
}

/// `date_offset_get(DateTimeInterface $object)`.
pub(super) fn date_offset_get(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::OFFSET_GET, args)
}

/// `date_modify(DateTime $object, string $modifier)`.
pub(super) fn date_modify(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::MODIFY, args)
}

/// `date_add(DateTime $object, DateInterval $interval)`.
pub(super) fn date_add(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::ADD, args)
}

/// `date_sub(DateTime $object, DateInterval $interval)`.
pub(super) fn date_sub(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::SUB, args)
}

/// `date_timezone_set(DateTime $object, DateTimeZone $timezone)`.
pub(super) fn date_timezone_set(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIMEZONE_SET, args)
}

/// `date_time_set(DateTime $object, int $hour, int $minute, int $second =
/// 0, int $microsecond = 0)`.
pub(super) fn date_time_set(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIME_SET, args)
}

/// `date_date_set(DateTime $object, int $year, int $month, int $day)`.
pub(super) fn date_date_set(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::DATE_SET, args)
}

/// `date_isodate_set(DateTime $object, int $year, int $week, int
/// $dayOfWeek = 1)`.
pub(super) fn date_isodate_set(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::ISODATE_SET, args)
}

/// `date_timestamp_set(DateTime $object, int $timestamp)`.
pub(super) fn date_timestamp_set(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIMESTAMP_SET, args)
}

/// `date_timezone_get(DateTimeInterface $object)`.
pub(super) fn date_timezone_get(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIMEZONE_GET, args)
}

/// `date_diff(DateTimeInterface $baseObject, DateTimeInterface
/// $targetObject, bool $absolute = false)`.
pub(super) fn date_diff(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::DIFF, args)
}

/// `timezone_name_get(DateTimeZone $object)`.
pub(super) fn timezone_name_get(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::TIMEZONE_NAME_GET, args)
}

/// `date_get_last_errors()`.
pub(crate) fn date_get_last_errors(vm: &Vm, args: &[&Value]) -> Option<Value> {
    date_in_place(vm, date_fn::GET_LAST_ERRORS, args)
}

/// `strtotime(string $datetime, ?int $baseTimestamp = null)`
/// (ref: `ext/date/php_date.c` `PHP_FUNCTION(strtotime)`): a string it cannot
/// read is `false`, without a message.
pub(super) fn strtotime(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, base) = match *php_runtime::Kinds::of(args).as_slice() {
        [Kind::Str(s)] | [Kind::Str(s), Kind::Null] => (s, None),
        [Kind::Str(s), Kind::Int(ts)] => (s, Some(*ts)),
        _ => return None,
    };
    if s.is_empty() {
        return Some(Value::Bool(false));
    }
    php_date::state::with_default_tz_at(
        vm.ini.generation(),
        || vm.ini.get("date.timezone"),
        |tz| {
            php_date::api::strtotime_lazy(
                s.as_bytes(),
                || base.unwrap_or_else(php_date::state::php_time),
                tz,
            )
            .map_or(Value::Bool(false), Value::Int)
        },
    )
}
