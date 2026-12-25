// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`LookupMemo`]: what the member tables of the classes answered, kept
//! from one request to the next.
//!
//! Every call and property site starts a request with an empty run-time
//! cache, so its first run asks the object's class: a warm framework page
//! does so thousands of times, and gets the answers of the page before, as
//! linked classes and cached scripts outlive the request. One such lookup
//! reads the name's hash, the class, its table's index and slot, the
//! method, its function, its code and its op array, each a cache line of
//! its own and most of them cold. An entry here is half a line, found by
//! the addresses of the class and of the name without reading either.
//!
//! What makes an entry safe to keep:
//!
//! * the class is held weakly, which keeps its address from being given to
//!   another class; a class asked about is alive (an object or the caller
//!   has it), and its tables never change once it is linked;
//! * the name is one whose word stands for it as long as the thread lives
//!   ([`ZStr::is_permanent`]); lookups by other names are not kept;
//! * whatever the answer depends on besides the two (who asks, for what) is
//!   in the entry, for the reader to test.

use crate::class::Class;
use php_runtime::ZStr;
use std::cell::{Cell, OnceCell};
use std::rc::{Rc, Weak};

/// The answer holds whichever scope asks.
pub(crate) const ANY_SCOPE: usize = 1;
/// Of a method: it is static.
pub(crate) const STATIC: usize = 2;
/// Of a property: it may be written as it is read (not readonly, no set
/// visibility of its own).
pub(crate) const WRITE: usize = 2;
/// The bits below a class's address in [`Entry::scope`].
const BITS: usize = ANY_SCOPE | STATIC | WRITE;

const _: () = assert!(align_of::<Class>() > BITS);

/// The number of sets, a power of two. (A page of a framework asks some
/// two thousand different questions; an entry nobody asks for costs no
/// cache line, so room is cheaper than a second lookup.)
const SETS: usize = 1 << SETS_LOG2;
const SETS_LOG2: u32 = 11;

/// One remembered answer.
#[derive(Debug)]
#[repr(C)]
pub(crate) struct Entry {
    /// `Rc::as_ptr` of the class, which the entry holds weakly
    /// (`Weak::into_raw`); 0 while the entry is empty.
    class: Cell<usize>,
    /// The name's word ([`ZStr::identity`]).
    name: Cell<usize>,
    answer: Cell<u64>,
    /// The scope the answer is for, and the [`BITS`].
    scope: Cell<usize>,
}

impl Entry {
    #[inline(always)]
    fn is(&self, class: usize, name: usize) -> bool {
        self.name.get() == name && self.class.get() == class
    }

    fn set(&self, class: usize, name: usize, answer: u64, scope: usize) {
        self.class.set(class);
        self.name.set(name);
        self.answer.set(answer);
        self.scope.set(scope);
    }

    /// The answer, as [`LookupMemo::put`] was given it.
    #[inline(always)]
    pub(crate) fn answer(&self) -> u64 {
        self.answer.get()
    }

    /// Whether `bit` ([`ANY_SCOPE`], [`STATIC`], [`WRITE`]) is set.
    #[inline(always)]
    pub(crate) fn has(&self, bit: usize) -> bool {
        self.scope.get() & bit != 0
    }

    /// The class [`LookupMemo::put`] was given as the scope.
    #[inline(always)]
    pub(crate) fn scope(&self) -> *const Class {
        (self.scope.get() & !BITS) as *const Class
    }
}

/// The entries a class and a name can be in: one cache line.
#[derive(Debug)]
#[repr(C, align(64))]
struct Set([Entry; 2]);

#[derive(Debug)]
struct Sets([Set; SETS]);

/// Answers by class and member name (see the module's comment). Without
/// memory of its own until the first [`LookupMemo::put`].
#[derive(Debug, Default)]
pub(crate) struct LookupMemo(OnceCell<Box<Sets>>);

impl LookupMemo {
    /// The set of a class's and a name's address, by the top bits of a
    /// product, which depend on all of theirs.
    #[inline(always)]
    #[allow(clippy::cast_possible_truncation)] // `SETS_LOG2` bits are left
    fn place(class: usize, name: usize) -> usize {
        let mixed = (class as u64).rotate_left(20) ^ name as u64;
        (mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (u64::BITS - SETS_LOG2)) as usize
    }

    /// What was remembered of `name` in class `cls`.
    #[inline(always)]
    pub(crate) fn get(&self, cls: &Rc<Class>, name: &ZStr) -> Option<&Entry> {
        let sets: &Sets = self.0.get()?;
        let (class, name) = (Rc::as_ptr(cls) as usize, name.identity().0);
        let set = &sets.0[Self::place(class, name)].0;
        set.iter().find(|e| e.is(class, name))
    }

