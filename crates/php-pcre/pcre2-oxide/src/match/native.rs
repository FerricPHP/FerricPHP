//! The hook for native code that runs a try of a match.
//!
//! A crate with a code generator turns the `Program` of a pattern into
//! native code and gives it to the pattern as a `Native`. `pcre2_match()`
//! then runs the tries with it, in place of `match()` of pcre2_match.c. The
//! native code goes on by itself from one start position to the next where
//! only the first code unit can rule a start out. The other optimizations of
//! the start and the vector of offsets stay here. A match that the native
//! code does not cover, such as a partial one, runs in the engine of the
//! frames.
//!
//! The native code keeps its backtracking points in the buffer of the
//! frames and counts them as the frames of the original, so the match
//! limit, the depth limit and the heap limit stop it where they stop the
//! original.

use super::direct::Direct;
use super::engine::{Frames, Matcher, Results, READY_STEP};
use super::program::{Fit, Program};
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::TABLES_LENGTH;
use crate::match_data::{Word, WORD_BYTES};
use crate::memory::Block;

/// The result of a try that matched.
pub const NATIVE_MATCH: i32 = super::engine::MATCH_MATCH;

/// The result of a try that failed.
pub const NATIVE_NOMATCH: i32 = super::engine::MATCH_NOMATCH;

/// The result of tries that leave the match to the interpreter, which
/// takes it from its beginning.
pub const NATIVE_BAIL: i32 = i32::MIN;

/// The result of tries of code that runs by `Native::quick()` with a stack
/// and needs a longer one. The start of the try that ran out of it is in
/// the `Call`, and that try may have set captures.
pub const NATIVE_ROOM: i32 = i32::MIN + 1;

/// What code that runs by `Native::quick()` with a stack needs of its
/// caller.
#[derive(Clone, Copy, Debug)]
pub struct StackNeeds {
    /// The words that the stack has to have free at the start of a try.
    pub reserve: usize,
    /// The most frames that the interpreter has at once, those of finished
    /// iterations aside.
    pub depth: usize,
    /// The most frames of a finished iteration and the least words that it
    /// leaves on the stack, for the group with the most frames to a word.
    pub iteration: (usize, usize),
}

/// The text, in code units, that the searches of a small pattern look at
/// before it gets native code that it was promised. Native code costs
/// about as much time to make as the interpreter takes for this much text,
/// so a pattern that sees less of it is faster without. A larger pattern
/// costs more to make and waits for more text.
pub const HOT_TEXT: usize = 64 * 1024;

/// The text, in code units, that a search counts for besides the text that
/// it looks at, as the interpreter costs more than native code for each
/// call as well as for each code unit.
///
/// php-pcre: the original counts the text alone, so a pattern searched
/// often on short subjects never gets its code. A search costs the
/// interpreter about 64 units of text more than native code: native code
/// saved MediaWiki's IPv4 check 1,980 instructions a call (3,220 against
/// 1,240), and the interpreter takes about 29 instructions a unit of the
/// text that pays for the code of a small pattern (1.9 million, against
/// 21 million for that check).
pub const CALL_TEXT: usize = 64;

