//! The direct way of a match with native code.
//!
//! A match that asks for nothing special runs the native code without the
//! match block and the state of the engine of the frames. What it takes
//! from the pattern is worked out once, when the pattern gets its native
//! code. Any other match, and one whose buffer of frames must grow, takes
//! the full way of `run_match()` from its beginning, which gives each
//! answer of the original. The direct way gives the same answers as that
//! way does with native code, only sooner.

use super::engine::{Frames, Results, MATCH_MATCH, MATCH_NOMATCH, READY_STEP, START_FRAMES_SIZE};
use super::frame::{unset_captures, HEADER_WORDS};
use super::leads::{may_skip, Advance, Leads};
use super::native::{Attempt, Call, FrameStack, NativeCode, PlainCode, StackNeeds};
use super::{StartSubject, StartUnits, REQ_CU_MAX};
use crate::code_unit::{back_char, skip_continuation, CodeUnit};
use crate::compile::{Compiled, Header, RealCode};
use crate::consts::*;
use crate::context::MatchSettings;
use crate::internal::*;
use crate::match_data::{Outcome, Word, WORD_BYTES};
use crate::memory::Block;
use crate::newline::Newline;
use crate::reader;

mod lean;

/// The options of a match that the direct way knows. Any other option
/// takes the full way.
const OPTIONS: u32 = PCRE2_ANCHORED
    | PCRE2_ENDANCHORED
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_NO_UTF_CHECK;

/// What `Stack::room()` answers when the buffer would grow. The native code
/// passes it back, and the match takes the full way, which grows the
/// buffer and checks the heap limit.
const GROW: i32 = super::native::NATIVE_BAIL;

/// What a match on the direct way takes from its pattern. php-pcre: also
/// what it read from the header of the pattern before, which no pattern
/// changes without giving up its native code. The fields that every match
/// reads come first, in this order, so that a match without a stack looks at
/// two lines of the cache here and at none of the pattern.
#[derive(Debug)]
#[repr(C)]
pub(crate) struct Direct {
    /// The size in bytes of the first buffer of the frames.
    size: usize,
    ovec_len: usize,
    /// The least length of a match.
    least: usize,
    /// php-pcre: `RealCode::id()`.
    id: usize,
    /// php-pcre: a match without options runs by `lean::plain()`, with
    /// this: code without a stack, whose starts one call takes, or which has
    /// one.
    plain: Option<PlainCode>,
    /// php-pcre: the length from which on a subject of a search for all the
    /// starts takes the full way (`Search::at_once()`).
    far: usize,
    /// php-pcre: the options and the limits of the pattern.
    overall_options: u32,
    limit_match: u32,
    limit_depth: u32,
    limit_heap: u32,
    /// The match options that the pattern sets, `(*NOTEMPTY)` and
    /// `(*NOTEMPTY_ATSTART)`.
    set_options: u32,
    /// php-pcre: the length of the longest lookbehind.
    max_lookbehind: u16,
    /// One call of the code may take all the starts, `Search::at_once()`.
    at_once: bool,
    /// The code runs by `Native::quick()` without a stack, in every
    /// buffer.
    stackless: bool,
    /// php-pcre: the pattern has one start.
    anchored: bool,
    /// php-pcre: a match may start at the end of the subject,
    /// `takes_end()`.
    takes_end: bool,
    /// php-pcre: the pattern is in UTF mode, and its starts are those of
    /// characters.
    utf: bool,
    mapped: bool,
    startline: bool,
    required: Option<(u32, u32)>,
    first: Option<(u32, u32)>,
    newline: Newline,
    /// php-pcre: the run of a property that the search skips after a failed
    /// try at its start, as `run_match()` does, with the length of the code
    /// of the pattern. The native code then tries one start at a time.
    leads: Option<(Leads, usize)>,
    /// The characters that a pattern of one branch starts with, each with
    /// its other case when it has one.
    prefix: Box<[[u8; 2]]>,
    frame_words: usize,
    /// What the code needs when it runs by `Native::quick()` with a stack.
    stack: Option<StackNeeds>,
    /// `most_words()` of the first buffer.
    first_most: Option<usize>,
}

