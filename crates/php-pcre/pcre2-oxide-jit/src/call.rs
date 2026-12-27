//! The call into the native code of a pattern and the call back from it.
//!
//! A call passes the native code one `Ctx`, which has what the code reads
//! and the counters it writes back. The code calls back into Rust only to
//! make room in the buffer of the frames.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr;

use pcre2_oxide::raw::internal::{
    Attempt, Call, Native, PlainCode, StackNeeds, WideTest, CALL_FIELDS, NATIVE_BAIL, NATIVE_MATCH,
    NATIVE_ROOM,
};
use pcre2_oxide::raw::{
    PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_ERROR_INTERNAL, PCRE2_NOTBOL, PCRE2_NOTEMPTY,
    PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL,
};

use pcre2_oxide::raw::match_data::Word;

use crate::exec::ExecMemory;

/// The code of the second scheme turns back, and the match runs in the
/// interpreter.
pub(crate) const BAIL: i32 = NATIVE_BAIL;
/// The code of the second scheme needs a longer stack.
pub(crate) const ROOM: i32 = NATIVE_ROOM;

/// The words of a backtracking point in the buffer of the frames.
pub(crate) const REC: usize = 4;

/// `^` fails, `PCRE2_NOTBOL`.
pub(crate) const F_NOTBOL: u64 = 1;
/// `$` fails, `PCRE2_NOTEOL`.
pub(crate) const F_NOTEOL: u64 = 2;
/// `$` matches only at the very end, `PCRE2_DOLLAR_ENDONLY`.
pub(crate) const F_DOLLAR_ENDONLY: u64 = 4;
/// A match of the empty string at the start of this try fails,
/// `PCRE2_NOTEMPTY` and `PCRE2_NOTEMPTY_ATSTART`.
pub(crate) const F_EMPTY_FAILS: u64 = 8;
/// A match ends at the end of the subject, `PCRE2_ENDANCHORED`.
pub(crate) const F_END_ANCHORED: u64 = 16;

/// The callback that makes room for a record at `top`, at a depth of
/// points, or 0 for the record of a capture: `room(ctx, depth, top)`.
/// Returns 0, or the error that ends the match.
pub(crate) type Room = extern "C" fn(*mut Ctx, usize, usize) -> i32;

/// php-pcre: the callback that tests the character above 255 at a
/// position with a test of the code: `wide(ctx, test, at)`. Returns 1 when
/// the character passes and 0 when it fails.
pub(crate) type WideFn = extern "C" fn(*mut Ctx, usize, usize) -> i32;

/// What a call passes to the native code, and the state of its try that the
/// code rarely needs, which leaves the registers to the rest. Every field is a word, so the
/// offsets are the same on every target. The fields up to `stack_end` are
/// those of a `Call`, in its order, which is all that code without a stack
/// reads and writes.
#[repr(C)]
pub(crate) struct Ctx {
    /// The subject up to its end, which a scan of a substring may put
    /// before the true end.
    pub subject: *const u8,
    pub len: usize,
    pub true_end: usize,
    /// The start of the first try, and on return the last start that is done
    /// with.
    pub start: usize,
    /// The last start that the code may try.
    pub last_start: usize,
    pub start_offset: usize,
    /// The character tables of the pattern.
    pub tables: *const u8,
    /// The maps of the classes, and after them the one of the first code
    /// units and those of the runs. php-pcre: each is a bit of a table of 256
    /// bytes, a byte for each code unit, in place of a bitmap of 32 bytes, so
    /// that a test is one load. Eight maps share a table, and with it the
    /// lines of the cache.
    pub classes: *const u8,
    /// The buffer of the frames. The code reads it again after each call
    /// of `room`.
    pub buf: *mut u64,
    /// The words of the captures at the start of the buffer.
    pub base: usize,
    pub match_limit: u64,
    pub depth_limit: u64,
    /// The `F_` bits.
    pub flags: u64,
    /// The end of a match.
    pub end: usize,
    /// The earliest and the furthest positions that the try looked at.
    pub start_used: usize,
    pub last_used: usize,
    /// The stack of the second scheme and its end.
    pub stack: usize,
    pub stack_end: usize,
    /// The place after a code unit that a match must have, up to which a
    /// try needs no search for one.
    pub req: usize,
    /// The ready words of the buffer, which the code reads again after
    /// each call of `room`.
    pub cap: usize,
    /// The depth of points at which the next one calls `room`, the lower
    /// of the depth of growth and the depth limit.
    pub hot_limit: usize,
    /// The frames counted against the match limit.
    pub calls: u64,
    /// The words of the captures of a match that are set.
    pub otop: usize,
    /// The points on the buffer.
    pub depth: usize,
    /// The record of the innermost group, or `usize::MAX`.
    pub group: usize,
    /// The words of the point that backtracking popped.
    pub rec_eptr: usize,
    pub rec_aux: usize,
    pub rec_group: usize,
    pub room: Room,
    /// The `Attempt` of the try, for `room`.
    pub attempt: *mut c_void,
    /// php-pcre: the callback for the tests of characters above 255, and
    /// the tests.
    pub wide: WideFn,
    pub tests: *const WideTest,
    pub tests_len: usize,
}