/// Native code that a pattern gets once its searches have looked at
/// `limit` code units.
pub struct Hot<U: CodeUnit> {
    make: fn(RealCode<'_, U>) -> Option<NativeCode>,
    limit: usize,
    seen: std::sync::atomic::AtomicUsize,
}

impl<U: CodeUnit> Hot<U> {
    pub(crate) fn new(make: fn(RealCode<'_, U>) -> Option<NativeCode>, limit: usize) -> Hot<U> {
        Hot {
            make,
            limit,
            seen: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Counts a search that looked at `len` code units. True for the one
    /// search that makes the pattern hot, also when other threads count at
    /// once. A pattern that is past it, also for code that failed, pays one
    /// read.
    #[inline]
    pub(crate) fn add(&self, len: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        let limit = self.limit;
        if self.seen.load(Relaxed) >= limit {
            return false;
        }
        let len = len.min(limit);
        let before = self.seen.fetch_add(len, Relaxed);
        before < limit && before + len >= limit
    }

    /// The native code for `re`.
    pub(crate) fn make(&self, re: RealCode<'_, U>) -> Option<NativeCode> {
        (self.make)(re)
    }
}

/// Native code of a pattern. A pattern stays shareable between threads and
/// safe across a panic with it, as it is without.
pub trait Native: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe {
    /// A try at the start position of `at`, and when it fails, at the ones
    /// after it up to `at.last_start`, or up to an earlier one. Leaves the
    /// last start that is done with in `at.start`. Returns `NATIVE_MATCH`
    /// with the end of the match in `at.end` and the captures at the start
    /// of the buffer, `NATIVE_NOMATCH`, or a negative error code. The
    /// captures are unset at the start of a try, and a try that fails
    /// leaves them unset. The counters of `at` are those of its last try.
    fn attempt(&self, at: &mut Attempt<'_>) -> i32;

    /// Whether the code runs only on the direct way, where it can turn
    /// back to the interpreter.
    fn short_only(&self) -> bool {
        false
    }

    /// The most backtracking points that a try of the code has at once,
    /// when the code needs no stack of its own and runs by `quick()`.
    fn stackless(&self) -> Option<usize> {
        None
    }

    /// What the code needs of its stack, when it has one and runs by
    /// `quick()` all the same.
    fn stack_needs(&self) -> Option<StackNeeds> {
        None
    }

    /// php-pcre: what `run_plain()` takes besides for matches of a pattern
    /// with the options `poptions`, when the code runs by it.
    fn plain(&self, poptions: u32) -> Option<PlainCode> {
        let _ = poptions;
        None
    }

    /// php-pcre: `quick()` for code without a stack that `plain()` tells of.
    /// The call has the bits and the limit of the native code already, from
    /// `Call::plain()`.
    fn run_plain(&self, call: &mut Call<'_>) -> i32 {
        let _ = call;
        NATIVE_BAIL
    }

    /// The tries of `attempt()` for code that `stackless()` or
    /// `stack_needs()` tells of, with all that they read in `call`. Returns
    /// `NATIVE_MATCH` with the end of the match and the captures in `call`,
    /// `NATIVE_NOMATCH`, `NATIVE_BAIL`, `NATIVE_ROOM`, or a negative error
    /// code.
    fn quick(&self, call: &mut Call<'_>) -> i32 {
        let _ = call;
        NATIVE_BAIL
    }
}

/// php-pcre: what code that runs by `Native::run_plain()` takes in its
/// `Call` for a match that has no option but those of the start.
#[derive(Clone, Copy, Debug)]
pub struct PlainCode {
    /// The frames that the code takes from the limit of a match. It leaves
    /// a match with a lower limit to the interpreter.
    pub frames: u32,
    /// The bits of the options of a match without options.
    pub flags: u64,
    /// Those of a match that must not be empty at the start offset, and that
    /// starts there.
    pub flags_not_empty: u64,
}

/// Native code with what it takes from its pattern. php-pcre: what the
/// direct way reads comes first.
#[repr(C)]
pub struct NativeCode {
    native: Box<dyn Native>,
    /// The plan of the direct way, which the pattern gives it.
    direct: Option<Direct>,
    fit: Fit,
    skips_runs: bool,
    short_only: bool,
    stackless: Option<usize>,
    stack: Option<StackNeeds>,
}

impl NativeCode {
    /// Native code made from `program`.
    pub fn new(program: &Program, native: Box<dyn Native>) -> NativeCode {
        NativeCode {
            fit: program.fit(),
            skips_runs: program.skips_runs(),
            short_only: native.short_only(),
            stackless: native.stackless(),
            stack: native.stack_needs(),
            direct: None,
            native,
        }
    }

    /// Works out the plan of the direct way for the pattern of the code.
    pub(crate) fn plan<U: CodeUnit>(&mut self, re: RealCode<'_, U>) {
        let plain = self.native.plain(re.overall_options);
        self.direct = Direct::of(re, self.skips_runs, self.stackless, self.stack, plain);
    }

    /// Whether the code turns back where the direct way does not run it.
    #[inline]
    pub(crate) fn needs_direct(&self) -> bool {
        self.short_only
    }

    /// The plan of the direct way, if the matches of the pattern can take it.
    #[inline]
    pub(crate) fn direct(&self) -> Option<&Direct> {
        self.direct.as_ref()
    }

    /// A try of the native code.
    #[inline]
    pub(crate) fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        self.native.attempt(at)
    }

    /// Tries of code that runs by `Native::quick()`.
    #[inline]
    pub(crate) fn quick(&self, call: &mut Call<'_>) -> i32 {
        self.native.quick(call)
    }

    /// Tries of code that runs by `Native::run_plain()`.
    #[inline]
    pub(crate) fn run_plain(&self, call: &mut Call<'_>) -> i32 {
        self.native.run_plain(call)
    }

    /// Whether the native code still fits the pattern.
    #[inline]
    pub(crate) fn fits<U: CodeUnit>(&self, re: &RealCode<'_, U>) -> bool {
        self.fit.fits(re)
    }

    /// Whether a search skips runs that the native code does not. The
    /// native code then tries one start at a time, so that the search can
    /// skip.
    #[inline]
    pub(crate) fn skips_runs(&self) -> bool {
        self.skips_runs
    }

    /// Whether the long way leaves the code to the interpreter.
    #[inline]
    pub(crate) fn short_only(&self) -> bool {
        self.short_only
    }
}

impl Program {
    /// Whether the matches of `re`, the pattern of the program, can take
    /// the direct way. Only there runs code that turns back to the
    /// interpreter, the code of the second scheme.
    pub fn takes_direct_way(&self, re: RealCode<'_, u8>) -> bool {
        Direct::of(re, self.skips_runs(), None, None, None).is_some()
    }
}

impl std::fmt::Debug for NativeCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeCode")
            .field("fit", &self.fit)
            .finish_non_exhaustive()
    }
}

/// The options of a match that the native code leaves to the engine of the
/// frames.
pub(crate) const NOT_NATIVE: u32 = PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT | PCRE2_NO_JIT;

/// A try at a start position, and what the native code reports back.
pub struct Attempt<'a> {
    /// The subject up to its end. Native code runs outside the scans of
    /// substrings, so it is the whole subject.
    pub subject: &'a [u8],
    /// The true end of the subject, where `$` and `\Z` look. It is never
    /// past the end of `subject`, or the try fails with an internal error.
    pub true_end: usize,
    /// The start position of the try.
    pub start: usize,
    /// The last start position that the native code may try by itself,
    /// before the end of the subject when it is after `start`. Up to it a
    /// start whose code unit is not one of `Program::first()` fails.
    pub last_start: usize,
    /// The start offset of the match, where `\G` matches.
    pub start_offset: usize,
    /// The options of the match.
    pub moptions: u32,
    /// The options of the pattern.
    pub poptions: u32,
    /// The character tables of the pattern.
    pub tables: &'a [u8; TABLES_LENGTH],
    /// One of the `NLTYPE_` values.
    pub nltype: u32,
    /// The length of a fixed newline.
    pub nllen: usize,
    /// The code units of a fixed newline.
    pub nl: [u8; 2],
    /// The match limit.
    pub match_limit: u32,
    /// The depth limit.
    pub depth_limit: u32,
    /// The frames counted against the match limit, the try's own included
    /// when it returns.
    pub calls: u32,
    /// The furthest position that the try looked at.
    pub last_used: usize,
    /// The earliest position that the try looked at, which `\b` moves
    /// before the start.
    pub start_used: usize,
    /// The end of the match.
    pub end: usize,
    /// The words of the captures that are set, as `offset_top` of a frame.
    pub otop: usize,
    /// The words of the captures at the start of the buffer.
    pub base: usize,
    /// The buffer of the frames.
    pub frames: &'a mut dyn FrameStack,
}

/// What tries of native code that needs no stack read and write. Each
/// field is a word, in the order of the start of the structure that the
/// native code reads, `CALL_FIELDS`. The pointers come from the slices
/// that `new()` takes, and the fields stay closed, so that the code can
/// trust them.
#[repr(C)]
pub struct Call<'a> {
    subject: *const u8,
    len: usize,
    true_end: usize,
    start: usize,
    last_start: usize,
    start_offset: usize,
    tables: *const u8,
    classes: *const u8,
    buf: *mut Word,
    base: usize,
    match_limit: u64,
    depth_limit: u64,
    flags: u64,
    end: usize,
    start_used: usize,
    last_used: usize,
    stack: usize,
    stack_end: usize,
    /// The place after a code unit that a match must have, up to which
    /// the code knows that a try has one. Zero lets the code look for it,
    /// and `usize::MAX` tells that the caller did.
    req: usize,
    life: std::marker::PhantomData<&'a mut [Word]>,
}

