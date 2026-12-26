// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Functions whose op array is still in the script cache's shared segment.
//!
//! php-src runs a cached script from the segment, one copy for all
//! processes. Here a process reads the image of a script into memory of its
//! own; of the functions of an application's scripts most are never called,
//! so [`super::decode_in_place`] reads what declaring them takes and leaves
//! each op array ([`crate::zend_execute::OpArray`]: ops, literals,
//! variables, run-time cache) where it is, to be read when something first
//! asks for it.
//!
//! Nothing can see a function without its ops by mistake: [`OpArraySlot`]
//! is the only way to the op array, and its `get` reads it first.
//!
//! **Why the bytes are good whenever they are read.** The segment hands out
//! each place once and writes it before the script is published; discarding
//! a script (`opcache_invalidate()`, a changed file) leaves its bytes alone.
//! Only a restart of the segment lets places be written again. It waits for
//! every request that reads the segment, and a request that starts after it
//! drops the units it kept before any code runs, so a running script's
//! functions are never older than the segment. A child of `pcntl_fork()`
//! does not inherit the reader lock and may outlive its parent's request: it
//! gets a copy of the images it may still need ([`copy_images`]). Should
//! anything else read without the lock, it is caught here: the generation of
//! the segment is compared before the bytes are read and again afterwards,
//! as in a sequence lock, and nothing read under another generation is used.
//!
//! **What a late read can find wrong.** When a script is taken from the
//! segment, its declarations are read and checked, the op arrays are not: a
//! defect in one shows when it is first needed, too late to compile the
//! script instead. So the encoder makes the checks on an op array that the
//! reader makes, and stores no image of a script that fails them; the rest of
//! the format says all the reader needs (an array's layout, say, which it
//! once guessed from the keys, wrongly for some jump tables). A build with
//! debug assertions reads every image back whole when it is made. What is
//! left is an encoder and a reader that disagree after all, or a segment
//! something wrote over: php-src would run what is there, this ends the
//! process ([`lost`]).

use super::codec::{CountedStrings, DResult, DecodeError, Reader, StringTable};
use super::graph;
use crate::func::UserFunction;
use crate::opcode::{DeclTable, ParamInfo};
use crate::zend_execute::OpArray;
use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

/// The bytes of an image in memory that is written again after a restart of
/// the cache it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// The image ([`super::encode`]'s).
    pub image: NonNull<[u8]>,
    /// The generation of the memory while `image` is what it was.
    pub generation: i64,
    /// Whether that generation is still the memory's: from before the first
    /// of the bytes is written again it answers `false`.
    pub is_current: fn(i64) -> bool,
}

/// An image read in parts, by all functions of its unit not read yet.
#[derive(Debug)]
pub(super) struct SharedImage {
    place: Place,
    /// A copy of the image, which is read instead ([`copy_images`]).
    own: OnceCell<Box<[u8]>>,
    /// The strings read so far that are not interned.
    counted: CountedStrings,
}

thread_local! {
    /// The images the thread's units may still read from.
    static IMAGES: RefCell<Vec<Weak<SharedImage>>> = const { RefCell::new(Vec::new()) };
}

/// Copies of the images this thread's units have functions in that were not
/// read yet, for a child process about to be made.
#[derive(Debug)]
pub struct ImageCopies(Vec<(Rc<SharedImage>, Box<[u8]>)>);

/// Copies the images still needed: called before a `fork()`, while the
/// request holds the segment's reader lock, which the child will not have.
#[must_use]
pub fn copy_images() -> ImageCopies {
    php_memlimit::persistent(|| {
        let images = IMAGES.with(|i| i.borrow().iter().filter_map(Weak::upgrade).collect());
        let images: Vec<Rc<SharedImage>> = images;
        let copy = |i: Rc<SharedImage>| {
            let bytes = i.own.get().is_none().then(|| i.bytes(<[u8]>::to_vec))?;
            Some((i, bytes.ok()?.into_boxed_slice()))
        };
        ImageCopies(images.into_iter().filter_map(copy).collect())
    })
}

impl ImageCopies {
    /// In the child: its units read from the copies from now on.
    pub fn adopt(self) {
        for (image, bytes) in self.0 {
            let _ = image.own.set(bytes);
        }
    }

    /// In the parent.
    pub fn discard(self) {
        php_memlimit::persistent(|| drop(self));
    }
}

impl SharedImage {
    /// # Safety
    /// `place.image` can be read, and is not written, while
    /// `place.is_current` answers `true` for the generation; it stays mapped
    /// after that.
    pub(super) unsafe fn new(place: Place) -> Rc<Self> {
        let image = Rc::new(SharedImage {
            place,
            own: OnceCell::new(),
            counted: CountedStrings::default(),
        });
        IMAGES.with(|i| {
            let mut images = i.borrow_mut();
            if images.len() == images.capacity() {
                images.retain(|i| i.strong_count() != 0);
            }
            images.push(Rc::downgrade(&image));
        });
        image
    }