/// The bytes of the fields that code without a stack reads and writes.
pub(crate) const CALL_BYTES: i32 = (CALL_FIELDS[CALL_FIELDS.len() - 1] + 8) as i32;

// The native code reads a `Call` as the start of a `Ctx`.
const _: () = {
    let ctx = [
        offset_of!(Ctx, subject),
        offset_of!(Ctx, len),
        offset_of!(Ctx, true_end),
        offset_of!(Ctx, start),
        offset_of!(Ctx, last_start),
        offset_of!(Ctx, start_offset),
        offset_of!(Ctx, tables),
        offset_of!(Ctx, classes),
        offset_of!(Ctx, buf),
        offset_of!(Ctx, base),
        offset_of!(Ctx, match_limit),
        offset_of!(Ctx, depth_limit),
        offset_of!(Ctx, flags),
        offset_of!(Ctx, end),
        offset_of!(Ctx, start_used),
        offset_of!(Ctx, last_used),
        offset_of!(Ctx, stack),
        offset_of!(Ctx, stack_end),
        offset_of!(Ctx, req),
    ];
    let mut k = 0;
    while k < ctx.len() {
        assert!(ctx[k] == CALL_FIELDS[k] && ctx[k] == 8 * k);
        k += 1;
    }
};

/// The offsets of the fields of `Ctx` for the code generator.
pub(crate) mod off {
    use super::*;

    const fn at(offset: usize) -> i32 {
        offset as i32
    }

    pub const SUBJECT: i32 = at(offset_of!(Ctx, subject));
    pub const LEN: i32 = at(offset_of!(Ctx, len));
    pub const TRUE_END: i32 = at(offset_of!(Ctx, true_end));
    pub const START: i32 = at(offset_of!(Ctx, start));
    pub const LAST_START: i32 = at(offset_of!(Ctx, last_start));
    pub const START_OFFSET: i32 = at(offset_of!(Ctx, start_offset));
    pub const TABLES: i32 = at(offset_of!(Ctx, tables));
    pub const CLASSES: i32 = at(offset_of!(Ctx, classes));
    pub const BUF: i32 = at(offset_of!(Ctx, buf));
    pub const CAP: i32 = at(offset_of!(Ctx, cap));
    pub const HOT_LIMIT: i32 = at(offset_of!(Ctx, hot_limit));
    pub const BASE: i32 = at(offset_of!(Ctx, base));
    pub const MATCH_LIMIT: i32 = at(offset_of!(Ctx, match_limit));
    pub const DEPTH_LIMIT: i32 = at(offset_of!(Ctx, depth_limit));
    pub const FLAGS: i32 = at(offset_of!(Ctx, flags));
    pub const CALLS: i32 = at(offset_of!(Ctx, calls));
    pub const LAST_USED: i32 = at(offset_of!(Ctx, last_used));
    pub const START_USED: i32 = at(offset_of!(Ctx, start_used));
    pub const END: i32 = at(offset_of!(Ctx, end));
    pub const OTOP: i32 = at(offset_of!(Ctx, otop));
    pub const DEPTH: i32 = at(offset_of!(Ctx, depth));
    pub const GROUP: i32 = at(offset_of!(Ctx, group));
    pub const REC_EPTR: i32 = at(offset_of!(Ctx, rec_eptr));
    pub const REC_AUX: i32 = at(offset_of!(Ctx, rec_aux));
    pub const REC_GROUP: i32 = at(offset_of!(Ctx, rec_group));
    pub const ROOM: i32 = at(offset_of!(Ctx, room));
    pub const STACK: i32 = at(offset_of!(Ctx, stack));
    pub const STACK_END: i32 = at(offset_of!(Ctx, stack_end));
    pub const REQ: i32 = at(offset_of!(Ctx, req));
    pub const WIDE: i32 = at(offset_of!(Ctx, wide));
}