/// The offsets of the fields of `Call`, for the code generator to check
/// against its own structure.
pub const CALL_FIELDS: [usize; 19] = {
    use std::mem::offset_of;
    type C = Call<'static>;
    [
        offset_of!(C, subject),
        offset_of!(C, len),
        offset_of!(C, true_end),
        offset_of!(C, start),
        offset_of!(C, last_start),
        offset_of!(C, start_offset),
        offset_of!(C, tables),
        offset_of!(C, classes),
        offset_of!(C, buf),
        offset_of!(C, base),
        offset_of!(C, match_limit),
        offset_of!(C, depth_limit),
        offset_of!(C, flags),
        offset_of!(C, end),
        offset_of!(C, start_used),
        offset_of!(C, last_used),
        offset_of!(C, stack),
        offset_of!(C, stack_end),
        offset_of!(C, req),
    ]
};

impl<'a> Call<'a> {
    /// The call for a match in `subject` with the captures in `captures`.
    #[inline(always)]
    pub(crate) fn new(
        subject: &'a [u8],
        start_offset: usize,
        tables: &'a [u8; TABLES_LENGTH],
        captures: &'a mut [Word],
    ) -> Call<'a> {
        Call {
            subject: subject.as_ptr(),
            len: subject.len(),
            true_end: subject.len(),
            start: start_offset,
            last_start: start_offset,
            start_offset,
            tables: tables.as_ptr(),
            classes: std::ptr::null(),
            buf: captures.as_mut_ptr(),
            base: captures.len(),
            match_limit: 0,
            depth_limit: 0,
            flags: 0,
            end: start_offset,
            start_used: start_offset,
            last_used: start_offset,
            stack: 0,
            stack_end: 0,
            req: usize::MAX,
            life: std::marker::PhantomData,
        }
    }

    /// php-pcre: the call for `Native::run_plain()` of tries from `starts.0`,
    /// the start offset, up to `starts.1`, with the bits of the options and
    /// the limit as the native code reads them. `req` is zero to let it look
    /// for the code unit that a match must have, or `usize::MAX`. Each field
    /// is written once.
    #[inline(always)]
    pub(crate) fn plain(
        subject: &'a [u8],
        starts: (usize, usize),
        tables: &'a [u8; TABLES_LENGTH],
        captures: &'a mut [Word],
        flags: u64,
        limit: u32,
        req: usize,
    ) -> Call<'a> {
        Call {
            last_start: starts.1,
            flags,
            match_limit: u64::from(limit),
            req,
            ..Call::new(subject, starts.0, tables, captures)
        }
    }

    /// php-pcre: sets one more start of a call of `plain()`, the end of the
    /// subject.
    #[inline(always)]
    pub(crate) fn plain_at_end(&mut self, limit: u32) {
        self.start = self.len;
        self.last_start = self.len;
        self.match_limit = u64::from(limit);
        self.req = usize::MAX;
    }

    /// php-pcre: gives the native code its own data, for `run_plain()`.
    #[inline(always)]
    pub fn set_classes(&mut self, classes: *const u8) {
        self.classes = classes;
    }

    /// php-pcre: whether the starts are in the subject, and only the one at
    /// its end when they end there, as native code trusts them to be.
    #[inline(always)]
    pub fn starts_fit(&self) -> bool {
        self.start <= self.last_start
            && (self.last_start < self.len || self.last_start == self.len && self.start == self.len)
    }

    /// The call for a match in `subject` of code with a stack. The
    /// captures are the first `base` of `words`, and the stack is the
    /// words after them up to `top`.
    pub(crate) fn with_stack(
        subject: &'a [u8],
        start_offset: usize,
        tables: &'a [u8; TABLES_LENGTH],
        words: &'a mut [Word],
        base: usize,
        top: usize,
    ) -> Option<Call<'a>> {
        if base > top || top > words.len() {
            return None;
        }
        let buf = words.as_mut_ptr();
        let mut call = Call::new(subject, start_offset, tables, &mut []);
        call.buf = buf;
        call.base = base;
        let at = buf.expose_provenance();
        call.stack = at + WORD_BYTES * base;
        call.stack_end = at + WORD_BYTES * top;
        Some(call)
    }

    /// The words of the stack.
    #[inline]
    pub fn stack_words(&self) -> usize {
        (self.stack_end - self.stack) / WORD_BYTES
    }

    /// Sets the starts of the next tries, the options of the match and of
    /// the pattern, and the lower of the match limit and the depth limit.
    #[inline]
    pub(crate) fn begin(
        &mut self,
        start: usize,
        last_start: usize,
        options: (u32, u32),
        limit: u32,
    ) {
        self.start = start;
        self.last_start = last_start;
        self.flags = u64::from(options.0) | u64::from(options.1) << 32;
        self.match_limit = u64::from(limit);
        self.req = usize::MAX;
    }

    /// Lets the code look for the code unit that a match must have, which
    /// the caller did not look for.
    #[inline]
    pub(crate) fn seek_required(&mut self) {
        self.req = 0;
    }

    /// Lets the code look for the code unit that a match must have after
    /// the one at `found`, which the caller found.
    #[inline]
    pub(crate) fn seek_required_after(&mut self, found: usize) {
        self.req = found + 1;
    }

    /// The end of the match, and the earliest and the furthest positions
    /// that the try looked at.
    #[inline]
    pub(crate) fn ends(&self) -> (usize, usize, usize) {
        (self.end, self.start_used, self.last_used)
    }

    /// The first start of the tries, and after them the last start that is
    /// done with.
    #[inline]
    pub fn start(&self) -> usize {
        self.start
    }

    /// The last start that the tries may take.
    #[inline]
    pub fn last_start(&self) -> usize {
        self.last_start
    }

    /// The length of the subject.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the subject is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The start offset of the match.
    #[inline]
    pub fn start_offset(&self) -> usize {
        self.start_offset
    }

    /// The options of the match and of the pattern, as `begin()` set them.
    #[inline]
    pub fn options(&self) -> (u32, u32) {
        (self.flags as u32, (self.flags >> 32) as u32)
    }

    /// The lower of the match limit and the depth limit, as `begin()` set it.
    #[inline]
    pub fn limit(&self) -> u64 {
        self.match_limit
    }

    /// Gives the native code what it reads besides: its own data, its
    /// own bits of the options and its own limit.
    #[inline]
    pub fn prepare(&mut self, classes: *const u8, flags: u64, limit: u64) {
        self.classes = classes;
        self.flags = flags;
        self.match_limit = limit;
    }

    /// The pointer that the native code takes.
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut std::ffi::c_void {
        std::ptr::from_mut(self).cast()
    }
}