    /// Remembers `answer` for `name` in class `cls`, for the scope and with
    /// the bits in `scope`, in place of what it had for them. A name that
    /// is not permanent is not kept.
    #[cold]
    #[inline(never)]
    pub(crate) fn put(&self, cls: &Rc<Class>, name: &ZStr, answer: u64, scope: usize) {
        if !name.is_permanent() {
            return;
        }
        let sets: &Sets = self.0.get_or_init(new_sets);
        let (class, name) = (Rc::as_ptr(cls) as usize, name.identity().0);
        let [newest, oldest] = &sets.0[Self::place(class, name)].0;
        if let Some(e) = [newest, oldest].into_iter().find(|e| e.is(class, name)) {
            e.set(class, name, answer, scope);
            return;
        }
        let gone = oldest.class.get();
        oldest.set(
            newest.class.get(),
            newest.name.get(),
            newest.answer.get(),
            newest.scope.get(),
        );
        // (The class's own address: `Weak::into_raw` gives what `as_ptr` does.)
        newest.set(
            Weak::into_raw(Rc::downgrade(cls)) as usize,
            name,
            answer,
            scope,
        );
        release(gone);
    }
}

/// Gives up an entry's hold on its class. (Of a class that is gone this
/// frees memory another request allocated: not this one's usage.)
fn release(class: usize) {
    if class != 0 {
        // SAFETY: an entry's class word is what `Weak::into_raw` gave, and
        // the entry that held it holds it no more.
        php_memlimit::persistent(|| drop(unsafe { Weak::from_raw(class as *const Class) }));
    }
}

/// An empty table, outside the request's memory; its pages are touched only
/// as entries are made.
#[allow(clippy::cast_ptr_alignment)] // allocated with the table's layout
fn new_sets() -> Box<Sets> {
    let layout = std::alloc::Layout::new::<Sets>();
    php_memlimit::persistent(|| {
        // SAFETY: the layout has a size; zeros are empty entries (cells of
        // integers); the box frees the block with the same layout.
        unsafe {
            let p = std::alloc::alloc_zeroed(layout).cast::<Sets>();
            if p.is_null() {
                std::alloc::handle_alloc_error(layout);
            }
            Box::from_raw(p)
        }
    })
}

impl Drop for LookupMemo {
    fn drop(&mut self) {
        if let Some(sets) = self.0.get() {
            for e in sets.0.iter().flat_map(|s| &s.0) {
                release(e.class.replace(0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_half_a_line() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<Entry>(), 32);
        assert_eq!(size_of::<Set>(), 64);
        assert!(LookupMemo::place(usize::MAX, usize::MAX) < SETS);
    }

    /// Answers are found by class and name, the newest for a pair, and a
    /// class's entries keep its memory but not the class.
    #[test]
    fn answers_by_class_and_name() {
        let vm = crate::Vm::new(&crate::VmOptions::default(), Box::new(Vec::new()));
        let class = |n: &[u8]| vm.classes.get(n).cloned().expect("a builtin class");
        let (a, b) = (class(b"exception"), class(b"error"));
        let long = ZStr::intern_permanent(b"a_method_name_in_a_block".as_slice());
        let short = ZStr::intern_permanent(b"m".as_slice());
        let memo = LookupMemo::default();
        assert!(memo.get(&a, &long).is_none());
        memo.put(&a, &long, 1, ANY_SCOPE);
        memo.put(&b, &long, 2, Rc::as_ptr(&a) as usize | STATIC);
        memo.put(&a, &short, 3, 0);
        let answer = |c: &Rc<Class>, n: &ZStr| memo.get(c, n).map(Entry::answer);
        assert_eq!(answer(&a, &long), Some(1));
        assert_eq!(answer(&b, &long), Some(2));
        assert_eq!(answer(&a, &short), Some(3));
        assert_eq!(answer(&b, &short), None);
        let e = memo.get(&b, &long).expect("there");
        assert!(e.has(STATIC) && !e.has(ANY_SCOPE));
        assert!(std::ptr::eq(e.scope(), Rc::as_ptr(&a)));
        memo.put(&a, &long, 4, 0);
        assert_eq!(answer(&a, &long), Some(4));
        // A counted string's address may be another's later.
        let counted = ZStr::new(b"a_counted_method_name".as_slice());
        memo.put(&a, &counted, 5, 0);
        assert_eq!(answer(&a, &counted), None);
        let weak = Rc::weak_count(&a);
        drop(memo);
        assert_eq!(Rc::weak_count(&a), weak - 2);
    }
}