/// What the code of the second scheme needs of its caller. php-pcre: what
/// `quick()` reads comes first.
#[repr(C)]
pub(crate) struct Needs {
    /// The frames that the code leaves below the limit of a match.
    pub spare: u32,
    /// Whether the code pushes nothing and reads and writes only the fields
    /// of a `Call`, so that it runs by `quick()`.
    pub stackless: bool,
    /// Whether the code reads and writes only the fields of a `Call`, so
    /// that it runs by `quick()` with a stack in them.
    pub call_only: bool,
    /// The words that the stack has to have free at the start of a try.
    pub reserve: usize,
    /// The most frames that the interpreter has at once, those of finished
    /// iterations aside.
    pub depth: usize,
    /// The most frames of a finished iteration and the least words that it
    /// leaves on the stack, for the group with the most frames to a word.
    pub iteration: (usize, usize),
}

/// The native code of a pattern and the data that it reads. php-pcre: what
/// `quick()` reads comes first.
#[repr(C)]
pub(crate) struct JitCode {
    /// php-pcre: the code runs by `run_plain()`: that of the second scheme
    /// without a stack.
    plain: bool,
    /// What the code of the second scheme needs, or `None` for the code
    /// of the first one.
    second: Option<Needs>,
    mem: ExecMemory,
    /// php-pcre: tables of 256 bytes (`Ctx::classes`).
    classes: Box<[[u8; 256]]>,
    /// php-pcre: the tests of characters above 255 (`Ctx::tests`).
    tests: Box<[WideTest]>,
}

impl JitCode {
    /// # Safety
    ///
    /// `mem` has the code of a function `extern "C" fn(*mut Ctx) -> i32`
    /// that the emitter made from a program with `classes` and `tests`. The
    /// code reads and writes only through the pointers of its `Ctx`, inside
    /// the lengths that the `Ctx` gives. The code of the second scheme
    /// writes its stack only between `stack` and `stack_end`, and calls
    /// nothing.
    pub(crate) unsafe fn new(
        mem: ExecMemory,
        classes: Box<[[u8; 256]]>,
        tests: Box<[WideTest]>,
        second: Option<Needs>,
    ) -> JitCode {
        JitCode {
            plain: second
                .as_ref()
                .is_some_and(|needs| needs.call_only && needs.stackless),
            mem,
            classes,
            tests,
            second,
        }
    }