/// The buffer of the frames, for the points of the native code.
pub trait FrameStack {
    /// The words of the buffer that are ready, the captures first.
    fn words(&mut self) -> &mut [Word];

    /// The depth of points from which the next one makes the buffer
    /// larger, where the frame after it would pass the end of the buffer
    /// of the original, pcre2_match.c, `match()` at the top of its loop.
    fn grow_depth(&self) -> usize;

    /// Makes the room for `words` words at `top`, and grows the buffer
    /// when a point at `depth` reaches `grow_depth()`. A depth of 0 is the
    /// record of a capture, which is no point. The words in use are the
    /// first `top` ones. Fails with the error of the heap limit or of
    /// memory.
    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32>;
}

/// The buffer of a match as the native code sees it.
pub(crate) struct MatcherFrames<'m, 'a, U: CodeUnit, D: Frames + Results<U>> {
    pub matcher: &'m mut Matcher<'a, U, D>,
    pub frames: &'m mut D::Buffer,
}

impl<U: CodeUnit, D: Frames + Results<U>> FrameStack for MatcherFrames<'_, '_, U, D> {
    fn words(&mut self) -> &mut [Word] {
        self.frames.ready_mut()
    }

    fn grow_depth(&self) -> usize {
        let frame_size = self.matcher.frame_words.saturating_mul(WORD_BYTES).max(1);
        self.matcher
            .heapframes_size
            .div_ceil(frame_size)
            .saturating_sub(1)
    }

    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32> {
        if depth > 0 && depth >= self.grow_depth() {
            let n = depth.saturating_mul(self.matcher.frame_words);
            self.matcher.grow_with(self.frames, n, top)?;
        }
        // The points of a depth take no more room than the frames of the
        // original, so the size of the buffer always has it.
        let need = top.saturating_add(words);
        self.frames.extend(need.saturating_add(READY_STEP));
        if self.frames.ready().len() < need {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        Ok(())
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// A try at `start_match` with native code, in place of `run()`, and
    /// tries at the starts after it up to `last_start`. `start_match` gets
    /// the start of the last one. The captures in the first `ovec_len`
    /// words of the buffer are unset.
    pub(crate) fn run_native(
        &mut self,
        native: &NativeCode,
        frames: &mut D::Buffer,
        start_match: &mut usize,
        last_start: usize,
    ) -> i32 {
        let first_start = *start_match;
        let (re, subject) = (self.re, self.subject);
        let end = self.mb.end_subject;
        let Some(subject) = U::as_bytes(subject).and_then(|s| s.get(..end)) else {
            return PCRE2_ERROR_INTERNAL;
        };
        let mb = &self.mb;
        let nl = mb.newline;
        let mut at = Attempt {
            subject,
            true_end: mb.true_end_subject,
            start: first_start,
            last_start,
            start_offset: mb.start_offset,
            moptions: mb.moptions,
            poptions: mb.poptions,
            tables: re.tables,
            nltype: nl.nltype,
            nllen: nl.nllen,
            nl: nl.nl,
            match_limit: mb.match_limit,
            depth_limit: mb.match_limit_depth,
            calls: mb.match_call_count,
            last_used: mb.last_used_ptr,
            start_used: mb.start_used_ptr,
            end: first_start,
            otop: 0,
            base: self.ovec_len,
            frames: &mut MatcherFrames {
                matcher: self,
                frames,
            },
        };
        let rc = native.native.attempt(&mut at);
        let (calls, last_used, start_used, eptr, otop) =
            (at.calls, at.last_used, at.start_used, at.end, at.otop);
        let start = at.start;
        if start < first_start || start > last_start {
            return PCRE2_ERROR_INTERNAL;
        }
        *start_match = start;
        let mb = &mut self.mb;
        mb.match_call_count = calls;
        mb.last_used_ptr = last_used;
        mb.start_used_ptr = start_used;
        if rc != NATIVE_MATCH {
            return rc;
        }
        if eptr < start || eptr > end || otop > self.ovec_len {
            return PCRE2_ERROR_INTERNAL;
        }

        // pcre2_match.c, OP_END, as `end()` has it.
        mb.end_match_ptr = eptr;
        mb.end_offset_top = otop;
        mb.mark = None;
        mb.last_used_ptr = last_used.max(eptr);
        let top_bracket = usize::from(re.top_bracket);
        let ovector = self.data.offsets();
        let captures = frames.ready().get(..self.ovec_len).unwrap_or_default();
        for (to, from) in ovector.iter().skip(2).zip(captures) {
            to.set(from.whole());
        }
        let count = 2 * (top_bracket + 1).min(ovector.len() / 2);
        if let [first, second, ..] = ovector {
            first.set(start);
            second.set(eptr);
        }
        for slot in ovector.iter().take(count).skip(otop + 2) {
            slot.set(PCRE2_UNSET);
        }
        NATIVE_MATCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// php-pcre: native code trusts the starts of a call, so only those in
    /// the subject fit, and the end of it only alone.
    #[test]
    fn the_starts_of_a_plain_call_are_in_the_subject() {
        let tables = &crate::tables::DEFAULT_TABLES;
        let fits = |subject: &[u8], first: usize, last: usize| {
            let starts = (first, last);
            Call::plain(subject, starts, tables, &mut [], 0, 1, usize::MAX).starts_fit()
        };
        assert!(fits(b"abc", 0, 2) && fits(b"abc", 2, 2) && fits(b"abc", 3, 3) && fits(b"", 0, 0));
        assert!(!fits(b"abc", 0, 3) && !fits(b"abc", 2, 1) && !fits(b"abc", 0, 4));
        assert!(!fits(b"abc", 4, 4) && !fits(b"", 0, 1) && !fits(b"", 1, 0));
        let mut call = Call::plain(b"abc", (0, 2), tables, &mut [], 0, 1, 0);
        call.plain_at_end(1);
        assert!(call.starts_fit() && call.start() == 3);
    }
}