impl Direct {
    /// The plan of a pattern whose matches can take the direct way. A
    /// pattern with a start in the first line and one whose start may move
    /// past the LF of a CRLF has none. php-pcre: one whose search skips
    /// runs that the native code does not skips them here too.
    pub(crate) fn of<U: CodeUnit>(
        re: RealCode<'_, U>,
        skips_runs: bool,
        stackless: Option<usize>,
        stack: Option<StackNeeds>,
        plain: Option<PlainCode>,
    ) -> Option<Direct> {
        let newline = Newline::from_convention(u32::from(re.newline_convention))?;
        // php-pcre: a pattern of UTF mode takes this way too.
        let utf = re.overall_options & PCRE2_UTF != 0;
        if U::WIDTH != 8
            || re.overall_options & PCRE2_FIRSTLINE != 0
            || re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE == 0
            || re.flags & PCRE2_HASCRORLF == 0 && newline.may_be_crlf()
        {
            return None;
        }
        let leads = match skips_runs {
            true => Some((Leads::of(re, utf).filter(|_| may_skip(&re))?, re.code.len())),
            false => None,
        };
        let units = StartUnits::of(re, utf, re.overall_options & PCRE2_UCP != 0);
        let ovec_len = 2 * usize::from(re.top_bracket);
        let frame_words = HEADER_WORDS + ovec_len;
        let size = (frame_words * WORD_BYTES * 10).max(START_FRAMES_SIZE);
        // The depth of growth of the first buffer. A larger buffer of an
        // earlier match grows later.
        let grow_depth = grow_depth(size, frame_words);
        const SET: u32 = PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET;
        const NOTEMPTY: u32 = PCRE2_NOTEMPTY | PCRE2_NOTEMPTY_ATSTART;
        let set_options = (re.flags & SET) >> (SET.trailing_zeros() - NOTEMPTY.trailing_zeros());
        let stackless =
            stackless.is_some_and(|most| most < grow_depth) && ovec_len <= lean::CAPTURES;
        let one_call = !units.startline && leads.is_none();
        Some(Direct {
            plain: plain.filter(|_| stackless && one_call && !utf && set_options == 0),
            far: units.required.map_or(usize::MAX, |_| REQ_CU_MAX * 1000),
            anchored: re.overall_options & PCRE2_ANCHORED != 0,
            id: re.id(),
            overall_options: re.overall_options,
            limit_match: re.limit_match,
            limit_depth: re.limit_depth,
            limit_heap: re.limit_heap,
            max_lookbehind: re.max_lookbehind,
            takes_end: re.minlength == 0 && units.first.is_none() && units.start_bits.is_none(),
            set_options,
            least: usize::from(re.minlength),
            at_once: one_call && re.overall_options & PCRE2_ANCHORED == 0,
            stackless,
            stack,
            first_most: stack.and_then(|needs| lean::most_words(needs, ovec_len, grow_depth)),
            prefix: prefix(re, utf),
            first: units.first,
            mapped: units.start_bits.is_some(),
            required: units.required,
            startline: units.startline,
            newline,
            utf,
            leads,
            ovec_len,
            frame_words,
            // As in `run_match()`, before a heap limit cuts it.
            size,
        })
    }
}

impl Direct {
    /// php-pcre: the size in bytes of the first buffer of the frames,
    /// which a block needs for a match that asks for no memory.
    #[inline]
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    /// Whether a match may start at the end of the subject, which a
    /// pattern has to match the empty string for.
    #[inline]
    fn takes_end(&self) -> bool {
        self.takes_end
    }

    /// Whether the subject has the characters of the prefix at `start`.
    #[inline]
    fn starts_at(&self, subject: &[u8], start: usize) -> bool {
        subject.get(start..).is_some_and(|rest| {
            rest.len() >= self.prefix.len()
                && self
                    .prefix
                    .iter()
                    .zip(rest)
                    .all(|(pair, &c)| pair[0] == c || pair[1] == c)
        })
    }
}