    /// The tries of the second scheme. Any limit turns back, so that the
    /// interpreter gives the error of the limit.
    fn attempt2(&self, at: &mut Attempt<'_>, needs: &Needs) -> i32 {
        let limit = at.match_limit.min(at.depth_limit);
        let limit = u64::from(limit.saturating_sub(needs.spare));
        // The interpreter makes the buffer larger at a depth of frames, and
        // the heap limit of a later match meets the buffer that is left. So
        // a match that could go that deep is for the interpreter. The words
        // on the stack tell how many iterations are finished.
        let grow = at.frames.grow_depth();
        if limit == 0 || grow <= needs.depth {
            return BAIL;
        }
        let need = at.base + needs.reserve;
        let most = match needs.iteration {
            (0, _) => usize::MAX,
            (frames, words) => need + (grow - 1 - needs.depth) * words / frames,
        };
        if at.frames.words().len() < need && at.frames.room(0, need, REC).is_err() {
            return BAIL;
        }
        let flags = flags(at);
        let mut start = at.start;
        loop {
            let words = at.frames.words();
            let (buf, cap) = (words.as_mut_ptr().cast::<u64>(), words.len());
            let mut ctx = Ctx {
                subject: at.subject.as_ptr(),
                len: at.subject.len(),
                true_end: at.true_end,
                start,
                last_start: at.last_start,
                start_offset: at.start_offset,
                tables: at.tables.as_ptr(),
                classes: self.classes.as_ptr().cast(),
                buf,
                cap,
                hot_limit: 0,
                base: at.base,
                match_limit: limit - 1,
                depth_limit: 0,
                flags,
                calls: 0,
                last_used: 0,
                start_used: 0,
                end: start,
                otop: 0,
                depth: 0,
                group: usize::MAX,
                rec_eptr: 0,
                rec_aux: 0,
                rec_group: 0,
                room,
                attempt: ptr::null_mut(),
                wide,
                tests: self.tests.as_ptr(),
                tests_len: self.tests.len(),
                stack: buf as usize + 8 * at.base,
                stack_end: buf as usize + 8 * cap.min(most),
                req: usize::MAX,
            };
            // SAFETY: the memory has the code of such a function, as `new`
            // requires.
            let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
                unsafe { std::mem::transmute(self.mem.addr()) };
            // SAFETY: the code reads and writes only through the `Ctx`, whose
            // pointers and lengths are those of live slices. It never calls
            // `room`, so the null `attempt` is never read.
            let rc = unsafe { entry(&mut ctx) };
            if rc == ROOM {
                start = ctx.start;
                // A try that ran out of stack may have set captures.
                at.frames.words()[..at.base].fill(Word::UNSET);
                if cap >= most || at.frames.room(0, most.min(cap * 2), REC).is_err() {
                    return BAIL;
                }
                continue;
            }
            at.start = ctx.start;
            at.end = ctx.end;
            at.last_used = ctx.last_used;
            at.start_used = ctx.start_used;
            at.calls = 0;
            if rc == NATIVE_MATCH {
                let caps = &at.frames.words()[..at.base];
                at.otop = (0..at.base / 2)
                    .rev()
                    .find(|&c| caps[2 * c + 1] != Word::UNSET)
                    .map_or(0, |c| 2 * c + 2);
            }
            return rc;
        }
    }
}

/// The `F_` bits of a match.
fn flags(at: &Attempt<'_>) -> u64 {
    bits(at.moptions, at.poptions, at.start == at.start_offset)
}

/// The `F_` bits of the options of a match and of its pattern, for a try
/// at the start offset or after it.
fn bits(moptions: u32, poptions: u32, at_offset: bool) -> u64 {
    let empty_fails =
        moptions & PCRE2_NOTEMPTY != 0 || (moptions & PCRE2_NOTEMPTY_ATSTART != 0 && at_offset);
    let bits = [
        (moptions & PCRE2_NOTBOL != 0, F_NOTBOL),
        (moptions & PCRE2_NOTEOL != 0, F_NOTEOL),
        (poptions & PCRE2_DOLLAR_ENDONLY != 0, F_DOLLAR_ENDONLY),
        (empty_fails, F_EMPTY_FAILS),
        (
            (moptions | poptions) & PCRE2_ENDANCHORED != 0,
            F_END_ANCHORED,
        ),
    ];
    bits.iter().filter(|(on, _)| *on).fold(0, |f, (_, b)| f | b)
}

impl Native for JitCode {
    fn short_only(&self) -> bool {
        self.second.is_some()
    }

    fn stackless(&self) -> Option<usize> {
        self.second
            .as_ref()
            .and_then(|needs| needs.stackless.then_some(needs.depth))
    }

    fn stack_needs(&self) -> Option<StackNeeds> {
        let needs = self.second.as_ref()?;
        (needs.call_only && !needs.stackless).then_some(StackNeeds {
            reserve: needs.reserve,
            depth: needs.depth,
            iteration: needs.iteration,
        })
    }

