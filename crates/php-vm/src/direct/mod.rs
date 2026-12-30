// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: pure functions the tape evaluates at the call
//! site, from the sent values, without readying an `Args` record or
//! running the extension's handler (the C VM's frameless call; ref:
//! `Zend/zend_vm_def.h` `ZEND_FRAMELESS_ICALL_*`).
//!
//! A function here answers only the argument shapes for which its handler
//! reports nothing and throws nothing (`None` for any other, which the
//! framed call then settles), and computes what the handler computes.
//!
//! The functions are in groups, one file each; a group has at most
//! [`GROUP_SIZE`] entries, and a function's leaf class is [`BASE`] plus
//! `GROUP_SIZE` times its group's number plus its index in the group.

use crate::vm::Vm;
use php_runtime::{Value, ZStr};

pub(crate) mod arrays;
pub(crate) mod date;
pub(crate) mod ext_ops;
pub(crate) mod extra;
mod files;
pub(crate) mod math;
pub(crate) mod mbstring;
mod misc;
pub(crate) mod strings;
pub(crate) mod text;

/// One direct function: the VM (read only: the sent values borrow its frame), the sent values, the result or `None` (not a shape
/// it answers).
pub(crate) type DirectFn = fn(&Vm, &[&Value]) -> Option<Value>;

/// One direct function with mutable access to the call frame's owned argument
/// slots (`slots[0..n]`), allowing `rc == 1` temporaries to be mutated or
/// returned in place with zero allocation/copy.
///
/// Invariant: a handler MUST NOT mutate or steal any slot unless it returns
/// `Some(_)`; stolen slots are replaced with `Value::Null` so the caller's
/// slot cleanup skips them.
pub(crate) type DirectMutFn = fn(&Vm, &mut [Value]) -> Option<Value>;

/// A group's entry: the function's lower-case name and its evaluation.
pub(super) type Entry = (&'static [u8], DirectFn);

/// A mutable-slot direct entry.
pub(super) type MutEntry = (&'static [u8], DirectMutFn);

/// A string result.
fn str_value(bytes: Vec<u8>) -> Value {
    Value::Str(ZStr::from(bytes))
}

/// The most entries of a group.
pub(crate) const GROUP_SIZE: u16 = 64;

/// The first leaf class of a direct function: the classes below it are
/// the special ones (`special::leaf`, 0 to 31).
pub(crate) const BASE: u16 = 32;

/// The groups, in the order of their numbers.
const GROUPS: [&[Entry]; 9] = [
    strings::ENTRIES,
    text::ENTRIES,
    arrays::ENTRIES,
    math::ENTRIES,
    misc::ENTRIES,
    mbstring::ENTRIES,
    extra::ENTRIES,
    ext_ops::ENTRIES,
    files::ENTRIES,
];

const _: () = {
    assert!(BASE as usize + GROUPS.len() * GROUP_SIZE as usize <= u16::MAX as usize);
    let mut g = 0;
    while g < GROUPS.len() {
        assert!(GROUPS[g].len() <= GROUP_SIZE as usize);
        g += 1;
    }
};

/// The leaf class of the direct function named `lc`, if there is one.
pub(crate) fn class_of(lc: &[u8]) -> Option<u16> {
    for (g, entries) in GROUPS.iter().enumerate() {
        if let Some(i) = entries.iter().position(|(name, _)| *name == lc) {
            let g = u16::try_from(g).ok()?;
            let i = u16::try_from(i).ok()?;
            return Some(BASE + g * GROUP_SIZE + i);
        }
    }
    None
}

/// The direct function pointer for `lc`, if there is one (cached in
/// `FLF_ENTRIES` for zero-copy `ZEND_FRAMELESS_ICALL_*` evaluation).
pub(crate) fn fn_of_name(lc: &[u8]) -> Option<DirectFn> {
    for entries in GROUPS {
        if let Some((_, f)) = entries.iter().find(|(name, _)| *name == lc) {
            return Some(*f);
        }
    }
    None
}

/// The mutable-slot direct function pointer for `lc`, if there is one.
pub(crate) fn mut_fn_of_name(lc: &[u8]) -> Option<DirectMutFn> {
    for entries in [
        strings::MUT_ENTRIES,
        extra::MUT_ENTRIES,
        mbstring::MUT_ENTRIES,
    ] {
        if let Some((_, f)) = entries.iter().find(|(name, _)| *name == lc) {
            return Some(*f);
        }
    }
    None
}

/// The result of the direct function of leaf class `id` on `args`, `None`
/// when the shape is not one it answers.
#[inline]
pub(crate) fn eval(vm: &Vm, id: u16, args: &[&Value]) -> Option<Value> {
    let k = id.checked_sub(BASE)?;
    let entries = GROUPS.get(usize::from(k / GROUP_SIZE))?;
    let (_, f) = entries.get(usize::from(k % GROUP_SIZE))?;
    f(vm, args)
}