/// The characters at the start of a pattern of one branch, up to `MAX_PREFIX`.
/// php-pcre: in UTF mode those below 128, as a character above has more
/// code units in the code.
fn prefix<U: CodeUnit>(re: RealCode<'_, U>, utf: bool) -> Box<[[u8; 2]]> {
    const MAX_PREFIX: usize = 8;
    let code = re.code;
    let mut chars = Vec::new();
    if code.len() <= 1 + U::LINK_SIZE
        || reader::op(code, 0) != OP_BRA
        || reader::op(code, reader::link(code, 1)) != OP_KET
    {
        return chars.into();
    }
    let mut at = 1 + U::LINK_SIZE;
    while chars.len() < MAX_PREFIX && at + 1 < code.len() {
        let Ok(c) = u8::try_from(code[at + 1].to_u32()) else {
            break;
        };
        if utf && c >= 0x80 {
            break;
        }
        match reader::op(code, at) {
            OP_CHAR => chars.push([c, c]),
            OP_CHARI => chars.push([
                c,
                re.tables
                    .get(FCC_OFFSET + usize::from(c))
                    .copied()
                    .unwrap_or(c),
            ]),
            _ => break,
        }
        at += 2;
    }
    chars.into()
}

/// The buffer of the frames, which does not grow on the direct way.
struct Stack<'m, B: Block<Word>> {
    frames: &'m mut B,
    grow_depth: usize,
}

impl<B: Block<Word>> FrameStack for Stack<'_, B> {
    fn words(&mut self) -> &mut [Word] {
        self.frames.ready_mut()
    }

    fn grow_depth(&self) -> usize {
        self.grow_depth
    }

    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32> {
        if depth > 0 && depth >= self.grow_depth {
            return Err(GROW);
        }
        // As in `MatcherFrames::room()`, the size of the buffer has room
        // for the points below the depth of growth.
        let need = top.saturating_add(words);
        self.frames.extend(need.saturating_add(READY_STEP));
        if self.frames.ready().len() < need {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        Ok(())
    }
}

/// A match on the direct way, or nothing for one that takes the full way.
/// Its result is in `data` as after `run_match()`. `streaming` tells that
/// the subject is a part of a stream.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn run<U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &P,
    native: &NativeCode,
    plan: &Direct,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    streaming: bool,
) -> Option<i32> {
    let prepared = Prepared::of(code, native, plan, subject, settings, streaming)?;
    prepared.run(start_offset, options, data)
}

/// php-pcre: what the matches of a search on the direct way take from the
/// pattern, the subject and the settings, which is the same for each of
/// them. `run()` works it out for one match, and a search of several
/// matches once for all of them (`DirectSearch`).
#[derive(Clone, Copy)]
pub(crate) struct Prepared<'p, U: CodeUnit> {
    header: &'p Header,
    tables: &'p [u8; TABLES_LENGTH],
    native: &'p NativeCode,
    plan: &'p Direct,
    subject: &'p [U],
    bytes: &'p [u8],
    match_limit: u32,
    depth_limit: u32,
    /// The lower of the two limits.
    limit: u32,
}