    fn quick(&self, call: &mut Call<'_>) -> i32 {
        let Some(needs) = self.second.as_ref().filter(|needs| needs.call_only) else {
            return BAIL;
        };
        // Code that pushes has the words of a try on its stack.
        if !needs.stackless && call.stack_words() < needs.reserve {
            return PCRE2_ERROR_INTERNAL;
        }
        #[cfg(test)]
        probe::ENTRIES.with(|n| n.set(n.get() + 1));
        // The code tries starts up to the last one without checks of its
        // own in release builds, and reads the code unit at each start but
        // the one at the end.
        let (start, last) = (call.start(), call.last_start());
        if start > last || last > call.len() || last == call.len() && start < last {
            return PCRE2_ERROR_INTERNAL;
        }
        // Any limit turns back, as in `attempt2()`.
        let limit = call.limit();
        if limit <= u64::from(needs.spare) {
            return BAIL;
        }
        // Most matches have none of the options that the code looks at.
        const LOOKED_AT: u32 = PCRE2_NOTBOL
            | PCRE2_NOTEOL
            | PCRE2_NOTEMPTY
            | PCRE2_NOTEMPTY_ATSTART
            | PCRE2_ENDANCHORED
            | PCRE2_DOLLAR_ENDONLY;
        let (moptions, poptions) = call.options();
        let flags = match (moptions | poptions) & LOOKED_AT {
            0 => 0,
            _ => bits(moptions, poptions, call.start() == call.start_offset()),
        };
        call.prepare(
            self.classes.as_ptr().cast(),
            flags,
            limit - u64::from(needs.spare) - 1,
        );
        // SAFETY: the memory has the code of such a function, as `new`
        // requires.
        let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
            unsafe { std::mem::transmute(self.mem.addr()) };
        // SAFETY: the code reads and writes only the fields of a `Call`, the
        // start of a `Ctx`, as the emitter checked. Their pointers are
        // those of the slices that made the `Call`, with their lengths, and
        // of the classes of this code. The starts are checked above. Code
        // that pushes writes the words from `stack` to `stack_end` too,
        // which are a part of the slice of the captures that the `Call`
        // borrows. It has the words of a try there, as checked above, and
        // compares with the end before it takes more.
        unsafe { entry(call.as_mut_ptr().cast()) }
    }

    fn plain(&self, poptions: u32) -> Option<PlainCode> {
        let needs = self.second.as_ref().filter(|_| self.plain)?;
        Some(PlainCode {
            frames: needs.spare.checked_add(1)?,
            flags: bits(0, poptions, true),
            flags_not_empty: bits(PCRE2_NOTEMPTY_ATSTART, poptions, true),
        })
    }

    fn run_plain(&self, call: &mut Call<'_>) -> i32 {
        // As in `quick()`, whose other checks `plain()` has made.
        if !self.plain || !call.starts_fit() {
            return PCRE2_ERROR_INTERNAL;
        }
        #[cfg(test)]
        probe::ENTRIES.with(|n| n.set(n.get() + 1));
        call.set_classes(self.classes.as_ptr().cast());
        // SAFETY: the memory has the code of such a function, as `new`
        // requires.
        let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
            unsafe { std::mem::transmute(self.mem.addr()) };
        // SAFETY: as in `quick()`: the code reads and writes only the fields
        // of a `Call`, whose pointers are those of the slices that made it
        // and of the classes of this code. The starts are checked above, and
        // the code has no stack.
        unsafe { entry(call.as_mut_ptr().cast()) }
    }

    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        #[cfg(test)]
        probe::ENTRIES.with(|n| n.set(n.get() + 1));
        // The code reads the subject up to the true end and tries starts
        // up to the last one without checks of its own in release builds,
        // and reads the code unit at each start but the one at the end.
        if at.start > at.last_start
            || at.last_start > at.subject.len()
            || at.last_start == at.subject.len() && at.start < at.last_start
            || at.true_end > at.subject.len()
            || at.frames.words().len() < at.base
        {
            return PCRE2_ERROR_INTERNAL;
        }
        if let Some(needs) = &self.second {
            return self.attempt2(at, needs);
        }
        let depth_limit = at.depth_limit as usize;
        let hot_limit = at.frames.grow_depth().min(depth_limit);
        let words = at.frames.words();
        let (buf, cap) = (words.as_mut_ptr().cast::<u64>(), words.len());
        let flags = flags(at);

