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

mod arrays;
mod date;
mod extra;
mod math;
mod mbstring;
mod misc;
mod strings;
mod text;

/// One direct function: the VM (read only: the sent values borrow its frame), the sent values, the result or `None` (not a shape
/// it answers).
pub(crate) type DirectFn = fn(&Vm, &[&Value]) -> Option<Value>;

/// A group's entry: the function's lower-case name and its evaluation.
pub(super) type Entry = (&'static [u8], DirectFn);

/// A string result.
fn str_value(bytes: Vec<u8>) -> Value {
    Value::Str(ZStr::from(bytes))
}

/// The most entries of a group.
pub(crate) const GROUP_SIZE: u8 = 32;

/// The first leaf class of a direct function: the classes below it are
/// the special ones (`special::leaf`, 0 to 31). With [`GROUPS`] groups of
/// [`GROUP_SIZE`], the last class is 255, which is not a leaf class
/// (`Builtin::leaf_id` keeps a class plus one in a byte): the last group
/// holds one entry fewer.
pub(crate) const BASE: u8 = 32;

/// The groups, in the order of their numbers.
const GROUPS: [&[Entry]; 7] = [
    strings::ENTRIES,
    text::ENTRIES,
    arrays::ENTRIES,
    math::ENTRIES,
    misc::ENTRIES,
    mbstring::ENTRIES,
    extra::ENTRIES,
];

const _: () = {
    // Every class (and the class plus one) fits in a byte, and 255 is unused.
    assert!(BASE as usize + GROUPS.len() * GROUP_SIZE as usize <= 256);
    assert!(extra::ENTRIES.len() < GROUP_SIZE as usize);
    let mut g = 0;
    while g < GROUPS.len() {
        assert!(GROUPS[g].len() <= GROUP_SIZE as usize);
        g += 1;
    }
};

/// The leaf class of the direct function named `lc`, if there is one.
pub(crate) fn class_of(lc: &[u8]) -> Option<u8> {
    for (g, entries) in GROUPS.iter().enumerate() {
        if let Some(i) = entries.iter().position(|(name, _)| *name == lc) {
            let g = u8::try_from(g).ok()?;
            let i = u8::try_from(i).ok()?;
            return Some(BASE + g * GROUP_SIZE + i);
        }
    }
    None
}

/// The direct function of leaf class `id`: what [`eval`] looks up on every
/// call, for a call site that resolves it once.
#[inline]
pub(crate) fn lookup(id: u8) -> Option<DirectFn> {
    let k = id.checked_sub(BASE)?;
    let entries = GROUPS.get(usize::from(k / GROUP_SIZE))?;
    entries.get(usize::from(k % GROUP_SIZE)).map(|&(_, f)| f)
}

/// The result of the direct function of leaf class `id` on `args`, `None`
/// when the shape is not one it answers.
#[inline]
pub(crate) fn eval(vm: &Vm, id: u8, args: &[&Value]) -> Option<Value> {
    let k = id.checked_sub(BASE)?;
    let entries = GROUPS.get(usize::from(k / GROUP_SIZE))?;
    let (_, f) = entries.get(usize::from(k % GROUP_SIZE))?;
    f(vm, args)
}

/// Whether `args` have a shape the direct function of leaf class `id`
/// answers (it has no effect to evaluate it: the callers that run the
/// handler instead only need the gate). A function that changes its
/// arguments when it answers (`date_add()`) is no gate: it never says yes,
/// and its call is the framed one's.
pub(crate) fn shape_ok(vm: &Vm, id: u8, args: &[&Value]) -> bool {
    let Some(k) = id.checked_sub(BASE) else {
        return false;
    };
    let Some(entries) = GROUPS.get(usize::from(k / GROUP_SIZE)) else {
        return false;
    };
    let Some((name, f)) = entries.get(usize::from(k % GROUP_SIZE)) else {
        return false;
    };
    !date::stateful(name) && f(vm, args).is_some()
}