impl<'p, U: CodeUnit> Prepared<'p, U> {
    /// The parts of the matches on the direct way of the pattern with its
    /// native code and its plan in a subject, or nothing when they take the
    /// full way.
    #[inline(always)]
    pub(crate) fn of<P: Compiled<U> + ?Sized>(
        code: &'p P,
        native: &'p NativeCode,
        plan: &'p Direct,
        subject: &'p [U],
        settings: &MatchSettings<'_, U>,
        streaming: bool,
    ) -> Option<Prepared<'p, U>> {
        // php-pcre: the plan has what a match needs of the header. A pattern
        // drops its native code when its header changes.
        debug_assert!(native.fits(&code.real_code()));
        let (header, tables) = code.parts();
        let heap_limit = settings.heap_limit.min(plan.limit_heap) as usize;
        // The native code counts neither the work nor the failures, and the
        // full way keeps such a match on the interpreter.
        if settings.offset_limit != PCRE2_UNSET
            || settings.work_limit != u64::MAX
            || settings.interrupt.is_some()
            || settings.failure_memory.kibibytes != 0
            || streaming
            || plan.size / 1024 > heap_limit
        {
            return None;
        }
        let (match_limit, depth_limit) = (
            settings.match_limit.min(plan.limit_match),
            settings.depth_limit.min(plan.limit_depth),
        );
        Some(Prepared {
            header,
            tables,
            native,
            plan,
            subject,
            bytes: U::as_bytes(subject)?,
            match_limit,
            depth_limit,
            limit: match_limit.min(depth_limit),
        })
    }

    /// The size in bytes of the first buffer of the frames.
    #[inline]
    pub(crate) fn size(&self) -> usize {
        self.plan.size
    }

    /// php-pcre: `run()` for the most common match, one whose code has no
    /// stack and whose options only say where it starts, or `None` for
    /// another one. The block has a buffer of `size()` and no copy of a
    /// subject.
    #[inline(always)]
    pub(crate) fn run_plain<D: Frames + Results<U>>(
        &self,
        start_offset: usize,
        options: u32,
        data: &mut D,
    ) -> Option<Option<i32>> {
        const KNOWN: u32 = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART | PCRE2_NO_UTF_CHECK;
        let (plan, end) = (self.plan, self.bytes.len());
        let code = plan.plain.as_ref()?;
        if options & !KNOWN != 0 || start_offset > end {
            return None;
        }
        let single = plan.anchored || options & PCRE2_ANCHORED != 0;
        // As in `Search::at_once()`.
        if !single && (options & PCRE2_NOTEMPTY_ATSTART != 0 || end - start_offset >= plan.far) {
            return None;
        }
        Some(lean::plain(self, code, start_offset, options, single, data))
    }

    /// A match at `start_offset` with `options`, or nothing for one that
    /// takes the full way. Its result is in `data` as after `run_match()`.
    #[inline(always)]
    pub(crate) fn run<D: Frames + Results<U>>(
        &self,
        start_offset: usize,
        options: u32,
        data: &mut D,
    ) -> Option<i32> {
        let (plan, end) = (self.plan, self.bytes.len());
        if options & !OPTIONS != 0 || start_offset > end {
            return None;
        }
        // php-pcre: a subject of UTF mode is checked as at the start of
        // `run_match()`.
        if plan.utf
            && options & PCRE2_NO_UTF_CHECK == 0
            && !utf_ready(self.subject, start_offset, plan.max_lookbehind)
        {
            return None;
        }
        if data.size() < plan.size && !data.renew(plan.size) {
            return None;
        }
        let search = Search {
            p: self,
            start_offset,
            original_options: options,
            options: options | plan.set_options,
        };
        // Code that needs no stack takes all that it reads in one structure,
        // and the buffer of the frames stays as it is.
        if plan.stackless {
            return lean::run(&search, data);
        }
        if let Some(needs) = plan.stack.filter(|_| search.at_once()) {
            return lean::run_with_stack(search, needs, data);
        }

        data.release_subject();
        data.set_startchar(0);
        let size = data.size();
        let mut frames = data.take()?;
        if let Some(captures) = frames
            .extend(READY_STEP.max(plan.frame_words))
            .get_mut(..plan.ovec_len)
        {
            unset_captures(captures);
        }
        let mut stack = Stack {
            frames: &mut frames,
            grow_depth: grow_depth(size, plan.frame_words),
        };
        let mut attempt = Attempt {
            subject: self.bytes,
            true_end: end,
            start: start_offset,
            last_start: start_offset,
            start_offset,
            moptions: search.options,
            poptions: plan.overall_options,
            tables: self.tables,
            nltype: plan.newline.nltype,
            nllen: plan.newline.nllen,
            nl: plan.newline.nl,
            match_limit: self.match_limit,
            depth_limit: self.depth_limit,
            calls: 0,
            last_used: start_offset,
            start_used: start_offset,
            end: start_offset,
            otop: 0,
            base: plan.ovec_len,
            frames: &mut stack,
        };
        let native = self.native;
        let (rc, start) = search.starts().run(start_offset, |first, last| {
            attempt.start = first;
            attempt.last_start = last;
            attempt.calls = 0;
            attempt.last_used = first;
            attempt.start_used = first;
            (native.attempt(&mut attempt), attempt.start)
        });
        let (eptr, otop) = (attempt.end, attempt.otop);
        let used = (attempt.start_used, attempt.last_used.max(eptr));
        if rc == GROW {
            data.put(frames, size);
            return None;
        }
        let captures = frames.ready().get(..plan.ovec_len).unwrap_or_default();
        let outcome = search.finish(data, rc, start, (eptr, otop, used), captures);
        data.put(frames, size);
        data.set(&outcome);
        Some(outcome.rc)
    }
}