        let mut ctx = Ctx {
            subject: at.subject.as_ptr(),
            len: at.subject.len(),
            true_end: at.true_end,
            start: at.start,
            last_start: at.last_start,
            start_offset: at.start_offset,
            tables: at.tables.as_ptr(),
            classes: self.classes.as_ptr().cast(),
            buf,
            cap,
            hot_limit,
            base: at.base,
            match_limit: u64::from(at.match_limit),
            depth_limit: u64::from(at.depth_limit),
            flags,
            calls: u64::from(at.calls),
            last_used: at.last_used,
            start_used: at.start_used,
            end: at.start,
            otop: 0,
            depth: 0,
            group: usize::MAX,
            rec_eptr: 0,
            rec_aux: 0,
            rec_group: 0,
            room,
            attempt: ptr::from_mut(at).cast(),
            wide,
            tests: self.tests.as_ptr(),
            tests_len: self.tests.len(),
            stack: 0,
            stack_end: 0,
            req: usize::MAX,
        };
        // SAFETY: the memory has the code of such a function, as `new`
        // requires.
        let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
            unsafe { std::mem::transmute(self.mem.addr()) };
        // SAFETY: the code reads and writes only through the `Ctx`. Its
        // pointers are those of the subject, the tables, the classes and
        // the ready words of the buffer with their lengths, which stay
        // valid until the code calls `room`, and it reads them again after
        // that. Nothing else uses the `Attempt` while the code runs.
        let rc = unsafe { entry(&mut ctx) };

        let Ok(calls) = u32::try_from(ctx.calls) else {
            return PCRE2_ERROR_INTERNAL;
        };
        at.start = ctx.start;
        at.calls = calls;
        at.last_used = ctx.last_used;
        at.start_used = ctx.start_used;
        at.end = ctx.end;
        at.otop = ctx.otop;
        rc
    }
}

/// Makes the room for a point at `top`, and grows the buffer when the
/// point at `depth` reaches the depth of growth.
extern "C" fn room(ctx: *mut Ctx, depth: usize, top: usize) -> i32 {
    // SAFETY: the native code passes the `Ctx` that `attempt` made, which
    // lives across the call, and nothing else uses it until the call
    // returns.
    let ctx = unsafe { &mut *ctx };
    // SAFETY: the `Ctx` points to the `Attempt` of the try, which nothing
    // else uses while the native code runs.
    let at = unsafe { &mut *ctx.attempt.cast::<Attempt<'_>>() };
    if let Err(rc) = at.frames.room(depth, top, REC) {
        return rc;
    }
    ctx.hot_limit = at.frames.grow_depth().min(ctx.depth_limit as usize);
    let words = at.frames.words();
    ctx.buf = words.as_mut_ptr().cast();
    ctx.cap = words.len();
    0
}

/// php-pcre: whether the character above 255 at `at` passes the test at
/// the index `test` of the code, `WideFn`.
extern "C" fn wide(ctx: *mut Ctx, test: usize, at: usize) -> i32 {
    // SAFETY: the native code passes the `Ctx` that `attempt` made, which
    // lives across the call and which the code does not use until it
    // returns. Its subject and its tests are those of live slices with
    // their lengths.
    let (subject, tests) = unsafe {
        let ctx = &*ctx;
        (
            std::slice::from_raw_parts(ctx.subject, ctx.len),
            std::slice::from_raw_parts(ctx.tests, ctx.tests_len),
        )
    };
    match tests.get(test) {
        Some(test) if at < subject.len() => i32::from(test.matches_at(subject, at)),
        _ => 0,
    }
}

#[cfg(test)]
pub(crate) mod probe {
    use std::cell::Cell;

    // The initializer is const, and the lint fires on it all the same.
    #[allow(clippy::missing_const_for_thread_local)]
    mod counter {
        use super::Cell;

        thread_local! {
            /// The calls of native code on this thread, which tests check
            /// to see that the code ran.
            pub(crate) static ENTRIES: Cell<usize> = const { Cell::new(0) };
        }
    }

    pub(crate) use counter::ENTRIES;
}