    /// Runs `f` on the string table and the body of the image; an error when
    /// the memory was given up before `f` was done.
    pub(super) fn read<R>(
        &self,
        f: impl FnOnce(StringTable<'_>, &[u8], &CountedStrings) -> DResult<R>,
    ) -> DResult<R> {
        self.bytes(|image| {
            let (table, body) = super::unframe(image)?;
            let mut table = StringTable::new(table)?;
            if self.own.get().is_none() {
                // SAFETY: the segment's bytes, as `new`'s contract has it:
                // they are written again only after a restart, and no string
                // of a request, or of a unit kept from one, is looked at
                // after that (the units are dropped first, and dropping an
                // uncounted string does not touch it). It is not a permanent
                // string, so no cache keeps its address. (A child of
                // `pcntl_fork()` that lives on past a restart has the same
                // strings changed under it with php-src.)
                table = unsafe { table.in_place() };
            }
            f(table, body, &self.counted)
        })?
    }

    /// Runs `f` on the bytes of the image; an error when the memory was
    /// given up before `f` was done.
    fn bytes<R>(&self, f: impl FnOnce(&[u8]) -> R) -> DResult<R> {
        const GONE: DecodeError = DecodeError("the cache was restarted under its reader");
        if let Some(own) = self.own.get() {
            return Ok(f(own));
        }
        let current = || (self.place.is_current)(self.place.generation);
        if !current() {
            return Err(GONE);
        }
        // SAFETY: `new`'s contract: the image is what it was, and stays so
        // while the generation does. (A process without the reader lock can
        // see it change in between: every access is checked against the
        // bounds taken here, and the result is not used, see below.)
        let image = unsafe { self.place.image.as_ref() };
        let r = f(image);
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        if current() {
            Ok(r)
        } else {
            Err(GONE)
        }
    }
}

/// What an op array shares with the rest of its unit, which its encoded form
/// leaves out.
#[derive(Debug)]
pub(super) struct Shared {
    /// The functions and classes its code declares.
    pub(super) decls: Option<Rc<DeclTable>>,
    /// Its function's parameters.
    pub(super) arg_info: Rc<[ParamInfo]>,
}

/// An op array not read yet.
#[derive(Debug)]
pub(super) struct Stored {
    pub(super) image: Rc<SharedImage>,
    /// Its bytes within the image's body.
    pub(super) at: u32,
    pub(super) len: u32,
    pub(super) shared: Shared,
    /// The function whose static variables it binds, or null.
    pub(super) statics_of: *const UserFunction,
}

impl Stored {
    fn read(self) -> DResult<Box<OpArray>> {
        let Stored {
            image,
            at,
            len,
            shared,
            statics_of,
        } = self;
        image.read(|table, body, counted| {
            let (at, len) = (at as usize, len as usize);
            let bytes = body
                .get(at..at.saturating_add(len))
                .ok_or(DecodeError("truncated"))?;
            let mut r = Reader::asking(table, bytes, counted, false);
            let mut oa = graph::decode_op_array(&mut r, shared)?;
            r.expect_end()?;
            oa.statics_of = statics_of;
            Ok(oa)
        })
    }
}

/// An op array read back, or left in the image.
pub(super) enum Body {
    Made(Box<OpArray>),
    Stored(Stored),
}

impl Body {
    /// Its static variables are those of the function `owner`.
    pub(super) fn belongs_to(&mut self, owner: *const UserFunction) {
        match self {
            Body::Made(oa) => oa.statics_of = owner,
            Body::Stored(s) => s.statics_of = owner,
        }
    }

    pub(super) fn into_slot(self) -> OpArraySlot {
        let slot = OpArraySlot::default();
        match self {
            Body::Made(oa) => drop(slot.made.set(oa)),
            Body::Stored(s) => slot.stored.set(Some(Box::new(s))),
        }
        slot
    }
}

/// The op array of a function on C's ops: there is none (an abstract method,
/// a function compiled for the old ops), it is here, or it is still in the
/// script cache's segment and read when it is asked for.
#[derive(Default)]
pub struct OpArraySlot {
    made: OnceCell<Box<OpArray>>,
    stored: Cell<Option<Box<Stored>>>,
}

impl std::fmt::Debug for OpArraySlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.made.get() {
            Some(oa) => oa.fmt(f),
            None if self.is_set() => f.write_str("(in the script cache)"),
            None => f.write_str("(none)"),
        }
    }
}

impl OpArraySlot {
    /// Makes an empty slot what `other` is.
    pub(super) fn fill(&self, other: OpArraySlot) {
        debug_assert!(!self.is_set(), "a function has one op array");
        self.stored.set(other.stored.into_inner());
        if let Some(oa) = other.made.into_inner() {
            let _ = self.made.set(oa);
        }
    }

    /// The op array, if the function has one.
    #[inline]
    pub(crate) fn get(&self) -> Option<&Box<OpArray>> {
        match self.made.get() {
            Some(oa) => Some(oa),
            None => self.read(),
        }
    }

    #[cold]
    #[inline(never)]
    fn read(&self) -> Option<&Box<OpArray>> {
        // (Not the request's memory: it stays with the kept unit.)
        php_memlimit::persistent(|| {
            let stored = self.stored.take()?;
            let oa = stored.read().unwrap_or_else(|e| lost(&e));
            Some(self.made.get_or_init(|| oa))
        })
    }

    /// Whether the function has an op array, without reading it.
    pub(crate) fn is_set(&self) -> bool {
        if self.made.get().is_some() {
            return true;
        }
        let stored = self.stored.take();
        let is = stored.is_some();
        self.stored.set(stored);
        is
    }

    /// Gives the function its op array; `oa` back when it has one.
    pub(crate) fn set(&self, oa: Box<OpArray>) -> Result<(), Box<OpArray>> {
        if self.is_set() {
            return Err(oa);
        }
        self.made.set(oa)
    }
}

/// An op array that cannot be read when it is needed: see the module's text.
/// (`php -S` collects what a request writes to this descriptor, so the message
/// shows in the other SAPIs only.)
#[cold]
fn lost(e: &DecodeError) -> ! {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "Fatal Error Opcache: a cached function cannot be read ({e})"
    );
    std::process::abort()
}