/// php-pcre: whether a match of a pattern of UTF mode that checks its
/// subject may take the direct way: its offset is at the start of a
/// character and the subject is valid UTF from the longest lookbehind
/// before it on, as `run_match()` checks it. Any other match takes the
/// full way, which gives its error. PHP checks only the first match of a
/// call, so the check keeps no answer for the next match, as the original
/// keeps none.
#[cold]
#[inline(never)]
fn utf_ready<U: CodeUnit>(subject: &[U], start_offset: usize, max_lookbehind: u16) -> bool {
    if subject
        .get(start_offset)
        .is_some_and(|&cu| U::not_first_cu(cu))
    {
        return false;
    }
    let mut from = start_offset;
    for _ in 0..max_lookbehind {
        if from == 0 {
            break;
        }
        from = back_char(subject, from - 1);
    }
    U::valid_utf(&subject[from..]).is_ok()
}

/// The depth of frames at which the interpreter makes a buffer of `size`
/// bytes larger.
fn grow_depth(size: usize, frame_words: usize) -> usize {
    size.div_ceil(frame_words * WORD_BYTES).saturating_sub(1)
}

/// A match on the direct way with what it takes from its pattern, its
/// subject and its settings. A function that is not inlined takes it by
/// value, so that a short match does not write it to memory. php-pcre:
/// what is the same for the matches of a search is in `Prepared`, which
/// it reads through.
#[derive(Clone, Copy)]
struct Search<'a, 'p, U: CodeUnit> {
    p: &'a Prepared<'p, U>,
    start_offset: usize,
    /// The options that the caller gave.
    original_options: u32,
    /// Those and the options that the pattern sets.
    options: u32,
}

impl<'p, U: CodeUnit> std::ops::Deref for Search<'_, 'p, U> {
    type Target = Prepared<'p, U>;

    #[inline(always)]
    fn deref(&self) -> &Prepared<'p, U> {
        self.p
    }
}

impl<'p, U: CodeUnit> Search<'_, 'p, U> {
    /// Whether one call of the native code may take all the starts, those
    /// that `StartUnits::skip()` would pass with them.
    #[inline(always)]
    fn at_once(&self) -> bool {
        const EACH_START: u32 = PCRE2_ANCHORED | PCRE2_NOTEMPTY_ATSTART;
        self.plan.at_once
            && self.options & EACH_START == 0
            // `StartUnits::may_match()` looks for no code unit in such a
            // subject, and then the limits meet other tries.
            && (self.plan.required.is_none()
                || self.bytes.len() - self.start_offset < REQ_CU_MAX * 1000)
    }

    /// The last start before the end of the subject with the room for a
    /// match, or the one at the end when no other is left.
    #[inline(always)]
    fn last_start(&self) -> Option<usize> {
        let (end, least) = (self.bytes.len(), self.plan.least.max(1));
        if end - self.start_offset >= least {
            Some(end - least)
        } else {
            self.plan.takes_end().then_some(self.start_offset)
        }
    }

    /// Sets the starts of the next tries of the native code.
    #[inline(always)]
    fn begin(&self, call: &mut Call<'_>, start: usize, last: usize) {
        let options = (self.options, self.plan.overall_options);
        call.begin(start, last, options, self.limit);
    }

    /// The loop of the starts.
    fn starts(&self) -> Starts<'_, U> {
        let (header, plan) = (self.header, self.plan);
        Starts {
            units: StartUnits {
                first: plan.first,
                start_bits: plan.mapped.then_some(&header.start_bitmap),
                required: plan.required,
                startline: plan.startline,
            },
            at: StartSubject {
                re: header,
                subject: self.subject,
                end_subject: self.bytes.len(),
                utf: plan.utf,
                partial: 0,
                newline: plan.newline,
            },
            plan,
            bytes: self.bytes,
            start_offset: self.start_offset,
            options: self.options,
            anchored: (plan.overall_options | self.options) & PCRE2_ANCHORED != 0,
            look: !plan.prefix.is_empty() && self.limit > 1,
        }
    }

    /// The result of the match, as at the end of `run_match()`, with the
    /// end of the match, the words of its captures that are set and the
    /// positions that it looked at in `ends`.
    #[inline(always)]
    fn finish<D: Results<U>>(
        &self,
        data: &mut D,
        rc: i32,
        start: usize,
        (eptr, otop, used): (usize, usize, (usize, usize)),
        captures: &[Word],
    ) -> Outcome<'p, U> {
        let count = self.plan.ovec_len;
        let mut outcome = Outcome {
            rc,
            code_id: self.plan.id,
            mark: None,
            options: self.original_options,
            subject: self.subject,
            start_offset: self.start_offset,
            startchar: 0,
            used: None,
            dfa: false,
        };
        if rc == MATCH_NOMATCH {
            outcome.rc = PCRE2_ERROR_NOMATCH;
        } else if rc == MATCH_MATCH {
            if eptr < start || eptr > self.bytes.len() || otop > count {
                outcome.rc = PCRE2_ERROR_INTERNAL;
                return outcome;
            }
            // `run_native()` and the end of `run_match()`.
            let [first, second, pairs @ ..] = data.offsets() else {
                outcome.rc = PCRE2_ERROR_INTERNAL;
                return outcome;
            };
            first.set(start);
            second.set(eptr);
            outcome.rc = match otop <= pairs.len() {
                true => (otop / 2 + 1) as i32,
                false => 0,
            };
            for (k, (to, from)) in pairs.iter().zip(captures).enumerate() {
                to.set(if k < otop { from.whole() } else { PCRE2_UNSET });
            }
            outcome.startchar = start;
            outcome.used = Some(used);
        }
        outcome
    }
}

/// The loop of the starts of `run_match()`, for a match that the
/// conditions of `run()` leave plain.
struct Starts<'s, U: CodeUnit> {
    units: StartUnits<'s>,
    at: StartSubject<'s, U>,
    plan: &'s Direct,
    bytes: &'s [u8],
    start_offset: usize,
    options: u32,
    anchored: bool,
    look: bool,
}

impl<U: CodeUnit> Starts<'_, U> {
    /// Calls `tries` with each start from `from` on that the optimizations
    /// of the start leave and the last start that it may try by itself.
    /// `tries` gives its result and the last start that it is done with.
    /// Gives the result and the start of the last try.
    #[inline(always)]
    fn run(&self, from: usize, tries: impl FnMut(usize, usize) -> (i32, usize)) -> (i32, usize) {
        // php-pcre: a pattern of UTF mode, or one that skips runs, moves
        // on in a loop of its own, so that the others pay nothing for it.
        if !self.plan.utf && self.plan.leads.is_none() {
            return self.run_by(from, tries, Units);
        }
        self.run_other(from, tries)
    }

    /// `run()` for a pattern of UTF mode or one that skips runs.
    #[inline(never)]
    fn run_other(
        &self,
        from: usize,
        tries: impl FnMut(usize, usize) -> (i32, usize),
    ) -> (i32, usize) {
        match self.plan.leads {
            Some((leads, len)) => {
                let step = Runs {
                    advance: Advance::direct(leads, len),
                    utf: self.plan.utf,
                };
                self.run_by(from, tries, step)
            }
            None => self.run_by(from, tries, Chars),
        }
    }

    /// The loop of `run()`, which moves on from a start by `step`.
    #[inline(always)]
    fn run_by(
        &self,
        from: usize,
        mut tries: impl FnMut(usize, usize) -> (i32, usize),
        mut step: impl Step,
    ) -> (i32, usize) {
        let (units, at) = (&self.units, &self.at);
        let (start_offset, anchored) = (self.start_offset, self.anchored);
        let end = self.bytes.len();
        let mut req_cu_ptr = None;
        let mut start = from;
        let rc = loop {
            match units.skip(at, start, start_offset, anchored, end, &mut req_cu_ptr) {
                Some(next) => start = next,
                None => break MATCH_NOMATCH,
            }
            // A start where the characters of the pattern are not is left
            // without a call of the native code, as `fails_at_once()` does.
            // The original fails there in its first frame, under any limit
            // of two or more. Such a start needs no other look, once the
            // code unit that a match must have was found.
            let fits = !self.look || self.plan.starts_at(self.bytes, start);
            if !fits && !anchored && (units.required.is_none() || req_cu_ptr.is_some()) {
                start = step.next(self.bytes, start);
                if start > end {
                    break MATCH_NOMATCH;
                }
                continue;
            }
            if !units.may_match(at, start, anchored, &mut req_cu_ptr) {
                break MATCH_NOMATCH;
            }
            let single = anchored
                || step.single()
                || self.options & PCRE2_NOTEMPTY_ATSTART != 0 && start == start_offset;
            let last = if single {
                start
            } else {
                units.same_until(at, start, req_cu_ptr)
            };
            if fits {
                // A failed try may rule out the starts after the last one
                // that it may try, up to the end of a run it passed.
                let (rc, done) = tries(start, last);
                if done < start || done > end {
                    break PCRE2_ERROR_INTERNAL;
                }
                start = done;
                if rc != MATCH_NOMATCH {
                    break rc;
                }
            }
            start = step.after_try(self.bytes, start);
            if anchored || start > end {
                break MATCH_NOMATCH;
            }
        };
        (rc, start)
    }
}

/// php-pcre: how the loop of the starts moves on.
trait Step {
    /// Each start is a try of its own, which the native code does not
    /// take further.
    #[inline(always)]
    fn single(&self) -> bool {
        false
    }

    /// The start after `start` in `subject`.
    fn next(&self, subject: &[u8], start: usize) -> usize;

    /// The start after a failed try at `start`.
    #[inline(always)]
    fn after_try(&mut self, subject: &[u8], start: usize) -> usize {
        self.next(subject, start)
    }
}

/// The starts of a pattern that is not in UTF mode: each code unit.
struct Units;

impl Step for Units {
    #[inline(always)]
    fn next(&self, _subject: &[u8], start: usize) -> usize {
        start + 1
    }
}

/// The starts of a pattern of UTF mode: each character, as `run_match()`
/// goes on.
struct Chars;

impl Step for Chars {
    #[inline(always)]
    fn next(&self, subject: &[u8], start: usize) -> usize {
        skip_continuation(subject, start + 1, subject.len())
    }
}

/// The starts of a pattern whose search skips the run of a property at
/// its start after a failed try, as `run_match()` does, one try at each.
struct Runs {
    advance: Advance,
    utf: bool,
}

impl Step for Runs {
    #[inline(always)]
    fn single(&self) -> bool {
        true
    }

    #[inline(always)]
    fn next(&self, subject: &[u8], start: usize) -> usize {
        match self.utf {
            true => Chars.next(subject, start),
            false => start + 1,
        }
    }

    #[inline(always)]
    fn after_try(&mut self, subject: &[u8], start: usize) -> usize {
        let next = self.advance.next_start_in(subject, start, self.utf);
        match self.utf {
            true => skip_continuation(subject, next, subject.len()),
            false => next,
        }
    }
}
