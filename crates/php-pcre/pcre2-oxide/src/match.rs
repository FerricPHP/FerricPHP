//! The match of a compiled pattern against a subject, `pcre2_match()` of
//! pcre2_match.c. This part checks the arguments and tries the start
//! positions one after another. `engine` runs the pattern at one of them.

mod assert;
pub(crate) mod callout;
mod direct;
pub(crate) mod engine;
pub(crate) mod failures;
mod frame;
mod groups;
mod hot;
mod leads;
pub(crate) mod native;
use self::native::NativeCode;
pub(crate) mod program;
pub(crate) mod property;
mod recurse;
mod reference;
mod repeat_char;
mod repeat_class;
mod repeat_prop;
mod repeat_type;
mod single;
mod verb;
pub(crate) mod work;

use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, skip_continuation};
use crate::compile::{Compiled, Header, RealCode};
use crate::consts::*;
use crate::context::{MatchContext, MatchSettings};
use crate::find::{find_in_map, find_unit, in_map};
use crate::internal::*;
use crate::match_data::{MatchData, Outcome, WORD_BYTES};
use crate::memory::{Block, Memory};
use crate::newline::{Newline, NLTYPE_ANY, NLTYPE_ANYCRLF, NLTYPE_FIXED};
use crate::utf::UtfError;
use engine::*;
use failures::Failures;
use frame::unset_captures;
use hot::{first_look, FirstLook};
use leads::Advance;
use program::FirstUnits;
use work::{Tally, Work};

/// The options that a match accepts, `PUBLIC_MATCH_OPTIONS`.
pub const PUBLIC_MATCH_OPTIONS: u32 = PCRE2_ANCHORED
    | PCRE2_ENDANCHORED
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_NO_UTF_CHECK
    | PCRE2_PARTIAL_HARD
    | PCRE2_PARTIAL_SOFT
    | PCRE2_NO_JIT
    | PCRE2_COPY_MATCHED_SUBJECT
    | PCRE2_DISABLE_RECURSELOOP_CHECK;

/// Matches a compiled pattern against a subject from a start offset,
/// `pcre2_match()`. Returns the number of pairs set in the vector of
/// offsets of `match_data`, 0 when they do not all fit, or a negative
/// error code such as `PCRE2_ERROR_NOMATCH`.
pub fn match_pattern<U: CodeUnit, P: Compiled<U> + ?Sized, M: Memory>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: &mut MatchData<U, M>,
    mcontext: Option<&MatchContext<U>>,
) -> i32 {
    let settings = mcontext.map_or_else(MatchSettings::default, MatchContext::settings);
    match_in(code, subject, start_offset, options, &settings, match_data)
}

/// `match_pattern()` on a block of results of the caller, which gives the
/// match the buffer of its frames and takes the results. The requests for
/// the buffer and for a copy of the subject are those of the original.
pub fn match_in<U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
) -> i32 {
    let scan = &mut GlobalSearch::default();
    match_with(
        code,
        None,
        subject,
        start_offset,
        options,
        settings,
        data,
        scan,
    )
}

/// php-pcre: the direct way of `match_in()` alone, for a pattern with
/// native code and a block whose buffer of frames is large enough for it.
/// Such a match asks for no memory and gives none back, so php-pcre runs
/// it outside the scope that keeps the blocks of PCRE2 out of
/// `memory_get_usage()`, which costs a short match more than its own code.
/// `None` for any other match, or one that the direct way gives back,
/// which `match_in()` then makes from the start as it would have. Not part
/// of the API and outside semver.
#[doc(hidden)]
#[inline]
pub fn match_direct_in<U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
) -> Option<i32> {
    let native = code.native()?;
    let plan = native.direct()?;
    // A larger buffer, or the release of a copy of an earlier subject,
    // takes the memory functions.
    if data.size() < plan.size() || data.keeps_copy() {
        return None;
    }
    // With native code the pattern is not warming, so `match_with()` has
    // nothing to count after it.
    direct::run(
        code,
        native,
        plan,
        subject,
        start_offset,
        options,
        settings,
        data,
        false,
    )
}

/// php-pcre: the matches of a search of PHP on the direct way, each of
/// them `match_direct_in()` at its offset with what is the same for all of
/// them worked out once, when the search begins. Not part of the API and
/// outside semver.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct DirectSearch<'p, U: CodeUnit = u8>(direct::Prepared<'p, U>);

impl<'p, U: CodeUnit> DirectSearch<'p, U> {
    /// The search of a pattern with native code in a subject, or `None`
    /// when its matches take the full way.
    #[inline]
    pub fn new<P: Compiled<U> + ?Sized>(
        code: &'p P,
        subject: &'p [U],
        settings: &MatchSettings<'_, U>,
    ) -> Option<DirectSearch<'p, U>> {
        let native = code.native()?;
        let plan = native.direct()?;
        direct::Prepared::of(code, native, plan, subject, settings, false).map(DirectSearch)
    }

    /// `match_direct_in()` at `start_offset` with `options`, in the subject
    /// and with the settings of the search.
    #[inline(never)]
    pub fn run<D: Frames + Results<U>>(
        &self,
        start_offset: usize,
        options: u32,
        data: &mut D,
    ) -> Option<i32> {
        // A larger buffer, or the release of a copy of an earlier subject,
        // takes the memory functions.
        if data.size() < self.0.size() || data.keeps_copy() {
            return None;
        }
        match self.0.run_plain(start_offset, options, data) {
            Some(rc) => rc,
            None => self.run_other(start_offset, options, data),
        }
    }

    /// php-pcre: `run()` for the matches that are not plain, in a frame of
    /// its own.
    #[inline(never)]
    fn run_other<D: Frames + Results<U>>(
        &self,
        start_offset: usize,
        options: u32,
        data: &mut D,
    ) -> Option<i32> {
        self.0.run(start_offset, options, data)
    }
}

/// `match_in()` with what a check of the subject found before, for the
/// matches of a global search. Each one updates `scan`.
pub(crate) fn match_scan<U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    scan: &mut GlobalSearch,
) -> i32 {
    match_with(
        code,
        None,
        subject,
        start_offset,
        options,
        settings,
        data,
        scan,
    )
}

/// `match_scan()` for the pattern of prepared parts. A substitution
/// matches again and again with them.
#[inline(always)]
pub(crate) fn match_prepared<U: CodeUnit, D: Frames + Results<U>>(
    prepared: &Prepared<'_, U>,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    scan: &mut GlobalSearch,
) -> i32 {
    match_with(
        prepared.re,
        Some(prepared),
        subject,
        start_offset,
        options,
        settings,
        data,
        scan,
    )
}

/// A match with or without prepared parts, which leaves the code of an
/// error in the block of results.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn match_with<'a, U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &'a P,
    prepared: Option<&Prepared<'a, U>>,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    scan: &mut GlobalSearch,
) -> i32 {
    let rc = match run_match(
        code,
        prepared,
        subject,
        start_offset,
        options,
        settings,
        data,
        scan,
    ) {
        Ok(rc) => rc,
        Err(rc) => {
            data.set_rc(rc);
            rc
        }
    };
    if code.warming() {
        // A match looked at the text up to its end, a failed search at
        // all of it. php-pcre: and the call counts for `CALL_TEXT` more.
        let end = match rc > 0 {
            true => data.ovector().get(1).copied().unwrap_or(start_offset),
            false => subject.len(),
        };
        code.warm(
            end.saturating_sub(start_offset)
                .saturating_add(native::CALL_TEXT),
        );
    }
    rc
}

/// What the matches of a global search keep for the ones after them. Not
/// part of the API and outside semver.
///
/// One part is what a check of a UTF subject found from an offset to its
/// end. A global search keeps it over the subject that it borrows, so that
/// a match with `PCRE2_MATCH_INVALID_UTF`, which is always checked, does
/// not check the rest of the subject again. The original does at each call
/// of `pcre2_match()`, and the time of a global search grows with the
/// square of the subject.
///
/// The other part is the work of the matches, so that a substitution has
/// one budget for all of its matches.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GlobalSearch {
    /// The address and the length of the subject of the last check, and
    /// the offset where it started.
    from: Option<(usize, usize, usize)>,
    /// The first bad character from that offset, by its offset in the
    /// subject.
    error: Option<UtfError>,
    /// The work so far.
    pub(crate) tally: Tally,
    /// The subject is the part of a stream that came so far. Then
    /// `PCRE2_PARTIAL_HARD` gives `PCRE2_ERROR_PARTIAL` wherever the text
    /// after the end could change the result.
    pub(crate) stream: Option<StreamPart>,
    /// A search of a part of a stream had no match for the reason that no
    /// later start can have one either, whatever the rest of the stream is.
    pub(crate) over: bool,
    /// A search had no match and the subject ended with invalid UTF.
    pub(crate) bad_end: bool,
}

/// The place of a search in the part of a stream that is its subject.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StreamPart {
    /// Where the search began, which is before the start offset after a
    /// search of a shorter part. It is zero for a place before the subject.
    pub origin: usize,
    /// The search came to the start offset through a valid character.
    /// Invalid UTF there ends the text of that character, which can match at
    /// its end.
    pub goes_on: bool,
    /// The first character that a lookbehind may look at.
    pub check_from: usize,
}

impl GlobalSearch {
    /// `valid_utf()` of the subject from `at`, with the offset of a bad
    /// character in the whole subject. A check from a character between
    /// the start of the last one and its first bad character finds that
    /// character again, so its answer serves.
    fn check<U: CodeUnit>(&mut self, subject: &[U], at: usize) -> Result<(), UtfError> {
        let key = (subject.as_ptr().addr(), subject.len());
        if let Some((addr, length, from)) = self.from {
            let starts = at == from || subject.get(at).is_none_or(|&cu| !U::not_first_cu(cu));
            let before = self.error.is_none_or(|error| at < error.offset);
            if (addr, length) == key && from <= at && starts && before {
                return self.error.map_or(Ok(()), Err);
            }
        }
        let result = U::valid_utf(&subject[at..]).map_err(|error| UtfError {
            offset: at + error.offset,
            ..error
        });
        let end = result.map_or_else(|error| error.offset + 1, |()| subject.len());
        self.tally.passed(end - at);
        self.from = Some((key.0, key.1, at));
        self.error = result.err();
        result
    }
}

/// The parts that a match takes from its pattern alone, which
/// `pcre2_match()` works out at its start, ready for many matches of the
/// pattern. A match with other options, with another match context, at
/// another start or of another subject takes the same. Whatever a match
/// checks or asks for at its start is left to each match: the errors of
/// its options and offsets, the check of its subject, its limits and the
/// buffer of its frames.
///
/// A match without prepared parts works each one out where the original
/// does. A match with them takes each one at that place, so that an error
/// of a part comes after the errors that the original finds before it.
pub(crate) struct Prepared<'a, U: CodeUnit = u8> {
    re: &'a RealCode<'a, U>,
    /// The parts that come from the pattern alone.
    plan: Plan,
    /// The native code of the pattern, which `re` alone does not have.
    native: Option<&'a NativeCode>,
}

impl<'a, U: CodeUnit> Prepared<'a, U> {
    /// The parts for a pattern.
    pub(crate) fn new(re: &'a RealCode<'a, U>) -> Self {
        Prepared {
            re,
            plan: Plan::of(*re),
            native: None,
        }
    }

    /// The parts for a pattern with its native code.
    pub(crate) fn with_native(re: &'a RealCode<'a, U>, native: Option<&'a NativeCode>) -> Self {
        Prepared {
            native,
            ..Prepared::new(re)
        }
    }
}

/// What a match works out from its pattern alone at the start of
/// `pcre2_match()`: the form of the newline, the look of a try before its
/// first frame and what the optimizations of the start know. php-pcre: a
/// compiled pattern works it out at its first match and keeps it
/// ([`Compiled::plan`]); the original works it out at each match. Not part
/// of the API and outside semver.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The form of the newline, or nothing for a pattern with a newline
    /// convention that is not one, which is an error of the match,
    /// `pcre2_match()`.
    newline: Option<Newline>,
    /// The look that a try can have before its first frame is made.
    first_look: FirstLook,
    /// The pattern has one branch, which the first frame of a try can run
    /// itself.
    one_branch: bool,
    /// The parts of [`StartUnits`], with whether it takes the map of the
    /// first code units, which stays in the pattern.
    first: Option<(u32, u32)>,
    mapped: bool,
    required: Option<(u32, u32)>,
    startline: bool,
}

impl Plan {
    /// The plan of a pattern.
    pub(crate) fn of<U: CodeUnit>(re: RealCode<'_, U>) -> Plan {
        let utf = re.overall_options & PCRE2_UTF != 0;
        let ucp = re.overall_options & PCRE2_UCP != 0;
        let (first_look, one_branch) = first_look(re.code);
        let units = StartUnits::of(re, utf, ucp);
        Plan {
            newline: Newline::from_convention(u32::from(re.newline_convention)),
            first_look,
            one_branch,
            first: units.first,
            mapped: units.start_bits.is_some(),
            required: units.required,
            startline: units.startline,
        }
    }

    /// The [`StartUnits`] of the plan, with the map of `header`, the
    /// header of its pattern.
    #[inline(always)]
    fn units<'a>(&self, header: &'a Header) -> StartUnits<'a> {
        StartUnits {
            first: self.first,
            start_bits: self.mapped.then_some(&header.start_bitmap),
            required: self.required,
            startline: self.startline,
        }
    }
}

/// The body of `pcre2_match()`. An error that ends the call before the
/// match comes back as `Err`, and the block of results gets nothing but
/// the code. A match that ran writes its result to the block.
///
/// It is part of its callers, so that a match without prepared parts has
/// none of the code that takes them. The release profile of the workspace
/// does this without the attribute, but a build with the default profile
/// of cargo keeps the `None` at run time and a short match pays about 20
/// instructions more.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn run_match<'a, U: CodeUnit, P: Compiled<U> + ?Sized, D: Frames + Results<U>>(
    code: &'a P,
    prepared: Option<&Prepared<'a, U>>,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    scan: &mut GlobalSearch,
) -> Result<i32, i32> {
    // A plain match with native code takes the direct way, and goes on
    // here when that way gives it back.
    let native = code.native().or(prepared.and_then(|p| p.native));
    if let Some(native) = native {
        if let Some(plan) = native.direct() {
            let way = direct::run(
                code,
                native,
                plan,
                subject,
                start_offset,
                options,
                settings,
                data,
                scan.stream.is_some(),
            );
            if let Some(rc) = way {
                return Ok(rc);
            }
        }
    }
    let re = code.real_code();
    let original_options = options;
    let mut options = options;
    if options & !PUBLIC_MATCH_OPTIONS != 0 {
        return Err(PCRE2_ERROR_BADOPTION);
    }
    let length = subject.len();
    if start_offset > length {
        return Err(PCRE2_ERROR_BADOFFSET);
    }
    // pcre2_match.c rejects an offset limit beyond the subject before it
    // looks at the pattern.
    if settings.offset_limit != PCRE2_UNSET && settings.offset_limit > length {
        return Err(PCRE2_ERROR_BADOFFSETLIMITVALUE);
    }

    // (*NOTEMPTY) and (*NOTEMPTY_ATSTART) in the pattern set the match
    // options of the same names.
    const SET: u32 = PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET;
    const NOTEMPTY: u32 = PCRE2_NOTEMPTY | PCRE2_NOTEMPTY_ATSTART;
    options |= (re.flags & SET) >> (SET.trailing_zeros() - NOTEMPTY.trailing_zeros());

    let utf = re.overall_options & PCRE2_UTF != 0;
    let allow_invalid = re.overall_options & PCRE2_MATCH_INVALID_UTF != 0;
    let ucp = re.overall_options & PCRE2_UCP != 0;

    let stream = scan.stream;
    let partial = if options & PCRE2_PARTIAL_HARD != 0 {
        // The value for a stream ends a match at more places than a hard
        // partial match of the original.
        if stream.is_some() {
            PARTIAL_STREAM
        } else {
            2
        }
    } else if options & PCRE2_PARTIAL_SOFT != 0 {
        1
    } else {
        0
    };
    if partial != 0
        && partial != PARTIAL_STREAM
        && (re.overall_options | options) & PCRE2_ENDANCHORED != 0
    {
        return Err(PCRE2_ERROR_BADOPTION);
    }

    if settings.offset_limit != PCRE2_UNSET && re.overall_options & PCRE2_USE_OFFSET_LIMIT == 0 {
        return Err(PCRE2_ERROR_BADOFFSETLIMIT);
    }

    // The copy of the subject of an earlier match goes back. The offset
    // of a bad UTF character starts as zero, in case the first code unit
    // is one.
    data.release_subject();
    let mut startchar = 0;
    data.set_startchar(0);

    let mut start_match = start_offset;
    let true_end_subject = length;
    let mut end_subject = length;
    let mut fragment_options = 0;

    // A UTF subject is checked from the start offset, less the longest
    // lookbehind, to its end. A lookbehind cannot go back further than the
    // check. With PCRE2_MATCH_INVALID_UTF the check is always made, and the
    // first fragment of valid UTF ends at the first invalid code unit.
    let mut check_subject = 0;
    if utf && (options & PCRE2_NO_UTF_CHECK == 0 || allow_invalid) {
        let mut skipped_bad_start = false;
        if allow_invalid && stream.is_some_and(|part| part.goes_on) {
            // The check below finds a bad code unit at the start.
        } else if allow_invalid {
            let next = skip_continuation(subject, start_match, end_subject);
            if partial == PARTIAL_STREAM && next == end_subject {
                // The search starts after such code units, and more may come.
                scan.over = false;
                scan.bad_end = false;
                return Ok(PCRE2_ERROR_NOMATCH);
            }
            skipped_bad_start = next != start_match;
            start_match = next;
        } else if stream.is_none()
            && start_match < end_subject
            && U::not_first_cu(subject[start_match])
        {
            if start_offset > 0 {
                return Err(PCRE2_ERROR_BADUTFOFFSET);
            }
            // An isolated continuation byte, or a low surrogate in 16 bits.
            return Err(if U::WIDTH == 8 {
                PCRE2_ERROR_UTF8_ERR20
            } else {
                PCRE2_ERROR_UTF16_ERR3
            });
        }
        check_subject = start_match;
        if let Some(part) = stream {
            check_subject = part.check_from.min(start_match);
        } else if !skipped_bad_start {
            for _ in 0..re.max_lookbehind {
                if check_subject == 0 {
                    break;
                }
                check_subject = back_char(subject, check_subject - 1);
            }
        }
        while let Err(error) = scan.check(subject, check_subject) {
            startchar = error.offset;
            data.set_startchar(startchar);
            if !allow_invalid {
                return Err(error.code);
            }
            end_subject = startchar;
            if end_subject >= start_match {
                fragment_options = PCRE2_NOTEOL;
                break;
            }
            // The invalid code unit is in the part before the start that a
            // lookbehind may look at. The check starts again after it.
            check_subject = skip_continuation(subject, end_subject + 1, start_match);
            end_subject = true_end_subject;
        }
    }

    // A search that goes on in a longer part of a stream keeps its place of
    // `\G`, and its first start is not the first one of the search.
    let origin = stream.map_or(start_offset, |part| part.origin);

    let anchored = (re.overall_options | options) & PCRE2_ANCHORED != 0;
    let firstline = !anchored && re.overall_options & PCRE2_FIRSTLINE != 0;
    let bumpalong_limit = match settings.offset_limit {
        PCRE2_UNSET => true_end_subject,
        limit => limit,
    };

    // php-pcre: the parts of the pattern alone come from its plan, here,
    // where the original works out the first of them.
    let plan = match prepared {
        Some(prepared) => prepared.plan,
        None => code.plan(),
    };
    let Some(newline) = plan.newline else {
        return Err(PCRE2_ERROR_INTERNAL);
    };

    // A frame has its fields and a vector of offsets, and the buffer of
    // the frames has room for ten of them at least. With a heap limit
    // below that, the buffer is as large as the limit lets it be.
    let ovec_len = 2 * usize::from(re.top_bracket);
    let frame_words = HEADER_WORDS + ovec_len;
    let frame_size = frame_words * WORD_BYTES;
    let heap_limit = settings.heap_limit.min(re.limit_heap);
    let match_limit = settings.match_limit.min(re.limit_match);
    let match_limit_depth = settings.depth_limit.min(re.limit_depth);
    let mut heapframes_size = (frame_size * 10).max(START_FRAMES_SIZE);
    let max_size = (heap_limit as usize).saturating_mul(1024);
    if heapframes_size / 1024 > heap_limit as usize {
        if max_size < frame_size {
            return Err(PCRE2_ERROR_HEAPLIMIT);
        }
        heapframes_size = max_size;
    }

    // A buffer of the block that is large enough is used again. Any other
    // goes back, and the block asks for a new one.
    if data.size() < heapframes_size && !data.renew(heapframes_size) {
        return Err(PCRE2_ERROR_NOMEMORY);
    }
    let heapframes_size = data.size();
    let Some(mut frames) = data.take() else {
        return Err(PCRE2_ERROR_INTERNAL);
    };

    let (first_look, one_branch) = (plan.first_look, plan.one_branch);
    // Native code runs each try where it covers the pattern and the
    // match. It keeps the captures at the start of the buffer. It counts
    // neither the budget of work nor the failures, and never calls the
    // function that stops a match, so such a match stays on the
    // interpreter. So does a match that the code of the second scheme
    // turned back on the direct way.
    let plain = settings.work_limit == u64::MAX
        && settings.interrupt.is_none()
        && settings.failure_memory.kibibytes == 0;
    let native = match code.native().or(prepared.and_then(|p| p.native)) {
        Some(native)
            if plain
                && partial == 0
                && options & native::NOT_NATIVE == 0
                && !native.short_only()
                && native.fits(&re) =>
        {
            Some(native)
        }
        _ => None,
    };

    // The captures of the first frame are unset, which the frames after
    // it start with. A first frame that runs the one branch of the pattern
    // has them unset at the start of each try.
    match frames
        .extend(READY_STEP.max(frame_words))
        .get_mut(..frame_words)
    {
        Some(first) if native.is_some() => unset_captures(&mut first[..ovec_len]),
        Some(_) if one_branch => {}
        Some(first) => unset_captures(&mut first[HEADER_WORDS..]),
        None => {
            data.put(frames, heapframes_size);
            return Err(PCRE2_ERROR_INTERNAL);
        }
    }

    let mut work = Work::new(
        settings,
        &scan.tally,
        start_offset,
        frame_words,
        re.code.len(),
    );
    let mut failures = None;
    let mut count_stop = match_limit;
    // A partial match ends at places that do not fail in it.
    if settings.failure_memory.kibibytes != 0 && partial == 0 {
        let memory = failures.insert(Failures::new(settings));
        count_stop = count_stop.min(memory.stop());
    }
    let mut matcher = Matcher {
        re: &re,
        code: re.code,
        subject,
        mb: MatchBlock {
            heap_limit,
            match_limit,
            count_stop,
            look_below: 0,
            pass_room: work::PASSED_STEP,
            match_limit_depth,
            match_call_count: 0,
            hitend: false,
            hasthen: re.flags & PCRE2_HASTHEN != 0,
            allowemptypartial: re.max_lookbehind > 0
                || re.flags & PCRE2_MATCH_EMPTY != 0
                || partial == PARTIAL_STREAM,
            allowlookaroundbsk: re.extra_options & PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK != 0,
            start_offset: origin,
            end_offset_top: 0,
            partial,
            part_end: None,
            bsr_convention: re.bsr_convention,
            check_subject,
            end_subject,
            true_end_subject,
            end_match_ptr: 0,
            start_used_ptr: 0,
            last_used_ptr: 0,
            mark: None,
            nomatch_mark: None,
            verb_ecode_ptr: 0,
            verb_skip_ptr: 0,
            verb_skip_name: 0,
            verb_current_recurse: 0,
            moptions: 0,
            poptions: re.overall_options,
            skip_arg_count: 0,
            ignore_skip_arg: 0,
            newline,
            callout_flags: 0,
        },
        utf,
        ucp,
        first_look,
        data,
        frame_words,
        ovec_len,
        heapframes_size,
        frames_ready: 0,
        assert_accept_frame: None,
        jump_to: 0,
        first_in_place: one_branch,
        branch_end: None,
        rmatch: Default::default(),
        callout: settings.callout,
        callout_subject_length: length,
        callout_at: 0,
        callout_result: None,
        work: work.as_mut(),
        failures: failures.as_deref_mut(),
    };
    matcher.frames_ready = matcher.room_for_frames(&frames);

    // The start positions are tried one after another. The optimizations
    // of the start skip the ones where no match can begin.
    let units = plan.units(re.header);
    // Native code tries its branches faster than a look rules them out. The
    // look still pays where a first code unit brings the search here.
    if native.is_some() && units.first.is_none() {
        matcher.first_look = FirstLook::No;
    }
    let mut req_cu_ptr = None;
    let mut advance = Advance::new(&re);
    let mut start_partial;
    let mut match_partial;
    let mut rc;
    // With PCRE2_MATCH_INVALID_UTF the subject is matched in fragments of
    // valid UTF, each up to the next invalid code unit. A partial match
    // counts at the end of the subject only. FRAGMENT_RESTART of the
    // original.
    'fragments: loop {
        start_partial = None;
        match_partial = None;
        matcher.mb.hitend = false;
        // Only the last fragment of a part of a stream can go on after its
        // end.
        let mut partial = partial;
        if partial == PARTIAL_STREAM {
            if end_subject != true_end_subject {
                partial = 0;
            }
            matcher.mb.partial = partial;
            matcher.mb.part_end = (partial != 0).then_some(end_subject);
            scan.over = false;
            scan.bad_end = false;
        }
        // The optimizations of the start read the kind of the newline and
        // the length of a fixed one, which a match does not change.
        let at = StartSubject {
            re: re.header,
            subject,
            end_subject,
            utf,
            partial,
            newline,
        };
        let mut line_end = None;
        loop {
            // A scan of a substring puts back the end of the subject when it
            // ends. Taking the end from here as well keeps any way out of a
            // scan from leaving a shorter subject to the next attempt.
            matcher.mb.end_subject = end_subject;
            matcher.mb.true_end_subject = true_end_subject;
            debug_assert_eq!(matcher.mb.partial, partial);
            if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0 {
                let mut end = end_subject;
                if firstline {
                    let known = line_end;
                    end = at.first_line(start_match, &mut line_end);
                    if line_end != known {
                        matcher.passed(end - start_match);
                    }
                }
                match units.skip(&at, start_match, origin, anchored, end, &mut req_cu_ptr) {
                    Some(next) => start_match = next,
                    None => {
                        scan.over = anchored && start_match < end_subject;
                        rc = MATCH_NOMATCH;
                        break;
                    }
                }
                if partial == 0 && !units.may_match(&at, start_match, anchored, &mut req_cu_ptr) {
                    rc = MATCH_NOMATCH;
                    break;
                }
            }
            if start_match > bumpalong_limit {
                rc = MATCH_NOMATCH;
                break;
            }

            let mb = &mut matcher.mb;
            mb.callout_flags |= PCRE2_CALLOUT_STARTMATCH;
            mb.start_used_ptr = start_match;
            mb.last_used_ptr = start_match;
            mb.moptions = options | fragment_options;
            mb.end_offset_top = 0;
            mb.skip_arg_count = 0;
            if let Err(error) = matcher.start_count(start_match) {
                rc = error;
                break;
            }

            let start = matcher.fails_at_once(start_match);
            // A try that fails at its first opcodes is counted there,
            // whichever code would run it.
            rc = match (start.result(), native) {
                (Some(rc), _) => rc,
                (None, Some(native)) => {
                    let single = anchored
                        || native.skips_runs()
                        || firstline
                        || re.flags & PCRE2_HASCRORLF == 0 && matcher.mb.newline.may_be_crlf()
                        || options & PCRE2_NOTEMPTY_ATSTART != 0 && start_match == start_offset;
                    let last = if single {
                        start_match
                    } else {
                        units
                            .same_until(&at, start_match, req_cu_ptr)
                            .min(bumpalong_limit)
                    };
                    matcher.run_native(native, &mut frames, &mut start_match, last)
                }
                (None, None) => matcher.run(&mut frames, start_match, start),
            };

            let mb = &mut matcher.mb;
            if mb.hitend && start_partial.is_none() {
                start_partial = Some(mb.start_used_ptr);
                match_partial = Some(start_match);
            }

            let new_start_match = match rc {
                // A (*SKIP) with a name whose mark was not found is ignored,
                // which takes a new try at the same position.
                MATCH_SKIP_ARG => {
                    mb.ignore_skip_arg = mb.skip_arg_count;
                    start_match
                }
                MATCH_SKIP if mb.verb_skip_ptr > start_match => mb.verb_skip_ptr,
                MATCH_SKIP | MATCH_NOMATCH | MATCH_PRUNE | MATCH_THEN => {
                    mb.ignore_skip_arg = 0;
                    let next = advance.next_start(&matcher, start_match);
                    if utf {
                        skip_continuation(subject, next, end_subject)
                    } else {
                        next
                    }
                }
                // (*COMMIT) stops the advance of the start.
                MATCH_COMMIT => {
                    scan.over = true;
                    rc = MATCH_NOMATCH;
                    break;
                }
                // These codes never leave the matcher, `pcre2_match()`.
                MATCH_ACCEPT | MATCH_KETRPOS => {
                    rc = PCRE2_ERROR_INTERNAL;
                    break;
                }
                _ => break,
            };
            rc = MATCH_NOMATCH;

            // With PCRE2_FIRSTLINE a match must start in the first line.
            if firstline && matcher.is_newline(start_match) {
                scan.over = true;
                break;
            }
            start_match = new_start_match;
            if anchored || start_match > end_subject {
                scan.over = anchored;
                break;
            }

            // A start after CR goes past the LF of a CRLF, unless the pattern
            // has an explicit CR or LF.
            let nl = matcher.mb.newline;
            if start_match > origin
                && subject[start_match - 1].to_u32() == 0x0d
                && start_match < end_subject
                && subject[start_match].to_u32() == 0x0a
                && re.flags & PCRE2_HASCRORLF == 0
                && nl.may_be_crlf()
            {
                start_match += 1;
            }
            matcher.mb.mark = None;
        }

        // A fragment before invalid UTF that gave no match passes the search on
        // to the next fragment that is not empty, `pcre2_match()`.
        if utf
            && end_subject != true_end_subject
            && (rc == MATCH_NOMATCH || rc == PCRE2_ERROR_PARTIAL)
        {
            loop {
                start_match = skip_continuation(subject, end_subject + 1, true_end_subject);
                if start_match >= true_end_subject {
                    rc = MATCH_NOMATCH;
                    match_partial = None;
                    scan.bad_end = true;
                    break 'fragments;
                }
                matcher.mb.check_subject = start_match;
                match U::valid_utf(&subject[start_match..]) {
                    Ok(()) => {
                        end_subject = true_end_subject;
                        fragment_options = PCRE2_NOTBOL;
                    }
                    Err(error) => {
                        startchar = start_match + error.offset;
                        end_subject = startchar;
                        if end_subject <= start_match {
                            continue;
                        }
                        fragment_options = PCRE2_NOTBOL | PCRE2_NOTEOL;
                    }
                }
                matcher.mb.end_subject = end_subject;
                continue 'fragments;
            }
        }
        break;
    }

    // The buffer of the frames goes back to the block for the next match.
    // The results are read from the match block where it lies. Taking the
    // block out of the matcher copies the fields that are read below.
    matcher.data.put(frames, matcher.heapframes_size);
    if let Some(tally) = matcher.tally() {
        scan.tally = tally;
    }
    let mb = &matcher.mb;
    let data = &mut *matcher.data;

    let mut outcome = Outcome {
        rc,
        code_id: re.id(),
        // A failed match passes back the mark of the failure.
        mark: mb.nomatch_mark,
        options: original_options,
        subject,
        start_offset,
        startchar,
        used: None,
        dfa: false,
    };
    if rc == MATCH_MATCH {
        // The return code is the count of the pairs that are set, or zero
        // when the vector has no room for them all. A match keeps a copy
        // of the subject when the options ask for one.
        outcome.rc = if mb.end_offset_top >= data.offsets().len() {
            0
        } else {
            (mb.end_offset_top / 2 + 1) as i32
        };
        outcome.mark = mb.mark;
        outcome.startchar = start_match;
        outcome.used = Some((mb.start_used_ptr, mb.last_used_ptr.max(mb.end_match_ptr)));
        if options & PCRE2_COPY_MATCHED_SUBJECT != 0 && !data.keep_subject(subject) {
            outcome.rc = PCRE2_ERROR_NOMEMORY;
        }
    } else if rc == MATCH_NOMATCH || rc == PCRE2_ERROR_PARTIAL {
        outcome.rc = PCRE2_ERROR_NOMATCH;
        if let (Some(start), Some(left)) = (match_partial, start_partial) {
            if let [first, second, ..] = data.offsets() {
                first.set(start);
                second.set(end_subject);
            }
            outcome.rc = PCRE2_ERROR_PARTIAL;
            outcome.startchar = start;
            outcome.used = Some((left, end_subject));
        }
    }
    data.set(&outcome);
    Ok(outcome.rc)
}

/// `MatchBlock::partial` for the part of a stream that came so far.
pub(crate) const PARTIAL_STREAM: u16 = 3;

/// What the optimizations of the start read from a match: the header of
/// the pattern, the subject with its end for this match, and the settings
/// of the match. A match makes one for each fragment of its subject, and
/// the tests for a newline are part of their callers, so that the fields
/// stay in registers and the match writes none of them to memory.
pub(crate) struct StartSubject<'a, U: CodeUnit = u8> {
    pub re: &'a Header,
    pub subject: &'a [U],
    pub end_subject: usize,
    pub utf: bool,
    /// The kind of partial match, as in `MatchBlock`.
    pub partial: u16,
    pub newline: Newline,
}

/// The place of the first newline from `at` on, or the end of the subject.
#[cold]
#[inline(never)]
fn line_end<U: CodeUnit>(
    subject: &[U],
    mut at: usize,
    end: usize,
    newline: &Newline,
    utf: bool,
) -> usize {
    while at < end && newline.at(&subject[..end], at, utf).is_none() {
        at += 1;
        if utf {
            at = skip_continuation(subject, at, end);
        }
    }
    at
}

impl<U: CodeUnit> StartSubject<'_, U> {
    /// The newline as a value of its own for a test that is a call. The
    /// call takes the address of its newline, and with the address of the
    /// one here the match would keep all these fields in memory.
    #[inline(always)]
    fn newline(&self) -> Newline {
        let Newline { nltype, nllen, nl } = self.newline;
        Newline { nltype, nllen, nl }
    }

    /// The end of the line from a start position, where the search for a
    /// start stops with PCRE2_FIRSTLINE. `known` keeps it for the next
    /// starts. The original looks for it again at each of them.
    #[inline(always)]
    pub(crate) fn first_line(&self, start: usize, known: &mut Option<usize>) -> usize {
        if let Some(end) = known.filter(|&end| start <= end) {
            return end;
        }
        let newline = self.newline();
        let end = line_end(self.subject, start, self.end_subject, &newline, self.utf);
        *known = Some(end);
        end
    }

    /// Tests for a newline before a position, `WAS_NEWLINE`.
    #[inline(always)]
    fn was_newline(&self, ptr: usize) -> bool {
        self.newline().before(self.subject, ptr, self.utf).is_some()
    }
}

/// The longest part of the subject that is searched for the required code
/// unit of an anchored pattern, `REQ_CU_MAX`. An unanchored pattern
/// searches a thousand times more.
const REQ_CU_MAX: usize = 5000;

/// The other case of a code unit for the optimizations of the start. Only
/// a caseless unit needs it, so it is a function of its own, and the rest
/// of `StartUnits::of()` is small enough to be part of a match.
#[inline(never)]
fn other_case<U: CodeUnit>(tables: &[u8; TABLES_LENGTH], unit: u32, unicode_case: bool) -> u32 {
    if unit > 127 && unicode_case {
        U::from_u32(ucd_othercase(unit)).to_u32()
    } else if unit < 256 {
        u32::from(tables[FCC_OFFSET + unit as usize])
    } else {
        unit
    }
}

/// What the optimizations of the start know from the compiled pattern: the
/// first code unit of a match in its two cases, the map of the code units
/// that can start a match, the code unit that a match must have, and
/// whether a match must start a line. Both matchers use them. The map
/// stays in the pattern, as in the original, which reads it there.
#[derive(Clone, Copy)]
pub(crate) struct StartUnits<'a> {
    first: Option<(u32, u32)>,
    start_bits: Option<&'a [u8; 32]>,
    required: Option<(u32, u32)>,
    startline: bool,
}

impl<'a> StartUnits<'a> {
    /// The units of a pattern, at the start of `pcre2_match()`. The code
    /// units are `PCRE2_UCHAR` there, so that a value and the other case
    /// of a character are cut to a code unit, as in the original. The other
    /// case of a code unit above 127 comes from Unicode in UCP mode, and in
    /// 16 and 32 bits also in UTF mode, where such a unit is a character.
    #[inline(always)]
    pub(crate) fn of<U: CodeUnit>(re: RealCode<'a, U>, utf: bool, ucp: bool) -> Self {
        let unicode_case = U::unicode_case(utf, ucp);
        let cases = |value: u32, caseless: bool| {
            let unit = U::from_u32(value).to_u32();
            if caseless {
                (unit, other_case::<U>(re.tables, unit, unicode_case))
            } else {
                (unit, unit)
            }
        };
        let first = (re.flags & PCRE2_FIRSTSET != 0)
            .then(|| cases(re.first_codeunit, re.flags & PCRE2_FIRSTCASELESS != 0));
        let startline = re.flags & PCRE2_STARTLINE != 0;
        let start_bits = (first.is_none() && !startline && re.flags & PCRE2_FIRSTMAPSET != 0)
            .then_some(&re.header.start_bitmap);
        let required = (re.flags & PCRE2_LASTSET != 0)
            .then(|| cases(re.last_codeunit, re.flags & PCRE2_LASTCASELESS != 0));
        StartUnits {
            first,
            start_bits,
            required,
            startline,
        }
    }

    /// Moves the start of a match to a place where a match can begin,
    /// `pcre2_match()`. Gives nothing when no match can begin. The search
    /// stops at `end`, the end of the subject or, with PCRE2_FIRSTLINE, of
    /// the first line.
    #[inline(always)]
    pub(crate) fn skip<U: CodeUnit>(
        &self,
        matcher: &StartSubject<U>,
        mut start_match: usize,
        start_offset: usize,
        anchored: bool,
        end: usize,
        req_cu_ptr: &mut Option<usize>,
    ) -> Option<usize> {
        let subject = matcher.subject;
        if anchored {
            // An anchored pattern can only fail at once.
            if self.first.is_some() || self.start_bits.is_some() {
                let ok = start_match < end && {
                    let c = subject[start_match].to_u32();
                    self.first.is_some_and(|(cu, cu2)| c == cu || c == cu2)
                        || self.start_bits.is_some_and(|bits| in_map(bits, c))
                };
                if !ok {
                    return None;
                }
            }
        } else if let Some((cu, cu2)) = self.first {
            start_match = find_unit(&subject[start_match..end], cu, cu2)
                .map_or(end, |found| start_match + found);
            // A partial match may still begin at the end, as in a
            // lookbehind before the first code unit.
            if matcher.partial == 0 && start_match >= matcher.end_subject {
                return None;
            }
        } else if self.startline {
            if self.lacks_required(matcher, start_match, req_cu_ptr) {
                return None;
            }
            if start_match > start_offset {
                let newline = &matcher.newline;
                if !matcher.utf && newline.nltype == NLTYPE_FIXED && newline.nllen == 1 {
                    // php-pcre: the next place after a newline of one code
                    // unit is after the next such unit, which a search
                    // finds; the original tests each place in turn.
                    if start_match < end {
                        let nl = u32::from(newline.nl[0]);
                        start_match = find_unit(&subject[start_match - 1..end - 1], nl, nl)
                            .map_or(end, |found| start_match + found);
                    }
                } else {
                    while start_match < end && !matcher.was_newline(start_match) {
                        start_match += 1;
                        if matcher.utf {
                            start_match = skip_continuation(subject, start_match, end);
                        }
                    }
                }
                // The end of a part of a stream may be inside a line.
                if matcher.partial == PARTIAL_STREAM
                    && start_match >= matcher.end_subject
                    && !matcher.was_newline(start_match)
                {
                    return None;
                }
                // After a CR the start goes past an LF when CRLF counts as
                // one newline.
                let nltype = matcher.newline.nltype;
                if subject[start_match - 1].to_u32() == 0x0d
                    && (nltype == NLTYPE_ANY || nltype == NLTYPE_ANYCRLF)
                    && start_match < end
                    && subject[start_match].to_u32() == 0x0a
                {
                    start_match += 1;
                }
            }
        } else if let Some(bits) = self.start_bits {
            if self.lacks_required(matcher, start_match, req_cu_ptr) {
                return None;
            }
            start_match = find_in_map(&subject[start_match..end], bits)
                .map_or(end, |found| start_match + found);
            if matcher.partial == 0 && start_match >= matcher.end_subject {
                return None;
            }
        }
        Some(start_match)
    }

    /// Tells whether the subject from a start lacks the code unit that every
    /// match needs, before `skip()` looks for a place where a match can
    /// begin. The original looks after the skip alone. A later start has
    /// less of the subject, so the answer is the same there, and a subject
    /// without the code unit is passed once and not place by place. The
    /// search for a first code unit is as fast as this one and does not need
    /// it.
    #[inline(always)]
    fn lacks_required<U: CodeUnit>(
        &self,
        matcher: &StartSubject<U>,
        start_match: usize,
        req_cu_ptr: &mut Option<usize>,
    ) -> bool {
        self.required.is_some()
            && req_cu_ptr.is_none()
            && matcher.partial == 0
            && !self.may_match(matcher, start_match, false, req_cu_ptr)
    }

    /// Tells whether a match from a start can have the least length and the
    /// required code unit, `pcre2_match()`. The search for the code unit is
    /// remembered, and a long subject is not searched. It is not used for
    /// partial matching.
    #[inline(always)]
    pub(crate) fn may_match<U: CodeUnit>(
        &self,
        matcher: &StartSubject<U>,
        start_match: usize,
        anchored: bool,
        req_cu_ptr: &mut Option<usize>,
    ) -> bool {
        let end = matcher.end_subject;
        if end.saturating_sub(start_match) < usize::from(matcher.re.minlength) {
            return false;
        }
        let Some((cu, cu2)) = self.required else {
            return true;
        };
        let p = start_match + usize::from(self.first.is_some());
        if req_cu_ptr.is_some_and(|found| p <= found) {
            return true;
        }
        let check_length = end - start_match;
        if check_length < REQ_CU_MAX || (!anchored && check_length < REQ_CU_MAX * 1000) {
            let found = matcher
                .subject
                .get(p..end)
                .and_then(|rest| find_unit(rest, cu, cu2));
            match found {
                Some(offset) => *req_cu_ptr = Some(p + offset),
                None => return false,
            }
        }
        true
    }

    /// The last start up to which `may_match()` gives the answer that it
    /// gave for `start`, and `skip()` goes by the first code unit alone.
    /// Native code tries the starts up to it by itself. The start at the
    /// end of the subject is left out, as it has no code unit.
    fn same_until<U: CodeUnit>(
        &self,
        matcher: &StartSubject<U>,
        start: usize,
        req_cu_ptr: Option<usize>,
    ) -> usize {
        let end = matcher.end_subject;
        let mut last = end.saturating_sub(1);
        if matcher.re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0 {
            if self.startline {
                return start;
            }
            last = last.min(end.saturating_sub(usize::from(matcher.re.minlength)));
            if self.required.is_some() {
                last = last.min(match req_cu_ptr {
                    Some(found) => found.saturating_sub(usize::from(self.first.is_some())),
                    // The subject is too long for a search.
                    None => end.saturating_sub(REQ_CU_MAX * 1000),
                });
            }
        }
        last.max(start)
    }

    /// The first code units for the program of a pattern.
    fn program(&self, re: &Header) -> FirstUnits {
        if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE == 0 {
            return FirstUnits::Any;
        }
        match (self.first, self.start_bits) {
            (Some((cu, cu2)), _) => FirstUnits::Unit(cu as u8, cu2 as u8),
            (None, Some(bits)) => FirstUnits::Map(*bits),
            (None, None) => FirstUnits::Any,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::compile::Code;

    const U: usize = PCRE2_UNSET;

    /// The return code, the vector of offsets and the leftmost and the
    /// rightmost code unit that a match looked at.
    type Found = (i32, Vec<usize>, (usize, usize));

    fn run_with(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        offset: usize,
        data: &mut MatchData,
        context: Option<&MatchContext>,
    ) -> Found {
        let code = compile(pattern, 0, None).unwrap();
        let rc = match_pattern(&code, subject, offset, options, data, context);
        (
            rc,
            data.ovector().to_vec(),
            (data.leftchar(), data.rightchar()),
        )
    }

    fn found_with(pattern: &[u8], subject: &[u8], options: u32, offset: usize) -> Found {
        let code = compile(pattern, 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        run_with(pattern, subject, options, offset, &mut data, None)
    }

    fn found(pattern: &[u8], subject: &[u8]) -> Found {
        found_with(pattern, subject, 0, 0)
    }

    fn rc(pattern: &[u8], subject: &[u8], options: u32) -> i32 {
        found_with(pattern, subject, options, 0).0
    }

    /// A compiled pattern keeps the plan of its first match until its
    /// header changes, and a match answers with the kept plan as it does
    /// with a plan of its own.
    #[test]
    fn a_pattern_keeps_its_plan_until_its_header_changes() {
        let mut code = compile(b"(?i)abc|abd", 0, None).unwrap();
        let kept = code.plan();
        assert_eq!(kept, Plan::of(code.real_code()));
        assert_eq!(code.plan(), kept);
        assert!(kept.first.is_some());
        let mut data = MatchData::from_pattern(&code);
        let kept_rc = match_pattern(&code, b"xxABD", 0, 0, &mut data, None);
        let own_rc = match_pattern(&code.real_code(), b"xxABD", 0, 0, &mut data, None);
        assert_eq!((kept_rc, own_rc), (1, 1));
        assert_eq!(data.ovector()[..2], [2, 5]);
        code.header_mut().flags &= !PCRE2_FIRSTSET;
        assert!(code.plan().first.is_none());
        assert_eq!(code.plan(), Plan::of(code.real_code()));
    }

    #[test]
    fn an_option_given_to_the_pattern_and_to_the_match_still_applies() {
        // The return codes are the ones of the original.
        let (start, end, hard) = (PCRE2_ANCHORED, PCRE2_ENDANCHORED, PCRE2_PARTIAL_HARD);
        let (none, bad) = (PCRE2_ERROR_NOMATCH, PCRE2_ERROR_BADOPTION);
        let utf = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        let (lazy, first) = (PCRE2_NO_START_OPTIMIZE, PCRE2_FIRSTLINE);
        // A pattern, its options, a subject, the options of the match and
        // the return code.
        type Case = (&'static [u8], u32, &'static [u8], u32, i32);
        let cases: [Case; 12] = [
            (b"b", start, b"ab", start, none),
            (b"b", start, b"ab", 0, none),
            (b"a", end, b"ab", end, none),
            (b"a", end, b"ab", 0, none),
            (b"a", end, b"a", hard | end, bad),
            (b"a", end, b"a", hard, bad),
            // A part of the subject before invalid UTF has no end of line,
            // with PCRE2_NOTEOL or without it.
            (b"a$", utf, b"xa\xffb", PCRE2_NOTEOL, none),
            (b"a$", utf, b"xa\xffb", 0, none),
            // Without the optimizations of the start (*COMMIT) is reached
            // at the first position.
            (b"(*COMMIT)b", lazy, b"ab", 0, none),
            (b"(*COMMIT)b", 0, b"ab", 0, 1),
            (b"b", first | lazy, b"a\nb", 0, none),
            (b"b", first, b"a\nb", 0, none),
        ];
        for (pattern, copts, subject, options, expected) in cases {
            let code = compile(pattern, copts, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            assert_eq!(
                match_pattern(&code, subject, 0, options, &mut data, None),
                expected,
                "{:?} {copts:x} {options:x}",
                String::from_utf8_lossy(pattern)
            );
        }
    }

    #[test]
    fn captures_of_the_first_frame_are_unset_for_any_count_of_groups() {
        // A match in a buffer that an earlier match left its offsets in.
        // A pattern of one branch runs in the first frame, which has them
        // unset at the start of each try.
        let mut data = MatchData::new(4);
        let stale = b"(a)(b)(c)|(x)(y)";
        assert_eq!(run_with(stale, b"abc", 0, 0, &mut data, None).0, 4);
        for (pattern, subject, offsets) in [
            (&b"(a)|b"[..], &b"b"[..], vec![0, 1, U, U]),
            (b"(a)|(c)|b", b"b", vec![0, 1, U, U, U, U]),
            (b"(a)|(c)|(d)|b", b"b", vec![0, 1, U, U, U, U, U, U]),
            (b"(a)?(b)?c", b"c", vec![0, 1, U, U, U, U]),
            (b"(a)?b", b"cb", vec![1, 2, U, U]),
            (b"(a)?(b)?(d)?(e)?c", b"c", vec![0, 1, U, U, U, U, U, U]),
        ] {
            let (rc, found, _) = run_with(pattern, subject, 0, 0, &mut data, None);
            assert_eq!(
                (rc, &found[..offsets.len()]),
                (1, &offsets[..]),
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn the_first_frame_runs_a_pattern_of_one_branch_like_the_original() {
        // The first frame of a try runs the one branch of a pattern itself.
        // A capture that an earlier try set in it is not seen by the next
        // try, as the original starts the frame of the branch from a first
        // frame that no try writes to. The answers are the ones of the
        // original.
        type Case = (
            &'static [u8],
            &'static [u8],
            i32,
            &'static [usize],
            (usize, usize),
        );
        #[rustfmt::skip]
        let cases: &[Case] = &[
            (b"(a)??(?:bx|(c))", b"abc", 3, &[2, 3, U, U, 2, 3], (2, 3)),
            (b"(a)??(?:bx|(c))", b"abx", 2, &[0, 3, 0, 1], (0, 3)),
            (b"(?:x|(a)y)??.(c)", b"ab c", 3, &[2, 4, U, U, 3, 4], (2, 4)),
            (b"(?:x|(a)y)??.(c)", b"ayc", 3, &[1, 3, U, U, 2, 3], (1, 3)),
            (b"(a)(b)x", b"ab abx", 3, &[3, 6, 3, 4, 4, 5], (3, 6)),
            (b"(a)?(b)?c", b"abxbc", 3, &[3, 5, U, U, 3, 4], (3, 5)),
            (b"(a)?(b)?c", b"abxc", 1, &[3, 4], (3, 4)),
            // With (*THEN) in the pattern a group without capture has a
            // backtracking point, and one of a single branch runs in its
            // frame too.
            (b"(a)b(*THEN)x|(c)", b"abc", 3, &[2, 3, U, U, 2, 3], (2, 3)),
            (b"(?:(a)b)(*THEN)x|.(c)", b"abc", 3, &[1, 3, U, U, 2, 3], (1, 3)),
            (b"(?:(a)(?:b)(*THEN)c)x|ab(c)", b"abc", 3, &[0, 3, U, U, 2, 3], (0, 3)),
            (b"^(?:(a)|b)(?1)?+c", b"bac", 1, &[0, 3], (0, 3)),
        ];
        for &(pattern, subject, rc, offsets, used) in cases {
            assert_eq!(
                found_pairs(pattern, subject),
                (rc, offsets.to_vec(), used),
                "{} on {}",
                pattern.escape_ascii(),
                subject.escape_ascii()
            );
        }
    }

    #[test]
    fn the_branch_of_a_pattern_counts_as_a_frame_for_the_limits() {
        // The results with a match limit and with a depth limit of 1, 2
        // and 3, as in the original. The one branch of a pattern counts as
        // the frame that the original makes for it after the first frame,
        // whether the first frame runs it or a look before the try fails.
        const NSO: u32 = PCRE2_NO_START_OPTIMIZE;
        type Case = (&'static [u8], &'static [u8], u32, [i32; 3], [i32; 3]);
        #[rustfmt::skip]
        let cases: &[Case] = &[
            (b"ab", b"ab", 0, [-47, 1, 1], [-53, 1, 1]),
            (b"ab", b"xab", NSO, [-47, 1, 1], [-53, 1, 1]),
            (br"\bab", b"xx ab", 0, [-47, 1, 1], [-53, 1, 1]),
            (b"a+b", b"aab", 0, [-47, 1, 1], [-53, 1, 1]),
            (b"a(*THEN)b", b"ab", 0, [-47, -47, 1], [-53, -53, 1]),
            (b"(?:a(*THEN)b)c", b"abc", 0, [-47, -47, -47], [-53, -53, -53]),
            (b"a|b", b"b", NSO, [-47, -47, 1], [-53, 1, 1]),
        ];
        let limited = |pattern: &[u8], subject: &[u8], options: u32, depth: bool, limit: u32| {
            let mut context = MatchContext::new();
            if depth {
                context.set_depth_limit(limit);
            } else {
                context.set_match_limit(limit);
            }
            let code = compile(pattern, options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            match_pattern(&code, subject, 0, 0, &mut data, Some(&context))
        };
        for &(pattern, subject, options, by_match, by_depth) in cases {
            let name = format!("{} on {}", pattern.escape_ascii(), subject.escape_ascii());
            for (limit, (by_match, by_depth)) in (1..).zip(by_match.into_iter().zip(by_depth)) {
                let rc = limited(pattern, subject, options, false, limit);
                assert_eq!(rc, by_match, "{name} with a match limit of {limit}");
                let rc = limited(pattern, subject, options, true, limit);
                assert_eq!(rc, by_depth, "{name} with a depth limit of {limit}");
            }
        }
    }

    // The expected values come from the library of the original.

    #[test]
    fn literals_branches_and_groups_match_like_the_original() {
        assert_eq!(found(b"abc", b"xabcy"), (1, vec![1, 4], (1, 4)));
        assert_eq!(found(b"a|bc|d", b"xbcd"), (1, vec![1, 3], (1, 3)));
        assert_eq!(found(b"(a)|(b)", b"b"), (3, vec![0, 1, U, U, 0, 1], (0, 1)));
        assert_eq!(
            found(b"(a)(b)(c)", b"abc"),
            (4, vec![0, 3, 0, 1, 1, 2, 2, 3], (0, 3))
        );
        assert_eq!(found(b"(?:ab)+c", b"ababc"), (1, vec![0, 5], (0, 5)));
        assert_eq!(found(b"(?:ab)+?", b"abab"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"(?i)AbC", b"xaBc"), (1, vec![1, 4], (1, 4)));
        assert_eq!(rc(b"(?>ab|a)b", b"ab", 0), PCRE2_ERROR_NOMATCH);
        // A failed branch counts the character that it looked at.
        assert_eq!(found(b"ab|a", b"ac"), (1, vec![0, 1], (0, 2)));
    }

    #[test]
    fn types_classes_and_assertions_match_like_the_original() {
        assert_eq!(found(b"[a-c]x", b"zbx"), (1, vec![1, 3], (1, 3)));
        assert_eq!(found(b"[^a]", b"aab"), (1, vec![2, 3], (2, 3)));
        assert_eq!(found(b"\\d\\w\\s", b"x1a b"), (1, vec![1, 4], (1, 4)));
        assert_eq!(found(b"x\\R", b"x\r\n"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"\\h\\V", b"\tz"), (1, vec![0, 2], (0, 2)));
        assert_eq!(rc(b"a.c", b"a\nc", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"(?s)a.c", b"a\nc"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"\\bfoo\\b", b"a foo."), (1, vec![2, 5], (1, 6)));
        assert_eq!(found(b"\\Bb", b"ab"), (1, vec![1, 2], (0, 2)));
        assert_eq!(found(b"^ab$", b"ab"), (1, vec![0, 2], (0, 2)));
        assert_eq!(rc(b"^ab$", b"xab", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"(?m)^b", b"a\nb"), (1, vec![2, 3], (2, 3)));
        assert_eq!(found(b"\\Aab\\z", b"ab"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"ab\\Z", b"ab\n"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"a\\Kb", b"ab"), (1, vec![1, 2], (0, 2)));
    }

    #[test]
    fn options_of_a_match_work_like_in_the_original() {
        assert_eq!(rc(b"", b"abc", PCRE2_NOTEMPTY), PCRE2_ERROR_NOMATCH);
        assert_eq!(
            found_with(b"|b", b"ab", PCRE2_NOTEMPTY_ATSTART, 0),
            (1, vec![1, 1], (1, 1))
        );
        assert_eq!(
            found_with(b"a|ab", b"ab", PCRE2_ENDANCHORED, 0),
            (1, vec![0, 2], (0, 2))
        );
        assert_eq!(found_with(b"abc", b"abcabc", 0, 2), (1, vec![3, 6], (3, 6)));
        assert_eq!(found_with(b"abc", b"abc", 0, 4).0, PCRE2_ERROR_BADOFFSET);
        assert_eq!(rc(b"b", b"ab", PCRE2_ANCHORED), PCRE2_ERROR_NOMATCH);
        assert_eq!(rc(b"b", b"ab", PCRE2_DFA_RESTART), PCRE2_ERROR_BADOPTION);
    }

    #[test]
    fn short_vector_of_offsets_gives_zero() {
        let mut one = MatchData::new(1);
        assert_eq!(
            run_with(b"(a)(b)", b"ab", 0, 0, &mut one, None),
            (0, vec![0, 2], (0, 2))
        );
        let mut two = MatchData::new(3);
        two.set_ovector_count(2);
        assert_eq!(
            run_with(b"(a)(b)", b"ab", 0, 0, &mut two, None),
            (0, vec![0, 2, 0, 1], (0, 2))
        );
    }

    #[test]
    fn limits_count_frames_like_the_original() {
        let limited = |match_limit: u32, depth_limit: u32| {
            let mut context = MatchContext::new();
            context.set_match_limit(match_limit);
            context.set_depth_limit(depth_limit);
            let mut data = MatchData::new(4);
            run_with(b"(a)(b)(c)", b"abc", 0, 0, &mut data, Some(&context)).0
        };
        assert_eq!(limited(4, 100), PCRE2_ERROR_MATCHLIMIT);
        assert_eq!(limited(5, 100), 4);
        assert_eq!(limited(100, 4), PCRE2_ERROR_DEPTHLIMIT);
        assert_eq!(limited(100, 5), 4);

        // The vector of frames starts with room for ten frames and doubles.
        let heap = |pattern: &[u8], subject: &[u8]| {
            let mut data = MatchData::new(1);
            run_with(pattern, subject, 0, 0, &mut data, None);
            data.heapframes_size()
        };
        assert_eq!(heap(b"abc", b"abc"), 20480);
        assert_eq!(heap(&b"(a)".repeat(200), &b"a".repeat(200)), 1_062_400);
    }

    #[test]
    fn repeats_of_characters_and_classes_match_like_the_original() {
        assert_eq!(found(b"a*b", b"xaaab"), (1, vec![1, 5], (1, 5)));
        assert_eq!(found(b"a+?c", b"aaac"), (1, vec![0, 4], (0, 4)));
        assert_eq!(found(b"[ab]{2,3}c", b"abbbc"), (1, vec![1, 5], (1, 5)));
        assert_eq!(found(b"x[^y]*y", b"xabyz"), (1, vec![0, 4], (0, 4)));
        assert_eq!(found(b"(?i)a{2}b+", b"AaBBc"), (1, vec![0, 4], (0, 4)));
        assert_eq!(found(b"[^a]+?b", b"ccb"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"\xe9*", b"\xe9\xe9x"), (1, vec![0, 2], (0, 2)));
        // A possessive repeat gives nothing back.
        assert_eq!(rc(b"a*+a", b"aaa", 0), PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn repeats_of_character_types_match_like_the_original() {
        assert_eq!(found(b"\\d+", b"ab123c"), (1, vec![2, 5], (2, 5)));
        // The newline that stops `.*` counts as looked at.
        assert_eq!(found(b"a.*c", b"abcbc\nc"), (1, vec![0, 5], (0, 6)));
        assert_eq!(found(b"\\w*?x", b"abx"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"\\R{2}", b"\r\n\n"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"x\\R*y", b"x\r\n\ry"), (1, vec![0, 5], (0, 5)));
        assert_eq!(found(b"\\s++a", b"  a"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"(?s).{2,3}", b"ab"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"\\H+\\h", b"ab c"), (1, vec![0, 3], (0, 3)));
        assert_eq!(found(b"\\D{2}", b"1ab"), (1, vec![1, 3], (1, 3)));
    }

    #[test]
    fn repeats_of_groups_match_like_the_original() {
        assert_eq!(found(b"(ab)*c", b"ababc"), (2, vec![0, 5, 2, 4], (0, 5)));
        assert_eq!(found(b"(a|b)*?c", b"abc"), (2, vec![0, 3, 1, 2], (0, 3)));
        assert_eq!(found(b"(?:ab)?b", b"b"), (1, vec![0, 1], (0, 1)));
        assert_eq!(found(b"(a){0}b", b"ab"), (1, vec![1, 2, U, U], (1, 2)));
        assert_eq!(found(b"(a)?(b)", b"b"), (3, vec![0, 1, U, U, 0, 1], (0, 1)));
        // A possessive group gives nothing back and stops at an empty
        // repetition.
        assert_eq!(rc(b"(?:a|b)*+b", b"ab", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"(a|b)*+c", b"abc"), (2, vec![0, 3, 1, 2], (0, 3)));
        assert_eq!(found(b"(?:x)?+y", b"xy"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"(a|)*+b", b"aab"), (2, vec![0, 3, 2, 2], (0, 3)));
    }

    /// The return code, the pairs of offsets that it counts and the
    /// leftmost and the rightmost code unit looked at.
    fn found_pairs(pattern: &[u8], subject: &[u8]) -> Found {
        let (rc, mut offsets, used) = found(pattern, subject);
        offsets.truncate(2 * usize::try_from(rc).unwrap_or(0));
        (rc, offsets, used)
    }

    #[test]
    fn capture_groups_of_one_branch_match_like_the_original() {
        // A capture group of one branch has no frame of its own. A branch
        // sets groups and fails, and the next branch matches: the groups
        // of the failed branch are unset, and the last character looked
        // at is the one of the original, which returns from a frame at
        // the start of each group. The answers are the ones of the
        // original.
        type Case = (
            &'static [u8],
            &'static [u8],
            i32,
            &'static [usize],
            (usize, usize),
        );
        #[rustfmt::skip]
        let cases: &[Case] = &[
            (br"((a+)(b+))+c\d|aabb", b"aabbc", 1, &[0, 4], (0, 5)),
            (br"((a+)(b+))+c\d|aabb", b"aabbaabbc1", 4, &[0, 10, 4, 8, 4, 6, 6, 8], (0, 10)),
            (br"((a+)(b+))+c\d|aabb", b"xaabb", 1, &[1, 5], (1, 5)),
            (br"(a)(b)(c)(d)\d|(a)(b)", b"abcd", 7, &[0, 2, U, U, U, U, U, U, U, U, 0, 1, 1, 2], (0, 4)),
            (br"(a)(b)(c)(d)\d|(a)(b)", b"abcd5", 5, &[0, 5, 0, 1, 1, 2, 2, 3, 3, 4], (0, 5)),
            (br"(a)(b)(c)(d)\d|(a)(b)", b"xab", 7, &[1, 3, U, U, U, U, U, U, U, U, 1, 2, 2, 3], (1, 3)),
            (b"(?>(a)(b)+)(c)x|abbc", b"abbc", 1, &[0, 4], (0, 4)),
            (b"(?>(a)(b)+)(c)x|abbc", b"abbcx", 4, &[0, 5, 0, 1, 2, 3, 3, 4], (0, 5)),
            (b"(a(b)?)(?1)(c)x|abab", b"ababc", 1, &[0, 4], (0, 5)),
            (b"(a(b)?)(?1)(c)x|abab", b"ababcx", 4, &[0, 6, 0, 2, 1, 2, 4, 5], (0, 6)),
            (b"(a(b)?)(?1)(c)x|abab", b"aacx", 4, &[0, 4, 0, 1, U, U, 2, 3], (0, 4)),
            (b"(a(b)?)(?1)(c)x|abab", b"abab", 1, &[0, 4], (0, 4)),
            (br"((a)(?2)(b))\1(c)x|aab", b"aabaabc", 1, &[0, 3], (0, 7)),
            (br"((a)(?2)(b))\1(c)x|aab", b"aabaabcx", 5, &[0, 8, 0, 3, 0, 1, 2, 3, 6, 7], (0, 8)),
            (br"((a)(?2)(b))\1(c)x|aab", b"aab", 1, &[0, 3], (0, 3)),
            (b"(?:(a)(b))+?(c)x|abab", b"ababc", 1, &[0, 4], (0, 5)),
            (b"(?:(a)(b))+?(c)x|abab", b"ababcx", 4, &[0, 6, 2, 3, 3, 4, 4, 5], (0, 6)),
            (b"(?:(a)(b))+?(c)x|abab", b"abcx", 4, &[0, 4, 0, 1, 1, 2, 2, 3], (0, 4)),
            (b"(?:(a)(b))+?(c)x|abab", b"abab", 1, &[0, 4], (0, 4)),
            // (*ACCEPT) inside groups sets the groups that it ends.
            (b"(a)(b(*ACCEPT)c)(d)|x", b"ab", 3, &[0, 2, 0, 1, 1, 2], (0, 2)),
            (b"(a)(b(*ACCEPT)c)(d)|x", b"abcd", 3, &[0, 2, 0, 1, 1, 2], (0, 2)),
            (b"(a)(b(*ACCEPT)c)(d)|x", b"x", 1, &[0, 1], (0, 1)),
            (b"((a)(b)(*ACCEPT))(c)|(a)", b"abc", 4, &[0, 2, 0, 2, 0, 1, 1, 2], (0, 2)),
            (b"((a)(b)(*ACCEPT))(c)|(a)", b"a", 6, &[0, 1, U, U, U, U, U, U, U, U, 0, 1], (0, 1)),
            (b"(a)(?=(b)(*ACCEPT)c)(b)x|ab", b"abx", 4, &[0, 3, 0, 1, 1, 2, 1, 2], (0, 3)),
            (b"(a)(?=(b)(*ACCEPT)c)(b)x|ab", b"ab", 1, &[0, 2], (0, 2)),
            // php-pcre: the cases of a scan of a substring are left out, as
            // the 10.44 parser refuses (*scs:).
        ];
        for &(pattern, subject, rc, offsets, used) in cases {
            assert_eq!(
                found_pairs(pattern, subject),
                (rc, offsets.to_vec(), used),
                "{} on {}",
                pattern.escape_ascii(),
                subject.escape_ascii()
            );
        }
        assert_eq!(rc(b"(?>(a)(b)+)(c)x|abbc", b"ab", 0), PCRE2_ERROR_NOMATCH);
    }

    /// A limit and the error that the match gives below it.
    type Least = (u32, i32);
    /// A pattern, a subject, the result of the match and the least match
    /// limit, depth limit and heap limit in KiB that give it.
    type LeastCase = (&'static [u8], &'static [u8], i32, [Least; 3]);

    #[test]
    fn capture_groups_of_one_branch_count_as_frames_for_the_limits() {
        // The least match limit, depth limit and heap limit in KiB that
        // give the result, and the error below each of them, as in the
        // original. A group that runs in place counts as the frame that
        // the original makes for its branch, and the frames after it have
        // the places of the original in the buffer.
        assert_least_limits(&[
            (b"(a)(b)(c)", b"abc", 4, [(5, -47), (5, -53), (1, -63)]),
            (
                b"((a+)(b+))+c",
                b"aabbabc",
                4,
                [(13, -47), (13, -53), (3, -63)],
            ),
            (
                b"((a+)(b+))+c",
                b"aabbaabbxc",
                -1,
                [(20, -47), (14, -53), (3, -63)],
            ),
        ]);
    }

    #[test]
    fn frames_at_the_end_of_the_buffer_count_like_the_original() {
        // A heap limit of one frame size in KiB makes a buffer of exactly
        // 128 frames, so a frame that the original makes or counts lands
        // on its last word. At that limit the match runs out of heap like
        // the original, and one KiB more lets it finish.
        let b = |n: usize, tail: &[u8]| [vec![b'b'; n], tail.to_vec()].concat();
        let qs = [b"ab|cd".as_slice(), "(q)".repeat(25).as_bytes()].concat();
        // Frames of 1288 bytes: the last growth to 161 KiB gives room for
        // exactly one more frame, and the match needs it.
        let wide = [b"^(?:b|c){125}(a)|".as_slice(), "(q)".repeat(72).as_bytes()].concat();
        // A pattern, its options, a subject, the heap limit that runs out
        // and the result one KiB above it.
        type Edge<'a> = (&'a [u8], u32, Vec<u8>, u32, i32);
        let cases: [Edge; 9] = [
            // A group that runs in place.
            (b"^(?:b|c){125}(a)", 0, b(125, b"a"), 17, 2),
            // A branch that fails at once.
            (&qs, 0, b"acxc".to_vec(), 1, -1),
            // A lookahead, a repeat and a frame that is counted only.
            (
                br"^(?:b|c){124}a+(?=\d)(z)?",
                PCRE2_NO_AUTO_POSSESS,
                b(124, b"aac"),
                17,
                -1,
            ),
            (
                br"^(?:b|c){125}a+b(z)?",
                PCRE2_NO_AUTO_POSSESS,
                b(125, b"aa1"),
                17,
                -1,
            ),
            (br"^(?:b|c){125}(?=d)a(z)?", 0, b(125, b"a"), 17, -1),
            // An (*ACCEPT) after a group, in a lookahead and in its second
            // branch.
            (b"^(?:b|c){125}(a)(*ACCEPT)", 0, b(125, b"a"), 17, 2),
            (b"^(?:b|c){124}(?=(a)(*ACCEPT))", 0, b(124, b"a"), 17, 2),
            (b"^(?:b|c){124}(?=d|(a)(*ACCEPT))", 0, b(124, b"a"), 17, 2),
            (&wide, 0, b(125, b"a"), 160, 2),
        ];
        for (pattern, options, subject, edge, rc) in cases {
            let code = compile(pattern, options, None).unwrap();
            let name = format!("{} on {}", pattern.escape_ascii(), subject.escape_ascii());
            for (limit, want) in [(edge, PCRE2_ERROR_HEAPLIMIT), (edge + 1, rc)] {
                let mut context = MatchContext::new();
                context.set_heap_limit(limit);
                let mut data = MatchData::from_pattern(&code);
                let got = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
                assert_eq!(got, want, "{name} with {limit}");
            }
        }
        // The first branch of the lookahead matches without a frame, so the
        // same limit is enough.
        let code = compile(br"^(?:b|c){124}(?=d|(a)(*ACCEPT))", 0, None).unwrap();
        let mut context = MatchContext::new();
        context.set_heap_limit(17);
        let mut data = MatchData::from_pattern(&code);
        let got = match_pattern(&code, &b(124, b"d"), 0, 0, &mut data, Some(&context));
        assert_eq!(got, 1);
    }

    /// Checks that each limit of a case gives its result and that one
    /// less gives the error.
    fn assert_least_limits(cases: &[LeastCase]) {
        let limited = |pattern: &[u8], subject: &[u8], kind: usize, limit: u32| {
            let mut context = MatchContext::new();
            match kind {
                0 => context.set_match_limit(limit),
                1 => context.set_depth_limit(limit),
                _ => context.set_heap_limit(limit),
            };
            let code = compile(pattern, 0, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            match_pattern(&code, subject, 0, 0, &mut data, Some(&context))
        };
        for &(pattern, subject, rc, least) in cases {
            for (kind, (limit, below)) in least.into_iter().enumerate() {
                let name = format!("{} on {}", pattern.escape_ascii(), subject.escape_ascii());
                assert_eq!(limited(pattern, subject, kind, limit), rc, "{name}");
                assert_eq!(limited(pattern, subject, kind, limit - 1), below, "{name}");
            }
        }
    }

    /// The return code, the first pair of offsets and the rightmost code
    /// unit looked at, all zero without a match.
    type RepeatAnswer = (i32, usize, usize, usize);
    /// A pattern, its options, a subject and the answers: with an empty
    /// branch after the pattern, the same with a hard partial match, and
    /// the pattern alone with a soft partial match.
    type RepeatRow = (&'static str, u32, &'static str, [RepeatAnswer; 3]);

    fn repeat_answers<U: CodeUnit>(
        pattern: &str,
        options: u32,
        subject: &str,
    ) -> [RepeatAnswer; 3] {
        // Without UTF a character is one code unit.
        let units =
            |text: &str| -> Vec<U> { text.chars().map(|c| U::from_u32(c.into())).collect() };
        let subject = units(subject);
        let answer = |pattern: &str, match_options: u32| {
            let code = compile(&units(pattern), options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, &subject, 0, match_options, &mut data, None);
            if rc < 0 && rc != PCRE2_ERROR_PARTIAL {
                return (rc, 0, 0, 0);
            }
            (rc, data.ovector()[0], data.ovector()[1], data.rightchar())
        };
        let or_empty = format!("{pattern}|");
        [
            answer(&or_empty, 0),
            answer(&or_empty, PCRE2_PARTIAL_HARD),
            answer(pattern, PCRE2_PARTIAL_SOFT),
        ]
    }

    #[test]
    fn repeats_of_one_code_unit_match_like_the_original() {
        // A greedy or possessive repeat of a character or of a type of the
        // tables finds its run in one scan. The subjects fail the repeat
        // at the start, in the middle and at the end. The empty branch
        // shows the last character looked at: a caseful character that
        // differs counts as looked at, and one that fails a caseless
        // repeat or a type does not. A run that ends at the end of the
        // subject is a partial match, but not after a count that is the
        // least and the greatest one. The answers are the ones of the
        // original, as maint/repeat_fuzz.py prints them.
        #[rustfmt::skip]
        let narrow: &[RepeatRow] = &[
            (r"b+c", 0x4000, "xb", [(1, 0, 0, 1), (1, 0, 0, 1), (-2, 1, 2, 2)]),
            (r"b+c", 0x4000, "bbx", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"b+c", 0x4000, "bb", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"b++c", 0x0, "bbx", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"b++c", 0x0, "bb", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"(?i)b+c", 0x4000, "xB", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"(?i)b+c", 0x4000, "bBx", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"(?i)b+c", 0x4000, "Bb", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"b{2,}c", 0x4000, "bx", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"b{2,}c", 0x4000, "bbbx", [(1, 0, 0, 4), (1, 0, 0, 4), (-1, 0, 0, 0)]),
            (r"b{2,}c", 0x4000, "b", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"b{2,}c", 0x4000, "bbb", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"b{2}c", 0x0, "bx", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"b{2}c", 0x0, "b", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"b{2}c", 0x0, "bb", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"b{1,2}", 0x4000, "b", [(1, 0, 1, 1), (-2, 0, 1, 1), (1, 0, 1, 1)]),
            (r"b{1,2}", 0x4000, "bb", [(1, 0, 2, 2), (1, 0, 2, 2), (1, 0, 2, 2)]),
            (r"b+b", 0x4000, "b", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"b+b", 0x4000, "bb", [(1, 0, 2, 2), (-2, 0, 2, 2), (1, 0, 2, 2)]),
            (r"(?i)b{2,}c", 0x4000, "Bx", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"(?i)b{2,}c", 0x4000, "B", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"\d+x", 0x4000, "a1", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\d+x", 0x4000, "12y", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\d+x", 0x4000, "12", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\D+x", 0x4000, "1a", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\D+x", 0x4000, "ab1", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\D+x", 0x4000, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\w{2,3}!", 0x4000, "-a", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\w{2,3}!", 0x4000, "a-", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"\w{2,3}!", 0x4000, "abcd!", [(1, 0, 0, 4), (1, 0, 0, 4), (1, 1, 5, 5)]),
            (r"\w{2,3}!", 0x4000, "a", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"\w{2,3}!", 0x4000, "abc", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\w{2,3}+!", 0x0, "a-", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"\w{2,3}+!", 0x0, "abcd!", [(1, 0, 0, 4), (1, 0, 0, 4), (1, 1, 5, 5)]),
            (r"\w{2,3}+!", 0x0, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\w{2,3}+!", 0x0, "abc", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\d{1,2}", 0x4000, "1", [(1, 0, 1, 1), (-2, 0, 1, 1), (1, 0, 1, 1)]),
            (r"\d{1,2}", 0x4000, "12", [(1, 0, 2, 2), (1, 0, 2, 2), (1, 0, 2, 2)]),
            (r"\d+\d", 0x4000, "1", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"\d+\d", 0x4000, "12", [(1, 0, 2, 2), (-2, 0, 2, 2), (1, 0, 2, 2)]),
        ];
        // Code units from 256 on have no entry in the tables: they have
        // none of the types, and another case only with UCP.
        #[rustfmt::skip]
        let wide: &[RepeatRow] = &[
            (r"\x{100}+c", 0x4000, "x\u{100}", [(1, 0, 0, 1), (1, 0, 0, 1), (-2, 1, 2, 2)]),
            (r"\x{100}+c", 0x4000, "\u{100}\u{100}x", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\x{100}+c", 0x4000, "\u{100}\u{100}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"(?i)\x{100}+c", 0x24000, "x\u{101}", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"(?i)\x{100}+c", 0x24000, "\u{101}\u{100}x", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"(?i)\x{100}+c", 0x24000, "\u{100}\u{101}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"(?i)\x{100}+c", 0x4000, "\u{100}\u{101}x", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"(?i)\x{100}+c", 0x4000, "\u{100}\u{100}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\x{100}{2,}c", 0x4000, "\u{100}x", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"\x{100}{2,}c", 0x4000, "\u{100}", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"\x{100}{2,}c", 0x4000, "\u{100}\u{100}\u{100}", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\x{100}{2}c", 0x0, "\u{100}x", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"\x{100}{2}c", 0x0, "\u{100}", [(1, 0, 0, 1), (-2, 0, 1, 1), (-2, 0, 1, 1)]),
            (r"\x{100}{2}c", 0x0, "\u{100}\u{100}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\d+x", 0x4000, "\u{131}1", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\d+x", 0x4000, "1\u{131}", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"\d+x", 0x4000, "12", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\D+x", 0x4000, "1\u{100}", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\D+x", 0x4000, "\u{100}\u{131}1", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\D+x", 0x4000, "\u{100}\u{131}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\W{2,3}!", 0x4000, "a\u{100}", [(1, 0, 0, 0), (1, 0, 0, 0), (-2, 1, 2, 2)]),
            (r"\W{2,3}!", 0x4000, "\u{100}a", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"\W{2,3}!", 0x4000, "\u{100}\u{100}\u{100}\u{100}!", [(1, 0, 0, 4), (1, 0, 0, 4), (1, 1, 5, 5)]),
            (r"\W{2,3}!", 0x4000, "\u{100}\u{100}", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\w{2,3}+!", 0x0, "a\u{100}", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"\w{2,3}+!", 0x0, "ab\u{100}", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\w{2,3}+!", 0x0, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
        ];
        for &(pattern, options, subject, answers) in narrow {
            let name = format!("{pattern} on {subject}");
            assert_eq!(
                repeat_answers::<u8>(pattern, options, subject),
                answers,
                "{name}"
            );
            assert_eq!(
                repeat_answers::<u16>(pattern, options, subject),
                answers,
                "{name}"
            );
        }
        for &(pattern, options, subject, answers) in wide {
            let name = format!("{pattern} on {}", subject.escape_unicode());
            assert_eq!(
                repeat_answers::<u16>(pattern, options, subject),
                answers,
                "{name}"
            );
            assert_eq!(
                repeat_answers::<u32>(pattern, options, subject),
                answers,
                "{name}"
            );
        }
    }

    #[test]
    fn a_wide_character_keeps_its_case_without_utf() {
        // The tables of cases cover the characters below 256, so 0x100
        // has no other case and never matches 0x00. The answers are the
        // ones of the 16-bit original. Without the start optimization the
        // search for 0x100 does not answer before the engine runs.
        let cases: [(&str, &[u16], i32, usize); 13] = [
            (r"(\x{100})\1", &[0x100, 0], -1, 0),
            (r"(\x{100})\1", &[0x100, 0x100], 2, 0),
            (r"\x{100}", &[0], -1, 0),
            (r"\x{100}", &[0x100], 1, 0),
            (r"\x{100}+", &[0, 0x100], 1, 1),
            (r"[\x{100}]", &[0], -1, 0),
            (r"\x{100}{2}", &[0x100, 0], -1, 0),
            (r"(.)\1", &[0, 0x100], -1, 0),
            (r"(.)\1", &[0x100, 0], -1, 0),
            (r"[^\x{100}]", &[0], 1, 0),
            (r"[^\x{100}]{2}", &[0, 0], 1, 0),
            (r"[^\x{100}]+", &[0], 1, 0),
            (r"[^\x{100}]*?\x{100}", &[0, 0x100], 1, 0),
        ];
        for (pattern, subject, expected, start) in cases {
            let units: Vec<u16> = pattern.bytes().map(u16::from).collect();
            let options = PCRE2_CASELESS | PCRE2_NO_START_OPTIMIZE;
            let code = compile(&units, options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, None);
            assert_eq!(rc, expected, "{pattern} on {subject:x?}");
            if rc > 0 {
                assert_eq!(data.ovector()[0], start, "{pattern} on {subject:x?}");
            }
        }
    }

    #[test]
    fn simple_opcodes_fail_at_once_like_the_original() {
        // The opcodes at the start of a branch run without a frame when
        // they fail at once. The answers stay the ones of the full code,
        // which the original runs. These are the match, the rightmost code
        // unit looked at and the least match limit and depth limit. A
        // character of several code units fails at its first unit only
        // when the whole character fits in the rest of the subject. The
        // character 7 in a branch is the code of \d, which a branch after
        // it must not run.
        const UTF: u32 = PCRE2_UTF;
        const NSO: u32 = PCRE2_NO_START_OPTIMIZE;
        type Answer = (i32, usize, usize, usize, usize);
        type Row = (&'static [u8], u32, &'static [u8], Answer, (u32, u32));
        #[rustfmt::skip]
        let rows: &[Row] = &[
            (br"a\x{e9}|a", UTF, b"az", (1, 0, 1, 0, 1), (3, 2)),
            (br"a\x{20ac}|a", UTF, b"az", (1, 0, 1, 0, 1), (3, 2)),
            (br"a\x{20ac}|a", UTF, b"azz", (1, 0, 1, 0, 1), (3, 2)),
            (br"(?=a\x{e9})|a", UTF, b"az", (1, 0, 1, 0, 1), (4, 3)),
            (br"(?!a\x{20ac})z|a", UTF, b"az", (1, 0, 1, 0, 1), (4, 3)),
            (br"a*?\x{e9}|a", UTF, b"aaz", (1, 0, 1, 0, 2), (3, 2)),
            (br"(?i)\x{e9}x|c", UTF, b"\xc3\x89c", (1, 2, 3, 2, 3), (3, 2)),
            (b"[ab]{0,2}c", 0, b"c", (1, 0, 1, 0, 1), (2, 2)),
            (b"[^ab]{0,2}c", 0, b"c", (1, 0, 1, 0, 1), (4, 3)),
            (b"[ab]{0,2}?c", 0, b"xc", (1, 1, 2, 1, 2), (2, 2)),
            (b"[ab]{0,2}+c", 0, b"c", (1, 0, 1, 0, 1), (2, 2)),
            (b"x[ab]{0,2}c", 0, b"xc", (1, 0, 2, 0, 2), (2, 2)),
            (b"x[ab]{2,3}c|x", 0, b"xc", (1, 0, 1, 0, 2), (3, 2)),
            (b"x[ab]+c|x", 0, b"xd", (1, 0, 1, 0, 2), (3, 2)),
            (b"x[ab]*c|x", 0, b"xd", (1, 0, 1, 0, 2), (3, 2)),
            (b"x[ab]?c|x", 0, b"xd", (1, 0, 1, 0, 2), (3, 2)),
            (b"xa{2}c|x", 0, b"xb", (1, 0, 1, 0, 2), (3, 2)),
            (b"xa+c|x", 0, b"xb", (1, 0, 1, 0, 2), (3, 2)),
            (br"x\d+c|x", 0, b"xb", (1, 0, 1, 0, 1), (3, 2)),
            (br"x\D+c|x", 0, b"x1", (1, 0, 1, 0, 1), (3, 2)),
            (br"x\d{2}|x", 0, b"xa", (1, 0, 1, 0, 1), (3, 2)),
            (br"x\s+|x\S+|x", 0, b"x", (1, 0, 1, 0, 1), (4, 2)),
            (b"abc|b", 0, b"abd", (1, 1, 2, 1, 2), (3, 2)),
            (b"abc|b", NSO, b"abd", (1, 1, 2, 1, 2), (3, 2)),
            (b"ab|cd|ef", 0, b"xxxxef", (1, 4, 6, 4, 6), (4, 2)),
            (b"ab|cd|ef", NSO, b"xxxxef", (1, 4, 6, 4, 6), (4, 2)),
            (b"ab|cd", NSO, b"xxxx", (-1, 0, 0, 0, 0), (3, 2)),
            (br"\d|\s", NSO, b"xxxx", (-1, 0, 0, 0, 0), (3, 2)),
            (b"(?=ab)|(?!cd)x", 0, b"cdx", (1, 2, 3, 2, 3), (5, 3)),
            (b"(?=ab|cd)c", 0, b"acd", (1, 1, 2, 1, 3), (4, 3)),
            (b"(?!ab)a|b", 0, b"abb", (1, 1, 2, 1, 2), (4, 3)),
            (b"(?!a)|b", 0, b"ab", (1, 1, 1, 1, 2), (4, 3)),
            (b"a(?=bc)|ab", 0, b"abd", (1, 0, 2, 0, 3), (4, 3)),
            (b"(a)|b", 0, b"xb", (1, 1, 2, 1, 2), (4, 3)),
            (b"(a)|b", NSO, b"xb", (1, 1, 2, 1, 2), (4, 3)),
            (b"(?:ab|ac)d|a", 0, b"ae", (1, 0, 1, 0, 2), (4, 3)),
            (b"[^a]b|c", 0, b"xc", (1, 1, 2, 1, 2), (3, 2)),
            (b"(?i)[^a]b|c", 0, b"Ac", (1, 1, 2, 1, 2), (3, 2)),
            (b"(?i)ab|c", 0, b"Axc", (1, 2, 3, 2, 3), (3, 2)),
            (b"a*?bc|a", 0, b"aabd", (1, 0, 1, 0, 4), (3, 2)),
            (b"a+?b|x", 0, b"aaax", (1, 3, 4, 3, 4), (3, 2)),
            (br"\d*?x|a", 0, b"12a", (1, 2, 3, 2, 3), (3, 2)),
            (b"a*?(?=bc)|x", 0, b"aabx", (1, 3, 4, 3, 4), (9, 4)),
            (b"a\x07|b", 0, b"b", (1, 0, 1, 0, 1), (3, 2)),
            (b"a\x07|b", NSO, b"xb", (1, 1, 2, 1, 2), (3, 2)),
            (b"ca\x07|cb", 0, b"cb", (1, 0, 2, 0, 2), (3, 2)),
        ];
        for &(pattern, options, subject, answer, (matches, depth)) in rows {
            let name = format!("{} on {}", pattern.escape_ascii(), subject.escape_ascii());
            let code = compile(pattern, options, None).unwrap();
            let run = |context: Option<&MatchContext>| {
                let mut data = MatchData::from_pattern(&code);
                let rc = match_pattern(&code, subject, 0, 0, &mut data, context);
                let pair = data.ovector();
                match rc {
                    1.. => (rc, pair[0], pair[1], data.leftchar(), data.rightchar()),
                    _ => (rc, 0, 0, 0, 0),
                }
            };
            assert_eq!(run(None), answer, "{name}");
            for (kind, least, error) in [
                (0, matches, PCRE2_ERROR_MATCHLIMIT),
                (1, depth, PCRE2_ERROR_DEPTHLIMIT),
            ] {
                for (limit, want) in [(least, answer.0), (least - 1, error)] {
                    let mut context = MatchContext::new();
                    match kind {
                        0 => context.set_match_limit(limit),
                        _ => context.set_depth_limit(limit),
                    };
                    assert_eq!(run(Some(&context)).0, want, "{name} with {limit}");
                }
            }
        }
        // A second branch of 1803 code units has a link whose first unit
        // is the code of \d, which a branch must not run in its place.
        let pattern = [&b"a|b"[..], &[b'c'; 899]].concat();
        let subject = [&b"b"[..], &[b'c'; 899]].concat();
        let (rc, pairs, used) = found(&pattern, &subject);
        assert_eq!((rc, &pairs[..2], used), (1, &[0, 900][..], (0, 900)));
    }

    #[test]
    fn lookaheads_that_fail_at_once_match_like_the_original() {
        // A lookahead whose first branch fails or matches in the simple
        // opcodes at its start has no frame for the branch, and none for
        // itself after a repeat that backs off or steps forward. The
        // subjects fail the branch on its first opcode, on its last one
        // and at the end of the subject, where a partial match shows. A
        // lookahead with more branches has its frames. The answers are the
        // ones of the original, as maint/lookahead_fuzz.py prints them.
        #[rustfmt::skip]
        let rows: &[RepeatRow] = &[
            (r"\w+(?=\d)", 0x4000, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"\w+(?=\d)", 0x4000, "ab1", [(1, 0, 2, 3), (-2, 0, 3, 3), (1, 0, 2, 3)]),
            (r"\w+(?=\d)", 0x4000, "a1b", [(1, 0, 1, 3), (-2, 0, 3, 3), (1, 0, 1, 3)]),
            (r"\w+(?=\d)", 0x4000, "ab ", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\w+(?=\d\d)", 0x4000, "a1b", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\w+(?=\d\d)", 0x4000, "ab12", [(1, 0, 2, 4), (-2, 0, 4, 4), (1, 0, 2, 4)]),
            (r"\w+(?=\d\d)", 0x4000, "ab1", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\w+(?=\d+x)", 0x4000, "a1y", [(1, 0, 0, 3), (-2, 0, 3, 3), (-2, 0, 3, 3)]),
            (r"\w+(?=\d+x)", 0x4000, "a12x", [(1, 0, 2, 4), (-2, 0, 4, 4), (1, 0, 2, 4)]),
            (r"\w+(?=\d|-)", 0x4000, "ab-", [(1, 0, 2, 3), (1, 0, 2, 3), (1, 0, 2, 3)]),
            (r"\w+(?=\d|-)", 0x4000, "ab!", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\w+?(?=\d)", 0x4000, "ab1", [(1, 0, 2, 3), (1, 0, 2, 3), (1, 0, 2, 3)]),
            (r"\w+?(?=\d)", 0x4000, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
            (r"[ab]+(?=c)", 0x4000, "abd", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"[ab]+(?=c)", 0x4000, "abc", [(1, 0, 2, 3), (1, 0, 2, 3), (1, 0, 2, 3)]),
            (r"a+(?=b)", 0x4000, "aac", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"a+(?=b)", 0x4000, "aab", [(1, 0, 2, 3), (1, 0, 2, 3), (1, 0, 2, 3)]),
            (r"a+(?!b)", 0x4000, "aab", [(1, 0, 1, 3), (1, 0, 1, 3), (1, 0, 1, 3)]),
            (r"a+(?!b)", 0x4000, "aa", [(1, 0, 2, 2), (-2, 0, 2, 2), (1, 0, 2, 2)]),
            (r"a+(?!b)", 0x4000, "ab", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"\w+(?!bc)", 0x4000, "abc", [(1, 0, 3, 3), (-2, 0, 3, 3), (1, 0, 3, 3)]),
            (r"\w+(?!bc)", 0x4000, "abd", [(1, 0, 3, 3), (-2, 0, 3, 3), (1, 0, 3, 3)]),
            (r"\w+(?!bc)", 0x4000, "ab", [(1, 0, 2, 2), (-2, 0, 2, 2), (1, 0, 2, 2)]),
            (r"\w+(?!\w|-)", 0x4000, "ab-", [(1, 0, 0, 3), (1, 0, 0, 3), (-1, 0, 0, 0)]),
            (r"\w+(?!\w|-)", 0x4000, "ab!", [(1, 0, 2, 3), (1, 0, 2, 3), (1, 0, 2, 3)]),
            (r"a+?(?!b)", 0x4000, "aab", [(1, 0, 1, 2), (1, 0, 1, 2), (1, 0, 1, 2)]),
            (r"a+?(?!b)", 0x4000, "aac", [(1, 0, 1, 2), (1, 0, 1, 2), (1, 0, 1, 2)]),
            (r"(?=\d)\w", 0x0, "a1", [(1, 0, 0, 1), (1, 0, 0, 1), (1, 1, 2, 2)]),
            (r"(?=\d)\w", 0x0, "a", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"a(?!b)", 0x0, "ab", [(1, 0, 0, 2), (1, 0, 0, 2), (-1, 0, 0, 0)]),
            (r"a(?!b)", 0x0, "ac", [(1, 0, 1, 2), (1, 0, 1, 2), (1, 0, 1, 2)]),
            (r"a(?!b)", 0x0, "a", [(1, 0, 1, 1), (-2, 0, 1, 1), (1, 0, 1, 1)]),
            (r"a(?!b)", 0x0, "abac", [(1, 0, 0, 2), (1, 0, 0, 2), (1, 2, 3, 4)]),
            (r"(?!a|b)\w", 0x0, "abc", [(1, 0, 0, 1), (1, 0, 0, 1), (1, 2, 3, 3)]),
            (r"(?!a|b)\w", 0x0, "ab", [(1, 0, 0, 1), (1, 0, 0, 1), (-1, 0, 0, 0)]),
            (r"\w+(?=\d(*ACCEPT))", 0x4000, "ab1", [(1, 0, 2, 3), (-2, 0, 3, 3), (1, 0, 2, 3)]),
            (r"\w+(?=\d(*ACCEPT))", 0x4000, "ab", [(1, 0, 0, 2), (-2, 0, 2, 2), (-2, 0, 2, 2)]),
        ];
        for &(pattern, options, subject, answers) in rows {
            assert_eq!(
                repeat_answers::<u8>(pattern, options, subject),
                answers,
                "{pattern} on {subject}"
            );
        }
        // The frames that are not made count for the limits in the order
        // of the original.
        assert_least_limits(&[
            (br"\w+(?=\d)", b"ab1", 1, [(6, -47), (4, -53), (1, -63)]),
            (br"\w+(?=\d)", b"abc", -1, [(7, -47), (4, -53), (1, -63)]),
            (br"\w+(?=\d)", b"ab c", -1, [(5, -47), (4, -53), (1, -63)]),
            (br"\w+?(?!\d)", b"a12", 1, [(8, -47), (4, -53), (1, -63)]),
            (b"a(?!b)", b"ac", 1, [(3, -47), (3, -53), (1, -63)]),
            (b"a(?!b)", b"ab", -1, [(3, -47), (3, -53), (1, -63)]),
        ]);
        // A mark in the branch is set only when the match gets to it.
        type Marked = (&'static [u8], &'static [u8], i32, Option<&'static [u8]>);
        let marked: &[Marked] = &[
            (br"(*MARK:A)\w+(?=\d)", b"ab1", 1, Some(b"A")),
            (br"(*MARK:A)\w+(?=\d)", b"ab", -1, Some(b"A")),
            (br"\w+(?=\d)(*MARK:B)", b"ab1", 1, Some(b"B")),
            (br"\w+(?!\d(*MARK:B))(*MARK:C)", b"a1", 1, Some(b"C")),
            (b"a(?!b(*MARK:B))(*MARK:C)", b"ac", 1, Some(b"C")),
            (b"a(?!b(*MARK:B))(*MARK:C)", b"ab", -1, Some(b"B")),
        ];
        for &(pattern, subject, rc, mark) in marked {
            let code = compile(pattern, 0, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let found = match_pattern(&code, subject, 0, 0, &mut data, None);
            assert_eq!(
                (found, data.mark(&code)),
                (rc, mark),
                "{} on {}",
                pattern.escape_ascii(),
                subject.escape_ascii()
            );
        }
    }

    #[test]
    fn assertions_and_conditions_match_like_the_original() {
        // A lookahead counts the characters that it looked at.
        assert_eq!(found(b"a(?=bc)", b"abc"), (1, vec![0, 1], (0, 3)));
        assert_eq!(found(b"a(?!b)", b"abac"), (1, vec![2, 3], (2, 4)));
        assert_eq!(found(b"(?<=ab)c", b"abc"), (1, vec![2, 3], (0, 3)));
        assert_eq!(found(b"(?<!a)b", b"abcb"), (1, vec![3, 4], (2, 4)));
        assert_eq!(found(b"(?<=a|bc)d", b"bcd"), (1, vec![2, 3], (0, 3)));
        assert_eq!(found(b"(?<=\\d{1,3})x", b"12x"), (1, vec![2, 3], (2, 3)));
        assert_eq!(found(b"(?=(a))a", b"a"), (2, vec![0, 1, 0, 1], (0, 1)));
        assert_eq!(found(b"(a)?(?(1)b|c)", b"c"), (1, vec![0, 1, U, U], (0, 1)));
        assert_eq!(
            found(b"(a)?(?(1)b|c)", b"ab"),
            (2, vec![0, 2, 0, 1], (0, 2))
        );
        assert_eq!(found(b"(?(?=a)ab|cd)", b"cd"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"(?(?!a)cd|ab)", b"ab"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"(?=a(*ACCEPT)b)a", b"ac"), (1, vec![0, 1], (0, 1)));
        assert_eq!(found(b"(?*ab)a", b"ab"), (1, vec![0, 1], (0, 2)));
        // (*ACCEPT) in a lookahead moves the rightmost character past
        // the match (pcre2_match.c, OP_ASSERT_ACCEPT).
        assert_eq!(found(b"(?=ab(*ACCEPT))", b"abc"), (1, vec![0, 0], (0, 2)));
        assert_eq!(found(b"a(?=bc(*ACCEPT))", b"abcd"), (1, vec![0, 1], (0, 3)));
        assert_eq!(
            found(b"(?<=(?=ab(*ACCEPT))a)", b"abc"),
            (1, vec![1, 1], (0, 2))
        );
    }

    #[test]
    fn back_references_match_like_the_original() {
        assert_eq!(found(b"(a+)b\\1", b"aabaa"), (2, vec![0, 5, 0, 2], (0, 5)));
        assert_eq!(
            found(b"(?i)(ab)\\1", b"abAB"),
            (2, vec![0, 4, 0, 2], (0, 4))
        );
        assert_eq!(found(b"(a)\\1{2,}", b"aaaa"), (2, vec![0, 4, 0, 1], (0, 4)));
        assert_eq!(found(b"(a)\\1*?b", b"aaab"), (2, vec![0, 4, 0, 1], (0, 4)));
        assert_eq!(rc(b"(a)\\1++a", b"aaa", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(rc(b"(ab)\\1", b"aba", 0), PCRE2_ERROR_NOMATCH);

        let with_options = |pattern: &[u8], options: u32, subject: &[u8]| {
            let code = compile(pattern, options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, None);
            (rc, data.ovector().to_vec())
        };
        // An unset group matches nothing, or an empty string on request.
        assert_eq!(with_options(b"(a)?\\1", 0, b"b").0, PCRE2_ERROR_NOMATCH);
        assert_eq!(
            with_options(b"(a)?\\1", PCRE2_MATCH_UNSET_BACKREF, b"b"),
            (1, vec![0, 0, U, U])
        );
        // A duplicated name refers to the first of its groups that is set.
        assert_eq!(
            with_options(b"(?<n>a)|(?<n>b)\\k<n>", PCRE2_DUPNAMES, b"bb"),
            (3, vec![0, 2, U, U, 0, 1])
        );
    }

    #[test]
    fn backtracking_verbs_match_like_the_original() {
        assert_eq!(rc(b"a(*COMMIT)b|ac", b"ac", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(rc(b"a+(*PRUNE)b|a", b"aac", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"a(*SKIP)b|.", b"aac"), (1, vec![2, 3], (2, 3)));
        assert_eq!(found(b"a(*THEN)b|ac", b"ac"), (1, vec![0, 2], (0, 2)));
        assert_eq!(found(b"(?:a(*THEN)b|a)c", b"ac"), (1, vec![0, 2], (0, 2)));
        assert_eq!(
            found(b"aa(*SKIP:M)b|a(*MARK:M)ac", b"aac"),
            (1, vec![0, 3], (0, 3))
        );

        // A match passes back the mark on its way, a failure the last one.
        let mark = |pattern: &[u8], subject: &[u8]| {
            let code = compile(pattern, 0, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, None);
            (rc, data.mark(&code).map(<[u8]>::to_vec))
        };
        assert_eq!(mark(b"(*MARK:X)a|b", b"a"), (1, Some(b"X".to_vec())));
        assert_eq!(mark(b"(*MARK:X)a|b", b"b"), (1, None));
        assert_eq!(
            mark(b"(*MARK:X)a\\d", b"ab"),
            (PCRE2_ERROR_NOMATCH, Some(b"X".to_vec()))
        );
        // Without its first code unit the subject is not tried at all.
        assert_eq!(mark(b"(*MARK:X)a", b"b"), (PCRE2_ERROR_NOMATCH, None));
    }

    #[test]
    fn calls_of_groups_match_like_the_original() {
        assert_eq!(found(b"(a)(?1)", b"aa"), (2, vec![0, 2, 0, 1], (0, 2)));
        assert_eq!(found(b"(a|b(?1))c", b"bbac"), (2, vec![0, 4, 0, 3], (0, 4)));
        assert_eq!(
            found(b"\\((?:[^()]|(?R))*\\)", b"x(a(b)c)y"),
            (1, vec![1, 8], (1, 8))
        );
        // The anchors of the whole pattern apply in a call of it too.
        assert_eq!(rc(b"^(?:a|\\[(?R)\\])$", b"[[a]]", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(
            found(b"(?<n>a|b(?&n))x", b"bbax"),
            (2, vec![0, 4, 0, 3], (0, 4))
        );
        assert_eq!(
            found(b"(a(?1)?b)+", b"aabbab"),
            (2, vec![0, 6, 4, 6], (0, 6))
        );
        assert_eq!(
            found(b"(?|(a)|(b))(?1)", b"ba"),
            (2, vec![0, 2, 0, 1], (0, 2))
        );
        assert_eq!(
            found(b"(a|b\\K(?1))", b"bba"),
            (2, vec![2, 3, 0, 3], (0, 3))
        );

        // The captures of a call are dropped at its end.
        assert_eq!(
            found(b"(?&n)(?<n>a(b)?)", b"abab"),
            (3, vec![0, 4, 2, 4, 3, 4], (0, 4))
        );
    }

    /// A pattern as the original compiles it without the optimizations
    /// after the code generator, for syntax that the compiler does not have
    /// yet. The code is in hex.
    fn original(
        flags: u32,
        overall_options: u32,
        top_bracket: u16,
        top_backref: u16,
        code: &str,
    ) -> Code {
        let code: Vec<u8> = (0..code.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&code[i..i + 2], 16).unwrap())
            .collect();
        let header = Header {
            overall_options,
            flags,
            limit_heap: u32::MAX,
            limit_match: u32::MAX,
            limit_depth: u32::MAX,
            bsr_convention: PCRE2_BSR_UNICODE as u16,
            newline_convention: PCRE2_NEWLINE_LF as u16,
            top_bracket,
            top_backref,
            ..Header::default()
        };
        let tables = crate::tables::Tables::Static(&DEFAULT_TABLES);
        Code::from_parts(header, tables, &[], &[], &code)
    }

    fn found_in(code: &Code, subject: &[u8]) -> Found {
        let mut data = MatchData::from_pattern(code);
        let rc = match_pattern(code, subject, 0, 0, &mut data, None);
        (
            rc,
            data.ovector().to_vec(),
            (data.leftchar(), data.rightchar()),
        )
    }

    #[test]
    fn calls_with_a_list_of_groups_return_their_captures() {
        // ^(?1(2))\2(?(DEFINE)(a(.)b(.)c))
        let one = original(
            0x2001,
            0x8001_c000,
            3,
            2,
            "8900341b7600119300027200028d0024978b001d00011d618b000600020c7a00061d628b00060003\
             0c7a00061d637a001d7a00247a003400",
        );
        assert_eq!(
            found_in(&one, b"axbycx"),
            (3, vec![0, 6, U, U, 1, 2, U, U], (0, 6))
        );
        assert_eq!(found_in(&one, b"axbycy").0, PCRE2_ERROR_NOMATCH);

        // ^(?1(3,2))\2\3(?(DEFINE)(a(.)b(.)c))
        let two = original(
            0x2001,
            0x8001_c000,
            3,
            3,
            "89003a1b7600179300029300037200027200038d0024978b001d00011d618b000600020c7a00061d\
             628b000600030c7a00061d637a001d7a00247a003a00",
        );
        assert_eq!(
            found_in(&two, b"axbycxy"),
            (4, vec![0, 7, U, U, 1, 2, 3, 4], (0, 7))
        );

        // ^(.)(?2(3))(?(DEFINE)(a(.)?b))\1, where the call leaves the
        // listed group unset.
        let unset = original(
            1,
            0x8001_c000,
            3,
            3,
            "8900331b8b000600010c7a00067600179300038d001a978b001300021d61998b000600030c7a0006\
             1d627a00137a001a7200017a003300",
        );
        assert_eq!(
            found_in(&unset, b"xabx"),
            (2, vec![0, 4, 0, 1, U, U, U, U], (0, 4))
        );

        // ^(?1(1,2)){2,4}(?(DEFINE)((..)#))xx#
        let repeated = original(
            1,
            0x8001_c000,
            2,
            2,
            "89005d1b7600409300019300027600409300019300029989002289000c7600409300019300027a00\
             0c9989000c7600409300019300027a000c7a00228d0018978b001100018b000700020c0c7a00071d\
             237a00117a00181d781d781d237a005d00",
        );
        assert_eq!(
            found_in(&repeated, b"ab#cd#xx#"),
            (3, vec![0, 9, U, U, 3, 5], (0, 9))
        );
        // The frames are the frames of the original.
        let limited = |match_limit: u32, depth_limit: u32| {
            let mut context = MatchContext::new();
            context.set_match_limit(match_limit);
            context.set_depth_limit(depth_limit);
            let mut data = MatchData::from_pattern(&repeated);
            match_pattern(&repeated, b"ab#cd#xx#", 0, 0, &mut data, Some(&context))
        };
        assert_eq!(limited(12, 12), 3);
        assert_eq!(limited(11, 12), PCRE2_ERROR_MATCHLIMIT);
        assert_eq!(limited(12, 11), PCRE2_ERROR_DEPTHLIMIT);

        // (.)(?:(?R(1))|y)\1, a call of the whole pattern.
        let whole = original(
            1,
            0x0001_c000,
            1,
            1,
            "8900208b000600010c7a00068900097600009300017900051d797a000e7200017a002000",
        );
        assert_eq!(found_in(&whole, b"abyba"), (2, vec![1, 4, 1, 2], (1, 5)));
        assert_eq!(found_in(&whole, b"abybb"), (2, vec![0, 5, 1, 2], (0, 5)));

        // ^(?R(1))?(.)x\1 calls itself at the same place for ever.
        let endless = original(
            1,
            0x8001_c000,
            1,
            1,
            "89001f1b998900097600009300017a00098b000600010c7a00061d787200017a001f00",
        );
        assert_eq!(found_in(&endless, b"axaxa").0, PCRE2_ERROR_RECURSELOOP);

        // ^(?1(2))\2(?(DEFINE)(a(.)(*ACCEPT)b)). (*ACCEPT) gives the
        // groups of the list back and the match goes on after the list.
        let accept = original(
            0x0080_2001,
            0x8001_c000,
            2,
            2,
            "89002d1b7600119300027200028d001d978b001600011d618b000600020c7a0006a80001a61d627a\
             00167a001d7a002d00",
        );
        assert_eq!(
            found_in(&accept, b"axx"),
            (3, vec![0, 3, U, U, 1, 2], (0, 3))
        );
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses lists of groups after calls (newer than 10.44)"]
    fn a_call_gives_back_only_the_groups_of_its_list() {
        // A group of the list that the call left unset does not count.
        let pattern: &[u8] = b"(?&r(2))(x)?(?(DEFINE)(?<r>(a)))";
        assert_eq!(
            found(pattern, b"a"),
            (1, vec![0, 1, U, U, U, U, U, U], (0, 1))
        );
        let pattern: &[u8] = b"(?&r(3))(?(DEFINE)(?<r>(a)|(b)))";
        assert_eq!(
            found(pattern, b"a"),
            (1, vec![0, 1, U, U, U, U, U, U], (0, 1))
        );
        assert_eq!(
            found(pattern, b"b"),
            (4, vec![0, 1, U, U, U, U, 0, 1], (0, 1))
        );

        // After (*ACCEPT) in the call too. The groups after the highest
        // capture of the call keep their values.
        let pattern: &[u8] = b"^(?:(?&r(2,3))x|aa)(?(DEFINE)(?<r>(.)(.)(*ACCEPT)(.)))";
        assert_eq!(
            found(pattern, b"abx"),
            (4, vec![0, 3, U, U, 0, 1, 1, 2, U, U], (0, 3))
        );
        assert_eq!(found(pattern, b"aby").0, PCRE2_ERROR_NOMATCH);
        let pattern: &[u8] = b"^(?:(?&r(4))x|aa)(?(DEFINE)(?<r>(.)(*ACCEPT)(.)(.)))";
        assert_eq!(found(pattern, b"abx").0, PCRE2_ERROR_NOMATCH);
        assert_eq!(
            found(pattern, b"ax"),
            (1, vec![0, 2, U, U, U, U, U, U, U, U], (0, 2))
        );
    }

    #[test]
    fn accept_in_a_called_assertion_ends_only_the_call() {
        // The group with (*ACCEPT) stands in an assertion, but the call
        // from outside it is the innermost of the two.
        let pattern: &[u8] = b"^(?1)b(?(DEFINE)(?=(a(*ACCEPT)x)))";
        assert_eq!(found(pattern, b"ab").0, 1);
        let pattern: &[u8] = b"^(?=(?1)b)(?(DEFINE)(?=(a(*ACCEPT)x)))";
        assert_eq!(found(pattern, b"ab").0, 1);
        // Inside the assertion itself (*ACCEPT) ends the assertion.
        let pattern: &[u8] = b"^(?=(a(*ACCEPT)x))ab";
        assert_eq!(found(pattern, b"ab"), (2, vec![0, 2, 0, 1], (0, 2)));
    }

    #[test]
    fn accept_and_verbs_in_a_call_work_like_in_the_original() {
        // (*ACCEPT) ends the innermost call, and the match goes on after it.
        assert_eq!(
            found(b"^(?1)\\d(?(DEFINE)(a(*ACCEPT)b))", b"a1"),
            (1, vec![0, 2, U, U], (0, 2))
        );
        assert_eq!(
            found(b"^(?1)(?(DEFINE)((?2)x)(a(*ACCEPT)b))", b"ax"),
            (1, vec![0, 2, U, U, U, U], (0, 2))
        );
        assert_eq!(
            found(b"^(?1)c(?(DEFINE)(a\\Kb(*ACCEPT)x))", b"abc"),
            (1, vec![1, 3, U, U], (0, 3))
        );
        let code = compile(b"^(?1)c(?(DEFINE)(a(*MARK:m)(*ACCEPT)x))", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(match_pattern(&code, b"ac", 0, 0, &mut data, None), 1);
        assert_eq!(data.mark(&code), Some(&b"m"[..]));
        // The mark is a part of the code of the pattern of the match, so
        // another pattern, even a copy, has none of it.
        let copy = code.copy().unwrap();
        assert_eq!(data.mark(&copy), None);

        // A verb in a call fails the call and nothing more.
        assert_eq!(
            found(b"(?:(?1)|ac)(?(DEFINE)(a(*COMMIT)b))", b"ac"),
            (1, vec![0, 2, U, U], (0, 2))
        );
        assert_eq!(
            found(b"(?:(?1)|ac)(?(DEFINE)(a(*THEN)b|a(*PRUNE)d))", b"ac"),
            (1, vec![0, 2, U, U], (0, 2))
        );
        assert_eq!(
            found(b"(?1)(?(DEFINE)(a(*THEN)b|ac))", b"ac"),
            (1, vec![0, 2, U, U], (0, 2))
        );
        assert_eq!(
            found(b"(a(*THEN)b|a)(?1)c", b"aac"),
            (2, vec![0, 3, 0, 1], (0, 3))
        );
        // A verb after the end of a call acts as usual.
        assert_eq!(
            rc(b"^(?:(?1)(*COMMIT)x|ac)(?(DEFINE)(a))", b"ac", 0),
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(rc(b"(a(*COMMIT)b|a)(?1)", b"aba", 0), PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn calls_that_loop_are_errors_like_in_the_original() {
        assert_eq!(rc(b"((?2))((?1))", b"a", 0), PCRE2_ERROR_RECURSELOOP);
        assert_eq!(rc(b"(a|(?1)b)", b"b", 0), PCRE2_ERROR_RECURSELOOP);
        assert_eq!(rc(b"^(a|(?=(?1))b)", b"b", 0), PCRE2_ERROR_RECURSELOOP);

        // Without the check the limits of the match stop the loop.
        let mut context = MatchContext::new();
        context.set_match_limit(1000);
        let mut data = MatchData::new(3);
        let unchecked = PCRE2_DISABLE_RECURSELOOP_CHECK;
        assert_eq!(
            run_with(
                b"((?2))((?1))",
                b"a",
                unchecked,
                0,
                &mut data,
                Some(&context)
            )
            .0,
            PCRE2_ERROR_MATCHLIMIT
        );
    }

    #[test]
    fn optimizations_of_the_start_skip_where_no_match_can_begin() {
        // The results are the ones of the original in testoutput1.
        let run = |pattern: &[u8], options: u32, subject: &[u8]| {
            let code = compile(pattern, options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, None);
            (
                rc,
                data.ovector().to_vec(),
                data.mark(&code).map(<[u8]>::to_vec),
            )
        };

        // (*COMMIT) acts only where the first code unit is.
        assert_eq!(run(b"(*COMMIT)ABC", 0, b"DEFABC"), (1, vec![3, 6], None));
        assert_eq!(
            run(b"(*COMMIT)ABC", PCRE2_NO_START_OPTIMIZE, b"DEFABC").0,
            PCRE2_ERROR_NOMATCH
        );

        // Without the required code unit the match does not run, and no
        // mark comes back.
        assert_eq!(
            run(b"(?=a(*MARK:A)b)..x", 0, b"abpq"),
            (PCRE2_ERROR_NOMATCH, vec![0, 0], None)
        );
        assert_eq!(
            run(b"(?=a(*MARK:A)b)..x", 0, b"abxy"),
            (1, vec![0, 3], Some(b"A".to_vec()))
        );

        // A caseless first code unit is found in either case.
        assert_eq!(run(b"(?i)b", 0, b"aaB").1, vec![2, 3]);
    }

    #[test]
    fn compiled_pattern_knows_where_a_match_can_start() {
        // The values come from the library of the original.
        let units = |pattern: &[u8], options: u32| {
            let re = compile(pattern, options, None).unwrap().header;
            let flags = re.flags
                & (PCRE2_FIRSTSET
                    | PCRE2_FIRSTCASELESS
                    | PCRE2_LASTSET
                    | PCRE2_LASTCASELESS
                    | PCRE2_STARTLINE);
            let first = (re.flags & PCRE2_FIRSTSET != 0).then_some(re.first_codeunit as u8);
            let last = (re.flags & PCRE2_LASTSET != 0).then_some(re.last_codeunit as u8);
            (flags, first, last, re.overall_options & PCRE2_ANCHORED != 0)
        };
        const F: u32 = PCRE2_FIRSTSET;
        const L: u32 = PCRE2_LASTSET;
        assert_eq!(units(b"abc", 0), (F | L, Some(b'a'), Some(b'c'), false));
        assert_eq!(units(b"a*b", 0), (L, None, Some(b'b'), false));
        assert_eq!(units(b"ab|ac", 0), (F, Some(b'a'), None, false));
        assert_eq!(units(b"(?=ab)c", 0), (F | L, Some(b'c'), Some(b'b'), false));
        assert_eq!(
            units(b"(?i:a)b", 0),
            (F | PCRE2_FIRSTCASELESS | L, Some(b'a'), Some(b'b'), false)
        );
        assert_eq!(units(b"(?=x)\\w", 0), (F, Some(b'x'), None, false));
        assert_eq!(units(b"^abc", 0), (F, Some(b'a'), None, true));
        assert_eq!(units(b"^a\\d+b", 0), (F | L, Some(b'a'), Some(b'b'), true));
        assert_eq!(units(b"(?m)^a|^b", 0), (PCRE2_STARTLINE, None, None, false));
        assert_eq!(
            units(b".*a", 0),
            (PCRE2_STARTLINE | L, None, Some(b'a'), false)
        );
        assert_eq!(units(b"(?s).*a", 0), (L, None, Some(b'a'), true));
        assert_eq!(
            units(b"(.*)a\\1", PCRE2_DOTALL),
            (L, None, Some(b'a'), false)
        );
        assert_eq!(units(b"(?s).*(*PRUNE)a", 0), (L, None, Some(b'a'), false));
        assert_eq!(units(b"a(*ACCEPT)b", 0), (F, Some(b'a'), None, false));
        assert_eq!(
            units(b"abc", PCRE2_NO_START_OPTIMIZE),
            (0, None, None, false)
        );
    }

    #[test]
    fn limits_apply_in_the_order_of_the_original() {
        let limited = |pattern: &[u8], subject: &[u8], match_limit, depth_limit, heap_limit| {
            let mut context = MatchContext::new();
            context.set_match_limit(match_limit);
            context.set_depth_limit(depth_limit);
            context.set_heap_limit(heap_limit);
            let code = compile(pattern, 0, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(&context));
            (rc, data.heapframes_size())
        };
        // The match limit is checked before the depth limit.
        assert_eq!(
            limited(b"(a)(b)(c)", b"abc", 4, 4, 1000).0,
            PCRE2_ERROR_MATCHLIMIT
        );
        assert_eq!(
            limited(b"(a)(b)(c)", b"abc", 5, 4, 1000).0,
            PCRE2_ERROR_DEPTHLIMIT
        );
        // The smaller of the limits of the pattern and of the context counts.
        assert_eq!(
            limited(b"(*LIMIT_MATCH=4)(a)(b)(c)", b"abc", 100, 100, 1000).0,
            PCRE2_ERROR_MATCHLIMIT
        );
        // The vector of frames grows up to the heap limit, in KiB.
        let groups = b"(a)".repeat(200);
        let subject = b"a".repeat(200);
        assert_eq!(
            limited(&groups, &subject, 1000, 1000, 654),
            (PCRE2_ERROR_HEAPLIMIT, 670_208)
        );
        assert_eq!(limited(&groups, &subject, 1000, 1000, 655), (201, 671_232));
        // The first vector has room for ten frames, unless the heap limit
        // is less than its size in whole KiB (pcre2_match.c, heap_limit).
        // Here ten frames of 2056 bytes are 20.08 KiB.
        let groups = [&b"(a)(?(DEFINE)"[..], &b"()".repeat(120), b")"].concat();
        assert_eq!(limited(&groups, b"a", 100, 100, 19), (2, 19_456));
        assert_eq!(limited(&groups, b"a", 100, 100, 20), (2, 20_560));
    }

    #[test]
    fn options_and_conventions_of_lines_match_like_the_original() {
        assert_eq!(rc(b"^a", b"a", PCRE2_NOTBOL), PCRE2_ERROR_NOMATCH);
        assert_eq!(rc(b"a$", b"a", PCRE2_NOTEOL), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"a$", b"a\n"), (1, vec![0, 1], (0, 1)));
        let code = compile(b"a$", PCRE2_DOLLAR_ENDONLY, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"a\n", 0, 0, &mut data, None),
            PCRE2_ERROR_NOMATCH
        );
        // A CRLF newline needs both of its characters.
        assert_eq!(rc(b"(*CRLF)(?m)^x", b"a\nx", 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(found(b"(*CRLF)(?m)^x", b"a\r\nx"), (1, vec![3, 4], (3, 4)));
        assert_eq!(
            rc(b"(*BSR_ANYCRLF)a\\Rb", b"a\x0bb", 0),
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(found(b"a\\Rb", b"a\x0bb"), (1, vec![0, 3], (0, 3)));
    }

    #[test]
    fn unicode_cases_and_characters_match_like_the_original() {
        let with = |pattern: &[u8], options: u32, subject: &[u8]| {
            let code = compile(pattern, options, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, None);
            (
                rc,
                data.ovector()[..2].to_vec(),
                (data.leftchar(), data.rightchar()),
            )
        };
        // UCP without UTF uses the other case of Unicode above 127.
        assert_eq!(
            with(b"(?i)\xe9", PCRE2_UCP, b"\xc9"),
            (1, vec![0, 1], (0, 1))
        );
        assert_eq!(
            with(b"(?i)[^\xe9]", PCRE2_UCP, b"\xc9").0,
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(
            with(b"(*sr:\\w\\w)", PCRE2_UTF, b"a\xce\xb1").0,
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(with(b"(*sr:..)", PCRE2_UTF, b"ab"), (1, vec![0, 2], (0, 2)));
        // A character that differs in its last byte counts as looked at.
        assert_eq!(
            with(b"(?:\\x{20ac}|)", PCRE2_UTF, "\u{20ad}".as_bytes()),
            (1, vec![0, 0], (0, 3))
        );
        // After \C a word boundary looks past the rest of the character.
        assert_eq!(
            with(b"\\C\\B", PCRE2_UTF, b"\xe2\x84\xaa"),
            (1, vec![0, 1], (0, 3))
        );
        // A lone NEL byte without the check of UTF must not end the match.
        let code = compile(b"(*ANY)$", PCRE2_UTF, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"\x85", 0, PCRE2_NO_UTF_CHECK, &mut data, None),
            1
        );
    }

    /// A match with compile options and match options. A failure has no
    /// offsets.
    fn found_as(pattern: &[u8], options: u32, subject: &[u8], match_options: u32) -> Found {
        let code = compile(pattern, options, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, subject, 0, match_options, &mut data, None);
        let pairs = match rc {
            PCRE2_ERROR_PARTIAL => 1,
            _ => usize::try_from(rc).unwrap_or(0),
        };
        if pairs == 0 {
            return (rc, Vec::new(), (0, 0));
        }
        (
            rc,
            data.ovector()[..2 * pairs].to_vec(),
            (data.leftchar(), data.rightchar()),
        )
    }

    #[test]
    fn a_lazy_newline_repeat_takes_a_crlf_whole() {
        // The results are the ones of the original.
        let found = found_as(br"a\R{0,1}?(?=b)", 0, b"a\r\nb", 0);
        assert_eq!(found, (1, vec![0, 3], (0, 4)));
        let found = found_as(br"a\R{0,1}?(?=b)", 0, b"a\n\nb", 0);
        assert_eq!(found.0, PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn a_repeat_that_just_reaches_the_end_is_complete() {
        // The results are the ones of the original.
        for pattern in [&br"a\C{0,2}"[..], b"(?s)a.{0,2}"] {
            let found = found_as(pattern, 0, b"abc", PCRE2_PARTIAL_HARD);
            assert_eq!(found, (1, vec![0, 3], (0, 3)), "{}", pattern.escape_ascii());
        }
        let found = found_as(br"a\C{0,3}", 0, b"abc", PCRE2_PARTIAL_HARD);
        assert_eq!(found, (PCRE2_ERROR_PARTIAL, vec![0, 3], (0, 3)));
    }

    #[test]
    fn a_newline_at_the_end_is_partial_where_the_match_can_go_on() {
        // The results are the ones of the original. A CR at the end can
        // start a CRLF, a LF cannot.
        for (pattern, subject, rc, ovector) in [
            (&br"\R{2}"[..], &b"\n\n"[..], 1, [0, 2]),
            (br"\R{2}x", b"\n\n", PCRE2_ERROR_PARTIAL, [0, 2]),
            (br"\R{2}", b"\r\n", PCRE2_ERROR_PARTIAL, [0, 2]),
            (br"(*CRLF)a.", b"xa\r", PCRE2_ERROR_PARTIAL, [1, 3]),
            (br"(*CRLF)a.{2}", b"ab\r", PCRE2_ERROR_PARTIAL, [0, 3]),
            (br"(*CRLF)(?:a.)*", b"aba\r", PCRE2_ERROR_PARTIAL, [0, 4]),
        ] {
            let (found, offsets, _) = found_as(pattern, 0, subject, PCRE2_PARTIAL_HARD);
            let name = pattern.escape_ascii();
            assert_eq!((found, &offsets[..]), (rc, &ovector[..]), "{name}");
        }
    }

    /// php-pcre: the starts of a multiline pattern without a first code
    /// unit, which a search for the newline finds, are the places after
    /// each newline, from every offset and under NOTBOL, in the subject and
    /// at its edges.
    #[test]
    fn a_start_line_search_finds_each_line() {
        let subjects: [&[u8]; 6] = [b"b\ncc\nxb\n\nb", b"\n\nb", b"cc", b"", b"\nb\n", b"xx\ncc"];
        for subject in subjects {
            for notbol in [0, PCRE2_NOTBOL] {
                let code = compile(br"^(?:b|cc)", PCRE2_MULTILINE, None).unwrap();
                assert!(code.real_code().flags & PCRE2_STARTLINE != 0);
                let mut data = MatchData::from_pattern(&code);
                for offset in 0..=subject.len() {
                    let rc = match_pattern(&code, subject, offset, notbol, &mut data, None);
                    let expected = (offset..subject.len()).find(|&p| {
                        let line_start = if p == 0 {
                            notbol == 0
                        } else {
                            subject[p - 1] == b'\n'
                        };
                        line_start && (subject[p] == b'b' || subject[p..].starts_with(b"cc"))
                    });
                    let what = format!(
                        "{:?} at {offset} notbol {notbol}",
                        String::from_utf8_lossy(subject)
                    );
                    match expected {
                        Some(p) => {
                            assert!(rc > 0, "{what}");
                            assert_eq!(data.ovector()[0], p, "{what}");
                        }
                        None => assert_eq!(rc, PCRE2_ERROR_NOMATCH, "{what}"),
                    }
                }
            }
        }
    }

    #[test]
    fn many_failed_starts_skip_only_what_cannot_match() {
        // The results are the ones of the original. A run of word
        // characters is skipped after a few tries, which must not skip the
        // `x!` of another branch.
        let found = found_as(br"\w+-|x!", 0, b"a.a.a.a.a.a.a.a.a.a.aax!", 0);
        assert_eq!(found, (1, vec![22, 24], (22, 24)));
        let subject = b"a-".repeat(13);
        let soft = PCRE2_PARTIAL_SOFT;
        let found = found_as(br"\w+!", 0, &[&subject[..], b"b!"].concat(), soft);
        assert_eq!(found, (1, vec![26, 28], (26, 28)));
        let found = found_as(br"\w+!", 0, &[&subject[..], b"b"].concat(), soft);
        assert_eq!(found, (PCRE2_ERROR_PARTIAL, vec![26, 27], (26, 27)));
    }

    #[test]
    fn conditions_on_names_and_failed_scans_match_like_the_original() {
        let nomatch = PCRE2_ERROR_NOMATCH;
        for (pattern, subject, rc, pairs) in [
            // php-pcre: the cases of a failed scan of a substring are left
            // out, as the 10.44 parser refuses (*scs:).
            // A name of two groups looks at its own groups alone.
            (
                &br"(?J)(?<n>a)?(?<n>b)?(?<z>c)(?(<n>)x|y)"[..],
                &b"cy"[..],
                4,
                &[0, 2][..],
            ),
            (
                br"(?J)(?<n>a)?(?<n>b)?(?<z>c)(?(<n>)x|y)",
                b"bcx",
                4,
                &[0, 3],
            ),
            (br"(?J)(?<n>a)(?<n>b)?(?(R&n)x|y)", b"ay", 2, &[0, 2]),
            // So does a reference to it, with and without case.
            (
                br"(?J)(?:(?<n>a)|(?<n>b))?(?<z>c)\k<n>",
                b"cc",
                nomatch,
                &[],
            ),
            (
                br"(?iJ)(?:(?<n>a)|(?<n>b))?(?<z>c)\k<n>",
                b"cc",
                nomatch,
                &[],
            ),
            (br"(?J)(?:(?<n>a)|(?<n>b))?(?<z>c)\k<n>", b"bcb", 4, &[0, 3]),
            (
                br"(?iJ)(?:(?<n>a)|(?<n>b))?(?<z>c)\k<n>",
                b"bcB",
                4,
                &[0, 3],
            ),
            (
                br"(?J)(?:(?<n>a)|(?<n>b))?(c(?(R&n)x|y))(?3)",
                b"cycy",
                4,
                &[0, 4],
            ),
            (
                br"(?J)(?:(?<n>a)|(?<n>b))?(c(?(R&n)x|y))(?3)",
                b"cycx",
                nomatch,
                &[],
            ),
        ] {
            let found = found_as(pattern, 0, subject, 0);
            let name = pattern.escape_ascii();
            assert_eq!(found.0, rc, "{name}");
            if rc > 0 {
                assert_eq!(found.1[..2], pairs[..], "{name}");
            }
        }
    }

    #[test]
    fn utf_classes_of_a_bitmap_stop_at_their_greatest_count() {
        // The results are the ones of the original.
        for (pattern, subject, end) in [
            (&br"^[ab]{1,3}+"[..], &b"aaaaa"[..], 3),
            (br"^[ab]{1,3}", b"aaaaa", 3),
            (br"^[^c]{2,4}+", b"aaaaa", 4),
            (br"^[^c]{2,4}+", b"ab\xc3\xa9ab", 5),
        ] {
            let found = found_as(pattern, PCRE2_UTF, subject, 0);
            assert_eq!(found.0, 1, "{}", pattern.escape_ascii());
            assert_eq!(found.1, [0, end], "{}", pattern.escape_ascii());
        }
    }

    #[test]
    fn characters_and_references_keep_to_their_case() {
        // The results are the ones of the original. Without UTF the default
        // tables have no other case above 127.
        let nomatch = PCRE2_ERROR_NOMATCH;
        for (pattern, options, subject, rc, pairs) in [
            (
                &b"\xc3\xa9+"[..],
                PCRE2_UTF,
                &b"\xc3\xa9\xc3\x89"[..],
                1,
                &[0, 2][..],
            ),
            (
                b"(\xc3\xa9{1,3}?)\xc3\x89",
                PCRE2_UTF,
                b"\xc3\xa9\xc3\x89",
                2,
                &[0, 4],
            ),
            (
                b"(\xc3\xa9{1,3})$",
                PCRE2_UTF,
                b"\xc3\xa9\xc3\x89",
                nomatch,
                &[],
            ),
            (b"(?i)\xe9+", 0, b"\xe9\xc9", 1, &[0, 1]),
            (b"(?i)(\xe9{1,3}?)$", 0, b"\xe9\xc9", nomatch, &[]),
            (b"(?i)(\xe9{1,3})$", 0, b"\xe9\xc9", nomatch, &[]),
            (br"(?i)(\xe9)\1", 0, b"\xe9\xc9", nomatch, &[]),
            (br"(?i)(\xe9)\1", 0, b"\xe9\xe9", 2, &[0, 2]),
            (br"(?i)(a)\1", 0, b"aA", 2, &[0, 2]),
        ] {
            let found = found_as(pattern, options, subject, 0);
            let name = pattern.escape_ascii();
            assert_eq!(found.0, rc, "{name}");
            if rc > 0 {
                assert_eq!(found.1[..2], pairs[..], "{name}");
            }
        }
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses lists of groups after calls (newer than 10.44)"]
    fn a_call_gives_back_the_groups_of_its_list_alone() {
        // The results are the ones of the original.
        let define = br"^(?1(2,3))(?(DEFINE)(a(x)?b(y)?c))";
        assert_eq!(found_as(define, 0, b"abc", 0), (1, vec![0, 3], (0, 3)));
        assert_eq!(
            found_as(define, 0, b"axbc", 0),
            (3, vec![0, 4, U, U, 1, 2], (0, 4))
        );
        let found = found_as(br"^((.)(.))(?1(2))", 0, b"abcd", 0);
        assert_eq!(found, (4, vec![0, 4, 0, 2, 2, 3, 1, 2], (0, 4)));
    }

    #[test]
    fn groups_that_a_match_left_unset_are_unset_in_a_reused_block() {
        let code = compile(b"(a)(b)?|(c)", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(match_pattern(&code, b"ab", 0, 0, &mut data, None), 3);
        assert_eq!(match_pattern(&code, b"a", 0, 0, &mut data, None), 2);
        assert_eq!(data.ovector()[2..], [0, 1, U, U, U, U]);
        assert_eq!(match_pattern(&code, b"c", 0, 0, &mut data, None), 4);
        assert_eq!(match_pattern(&code, b"ab", 0, 0, &mut data, None), 3);
        assert_eq!(data.ovector()[..], [0, 2, 0, 1, 1, 2, U, U]);
    }

    #[test]
    fn utf_matches_at_an_offset_look_back_to_the_subject_start() {
        // php-pcre: a newline of the types ANY and ANYCRLF before the
        // offset starts a line, and the Regional Indicators before it are
        // counted, although the check of the UTF starts at the offset. The
        // results are the ones of the original.
        let at = |pattern: &[u8], subject: &[u8], offset| {
            let code = compile(pattern, PCRE2_UTF, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, offset, 0, &mut data, None);
            (rc, data.ovector()[..2].to_vec())
        };
        let lines = "ab\ncé".as_bytes();
        assert_eq!(at(b"(*ANYCRLF)(?m)^.+$", lines, 3), (1, vec![3, 6]));
        let lines = "ab\r\ncé".as_bytes();
        assert_eq!(at(b"(*ANY)(?m)^.+$", lines, 4), (1, vec![4, 7]));
        assert_eq!(at(b"(*ANYCRLF)(?m)^c", b"ab\rc", 3), (1, vec![3, 4]));
        assert_eq!(at(b"(*ANY)(?m)^c", b"ab\r\nxc\x0bc", 4), (1, vec![7, 8]));
        let flags = "\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{1f1e9}".as_bytes();
        assert_eq!(at(br"\X", flags, 4), (1, vec![4, 8]));
        assert_eq!(at(br"\X", flags, 8), (1, vec![8, 16]));
        assert_eq!(at(br"\X+", flags, 4), (1, vec![4, 16]));
        assert_eq!(at(br"\X{2}", flags, 4), (1, vec![4, 16]));
        assert_eq!(at(br"\X.", flags, 4), (1, vec![4, 12]));
    }

    #[test]
    fn edges_of_fragments_and_lines_match_like_the_original() {
        // A fragment between two invalid characters has neither the start
        // nor the end of the subject. A start of a line after a CR at the
        // end of the subject is no start. The results are the ones of the
        // original.
        let invalid = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        for pattern in [&b"^a"[..], b"a$", b"(?m)^a", b"(?m)a$", br"a\z", br"\Aa"] {
            let found = found_as(pattern, invalid, b"\xffa\xffb", 0);
            assert_eq!(found.0, PCRE2_ERROR_NOMATCH, "{}", pattern.escape_ascii());
        }
        for (pattern, subject) in [
            (&b"(*ANYCRLF)(?m)^x?"[..], &b"\r"[..]),
            (b"(*ANYCRLF)(?m)^x?", b"a\r"),
            (b"(*ANY)(?m)^x?", b"\r"),
            (b"(*ANYCRLF)(?m)^x?", b"\r\n"),
        ] {
            let found = found_as(pattern, 0, subject, PCRE2_NOTBOL);
            assert_eq!(found.0, PCRE2_ERROR_NOMATCH, "{}", pattern.escape_ascii());
        }
    }

    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn class_repeats_backed_off_to_the_start_look_at_what_the_original_does() {
        // The last try of a maximizing class repeat is at its start, which
        // counts as looked at.
        let pattern = |class: &str| format!("(b)(?=(aa{class}+(*scs:(1)(*FAIL))|\\w))a");
        for (class, options) in [
            ("[ab]", 0),
            ("[ab]", PCRE2_NO_AUTO_POSSESS),
            ("[ab]", PCRE2_UTF),
            ("[ab\\x{100}]", PCRE2_UTF),
            ("[ab[:digit:]--[3]]", PCRE2_ALT_EXTENDED_CLASS),
            ("[ab[:digit:]--[3]]", PCRE2_ALT_EXTENDED_CLASS | PCRE2_UTF),
        ] {
            let found = found_as(pattern(class).as_bytes(), options, b"bbcbaaacbba", 0);
            assert_eq!(
                found,
                (3, vec![3, 5, 3, 4, 4, 5], (3, 7)),
                "{class} {options:#x}"
            );
        }
    }

    #[test]
    fn groups_that_end_before_they_start_do_not_break_the_match() {
        // After \C in UTF mode \X+ backs off to the start of U+2028, so
        // group 1 ends before it starts, as in the original.
        let separator = b"\xe2\x80\xa8";
        let found = found_as(b"\\C(\\X+)(?=\\x{2028})", PCRE2_UTF, separator, 0);
        assert_eq!((found.0, &found.1[2..]), (2, &[1, 0][..]));

        // A reference to such a group matches nothing, or as empty without
        // case. A repeat of it has nothing to give back.
        let reference = |pattern: &[u8], subject: &[u8]| found_as(pattern, PCRE2_UTF, subject, 0).0;
        assert_eq!(reference(b"\\C(\\X+)(?=\\x{2028})\\1", separator), -1);
        let subject = b"a\xe2\x80\xa8";
        assert_eq!(reference(b"a\\C(\\X+)(?=\\x{2028})\\1*\\1", subject), -1);
        assert_eq!(reference(b"a\\C(\\X+)(?=\\x{2028})\\1*(?=a)", subject), -1);
        let caseless = PCRE2_UTF | PCRE2_CASELESS;
        assert_eq!(
            found_as(b"a\\C(\\X+)(?=\\x{2028})\\1*", caseless, subject, 0).0,
            2
        );
        assert_eq!(
            found_as(b"a\\C(\\X+)(?=\\x{2028})\\1*(?=a)", caseless, subject, 0).0,
            -1
        );

        // A script run over such a part checks nothing, as in the original.
        assert_eq!(reference(b"\\C(*sr:\\X+)(?=\\x{2028})", separator), 1);
    }

    /// A scanned substring that `\C` ended inside a character. The character
    /// before its end is read whole, so the next item starts past the end.
    #[test]
    #[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
    fn items_after_the_cut_end_of_a_substring_do_not_panic() {
        let cut = "a\u{436}".as_bytes();
        let more = "a\u{436}b".as_bytes();
        let again = "a\u{436}a\u{436}".as_bytes();
        let cases: [(&[u8], &[u8], i32); 7] = [
            (b"(a\\C)(*scs:(1)a[^x]b)", cut, -1),
            (b"(a\\C)(*scs:(1)a[^x]b)", more, 2),
            (b"(a\\C)(*scs:(1)a[^x]\\x{436})", more, -1),
            (b"(a\\C)(*scs:(1)a[^x]\\1)", cut, -1),
            (b"(a\\C)(*scs:(1)a[^x]\\1)", more, -1),
            (b"(a\\C)(*scs:(1)a[^x]\\1)", again, 2),
            (b"(a\\C)(*scs:(1)a[^x]b{1,3}?)", cut, -1),
        ];
        for (pattern, subject, rc) in cases {
            let found = found_as(pattern, PCRE2_UTF, subject, 0).0;
            assert_eq!(found, rc, "{}", pattern.escape_ascii());
        }
    }

    #[test]
    fn repeats_after_a_split_character_do_not_back_off_past_their_start() {
        for repeat in [
            "[^a]+",
            "(?i:[^a]+)",
            "[^\\x{100}]+",
            "[\\P{L}^\\p{N}]+",
            "\\P{L}+",
            "\\D+",
            ".+",
            "\\x{80}*.*",
        ] {
            let pattern = format!("\\C({repeat})(?=\\x{{2028}})");
            let found = found_as(pattern.as_bytes(), PCRE2_UTF, b"\xe2\x80\xa8", 0);
            assert_eq!(found.0, -1, "{repeat}");
        }
        // \C itself gives back and takes one code unit at a time.
        for repeat in ["\\C+", "\\C+?", "\\C{1,3}"] {
            let pattern = format!("\\A({repeat})\\C\\z");
            let found = found_as(pattern.as_bytes(), PCRE2_UTF, b"\xe2\x80\xa8", 0);
            assert_eq!(found.1, [0, 3, 0, 2], "{repeat}");
        }
    }

    #[test]
    fn repeats_of_properties_and_clusters_match_like_the_original() {
        assert_eq!(
            found_as(
                b"\\p{L}+\\p{Ll}",
                PCRE2_UTF,
                b"1\xc3\x89\xc3\xa9\xc3\xa8 2",
                0
            ),
            (1, vec![1, 7], (1, 8))
        );
        assert_eq!(
            found_as(
                b"\\p{Lu}{2}\\d",
                PCRE2_UTF,
                b"\xc3\x89\xc3\x89x\xc3\x89\xc3\x891",
                0
            ),
            (1, vec![5, 10], (5, 10))
        );
        assert_eq!(
            found_as(b"\\p{L}*?\\d", PCRE2_UTF, b"\xc3\xa9a1", 0),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\P{L}{1,2}?b", PCRE2_UTF, b"\xe2\x82\xac\xe2\x82\xacb", 0),
            (1, vec![0, 7], (0, 7))
        );
        assert_eq!(
            found_as(b"\\P{Nd}++\\d", PCRE2_UTF, b"ab1", 0),
            (1, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"^\\p{L}{3}", PCRE2_UTF, b"ab1", 0),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(
                b"(\\p{Greek}*)(\\p{Greek}{2})",
                PCRE2_UTF,
                b"\xce\xb1\xce\xb2\xce\xb3\xce\xb4x",
                0
            ),
            (3, vec![0, 8, 0, 4, 4, 8], (0, 9))
        );
        assert_eq!(
            found_as(
                b"\\p{Han}+?\\p{scx:Han}",
                PCRE2_UTF,
                b"\xe4\xb8\x80\xe4\xb8\x81\xe3\x80\x81",
                0
            ),
            (1, vec![0, 6], (0, 6))
        );
        assert_eq!(
            found_as(
                b"\\p{Xan}+\\p{Xsp}*\\p{Xwd}{2,}",
                PCRE2_UTF,
                b"ab1  c_d!",
                0
            ),
            (1, vec![0, 8], (0, 8))
        );
        assert_eq!(
            found_as(
                b"\\p{Bidi_Class:AL}+|\\p{Alphabetic}+?",
                PCRE2_UTF,
                b"\xd8\xa7\xd8\xa8a",
                0
            ),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\w+\\W", PCRE2_UCP, b"a\xe9\xe8 ", 0),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\w+?\\s+\\d*", PCRE2_UCP, b"\xe9\xe8\xa0\xa01", 0),
            (1, vec![0, 5], (0, 5))
        );
        assert_eq!(
            found_as(b"(?i)k+?K\\x{212a}", PCRE2_UTF, b"kK\xe2\x84\xaak", 0),
            (1, vec![0, 5], (0, 5))
        );
        assert_eq!(
            found_as(b"\\p{L}+", PCRE2_UTF, b"ab", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\p{L}{3}", PCRE2_UTF, b"ab", PCRE2_PARTIAL_SOFT),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\p{L}+?1", PCRE2_UTF, b"ab", PCRE2_PARTIAL_SOFT),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"^\\X+e\\x{301}", PCRE2_UTF, b"e\xcc\x81e\xcc\x81x", 0),
            (1, vec![0, 6], (0, 7))
        );
        assert_eq!(
            found_as(b"\\X{2}", PCRE2_UTF, b"a\xcc\x81\xcc\x82b\xcc\x83c", 0),
            (1, vec![0, 8], (0, 8))
        );
        assert_eq!(
            found_as(b"\\X*?c", PCRE2_UTF, b"a\xcc\x81b\xcc\x83c", 0),
            (1, vec![0, 7], (0, 7))
        );
        assert_eq!(
            found_as(b"\\X++\\x{303}", PCRE2_UTF, b"a\xcc\x81b\xcc\x83", 0),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(
                b"(\\X+)(\\X)",
                PCRE2_UTF,
                b"\xf0\x9f\x87\xa6\xf0\x9f\x87\xa7\xf0\x9f\x87\xa8\xf0\x9f\x87\xa9\r\n",
                0
            ),
            (3, vec![0, 18, 0, 16, 16, 18], (0, 18))
        );
        assert_eq!(
            found_as(b"\\X+\\r", 0, b"a\r\n\r\n", 0),
            (1, vec![0, 4], (0, 5))
        );
        assert_eq!(
            found_as(b"\\X{3}", PCRE2_UTF, b"a\xcc\x81b", PCRE2_PARTIAL_SOFT),
            (-2, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\X+", PCRE2_UTF, b"a\xcc\x81b", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\X+?z", PCRE2_UTF, b"a\xcc\x81b", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 4], (0, 4))
        );
        // A run at the end of the subject is a partial match.
        assert_eq!(
            found_as(b"a\\X*", PCRE2_UTF, b"a", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 1], (0, 1))
        );
        assert_eq!(
            found_as(b"a\\p{L}*", PCRE2_UTF, b"a", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 1], (0, 1))
        );
        // A greedy repeat gives back all that it took.
        assert_eq!(
            found_as(b"(\\X*)\\X", PCRE2_UTF, b"a", 0),
            (2, vec![0, 1, 0, 0], (0, 1))
        );
        assert_eq!(
            found_as(b"(\\p{L}*)\\p{L}", PCRE2_UTF, b"\xc3\xa9", 0),
            (2, vec![0, 2, 0, 0], (0, 2))
        );
    }

    #[test]
    fn repeats_of_character_types_in_utf_mode_match_like_the_original() {
        assert_eq!(
            found_as(b"\\d+\\d", PCRE2_UTF, b"\xc3\xa9123\xc3\xa9", 0),
            (1, vec![2, 5], (2, 7))
        );
        assert_eq!(
            found_as(b"\\D{2}\\d", PCRE2_UTF, b"a1\xc3\xa9\xe2\x82\xac2", 0),
            (1, vec![2, 8], (2, 8))
        );
        assert_eq!(
            found_as(b"(?:\\D{2}|.)\\d", PCRE2_UTF, b"\xc3\xa91", 0),
            (1, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"\\w+?\\W", PCRE2_UTF, b"ab\xc3\xa9", 0),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\W{2}\\w", PCRE2_UTF, b"\xc3\xa9\xe2\x82\xaca", 0),
            (1, vec![0, 6], (0, 6))
        );
        assert_eq!(
            found_as(b"(?:\\W{2}|\\S{2}|.)", PCRE2_UTF, b"\xe2\x82\xaca", 0),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\S+\\s", PCRE2_UTF, b"a\xc3\xa9\xe2\x82\xac b", 0),
            (1, vec![0, 7], (0, 7))
        );
        assert_eq!(
            found_as(b"\\s{2}\\S*?\\s", PCRE2_UTF, b"  \xc3\xa9\xc3\xa8 ", 0),
            (1, vec![0, 7], (0, 7))
        );
        assert_eq!(
            found_as(b"(?:\\d{2}|\\s{2}|\\w{2}|.)", PCRE2_UTF, b"1\xc3\xa9", 0),
            (1, vec![0, 1], (0, 1))
        );
        assert_eq!(
            found_as(
                b".{2,3}",
                PCRE2_UTF,
                b"\xc3\xa9\xe2\x82\xac\xf0\x9f\x98\x80\xc3\xa9",
                0
            ),
            (1, vec![0, 9], (0, 9))
        );
        assert_eq!(
            found_as(b".+?b", PCRE2_UTF, b"\xc3\xa9\xc3\xa8b", 0),
            (1, vec![0, 5], (0, 5))
        );
        assert_eq!(
            found_as(b"a.*c", PCRE2_UTF, b"a\xc3\xa9c\xc3\xa9c\nc", 0),
            (1, vec![0, 7], (0, 8))
        );
        assert_eq!(
            found_as(b".{3}", PCRE2_UTF, b"\xc3\xa9\n\xc3\xa9\xc3\xa8\xc3\xaa", 0),
            (1, vec![3, 9], (3, 9))
        );
        assert_eq!(
            found_as(b"(?s).{3}", PCRE2_UTF, b"\xc3\xa9\n\xe2\x82\xac", 0),
            (1, vec![0, 6], (0, 6))
        );
        assert_eq!(
            found_as(
                b"(?s).*\\x{e9}",
                PCRE2_UTF,
                b"\xc3\xa9\n\xe2\x82\xac\xc3\xa9\xc3\xa8",
                0
            ),
            (1, vec![0, 8], (0, 10))
        );
        assert_eq!(
            found_as(
                b"(?s).{2,4}?\\x{e8}",
                PCRE2_UTF,
                b"\xc3\xa9\n\xe2\x82\xac\xc3\xa9\xc3\xa8",
                0
            ),
            (1, vec![0, 10], (0, 10))
        );
        assert_eq!(
            found_as(
                b"(?s).{1,2}\\x{20ac}",
                PCRE2_UTF,
                b"\xc3\xa9\xe2\x82\xac\xe2\x82\xacx",
                0
            ),
            (1, vec![0, 8], (0, 8))
        );
        assert_eq!(
            found_as(b"\\C{2}", PCRE2_UTF, b"\xe2\x82\xac", 0),
            (1, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\C+?\\x{ac}", PCRE2_UTF, b"ab\xc2\xac", 0),
            (1, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"(\\C{2,})\\C", PCRE2_UTF, b"\xc3\xa9\xc3\xa8", 0),
            (2, vec![0, 4, 0, 3], (0, 4))
        );
        assert_eq!(
            found_as(b"\\C*+a", PCRE2_UTF, b"\xc3\xa9", 0),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(b"\\R{2}", PCRE2_UTF, b"a\r\n\xe2\x80\xa8b", 0),
            (1, vec![1, 6], (1, 6))
        );
        assert_eq!(
            found_as(b"\\R+\\n", PCRE2_UTF, b"\xc2\x85\r\n\r\n", 0),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(b"\\R*?x", PCRE2_UTF, b"\xe2\x80\xa9\xe2\x80\xa8\rx", 0),
            (1, vec![0, 8], (0, 8))
        );
        assert_eq!(
            found_as(b"(*BSR_ANYCRLF)\\R+", PCRE2_UTF, b"\r\n\n\xe2\x80\xa8", 0),
            (1, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(
                b"\\h+\\H",
                PCRE2_UTF,
                b"\xc2\xa0\xe2\x80\x83 \xe3\x80\x80x",
                0
            ),
            (1, vec![0, 10], (0, 10))
        );
        assert_eq!(
            found_as(
                b"\\H{2}\\h+?\\H",
                PCRE2_UTF,
                b"\xc3\xa9\xe2\x82\xac\xe1\x9a\x80\xc2\xa0a",
                0
            ),
            (1, vec![0, 11], (0, 11))
        );
        assert_eq!(
            found_as(
                b"\\v+?\\V{2}",
                PCRE2_UTF,
                b"\xe2\x80\xa8\xc2\x85\xc3\xa9\xe2\x80\xa9a",
                0
            ),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(b"\\V+\\v*", PCRE2_UTF, b"\xc3\xa9a\xe2\x80\xa8\n", 0),
            (1, vec![0, 7], (0, 7))
        );
        assert_eq!(
            found_as(b"\\N+", PCRE2_UTF, b"\xc3\xa9\xc3\xa8\r\n", 0),
            (1, vec![0, 5], (0, 5))
        );
        assert_eq!(
            found_as(b"\\h{2}|\\v{2}|\\H{2}|\\V{2}", PCRE2_UTF, b" \n\xc3\xa9", 0),
            (1, vec![1, 4], (1, 4))
        );
        assert_eq!(
            found_as(b".{3}", PCRE2_UTF, b"\xc3\xa9\xc3\xa8", PCRE2_PARTIAL_SOFT),
            (-2, vec![0, 4], (0, 4))
        );
        assert_eq!(
            found_as(b"\\d+", PCRE2_UTF, b"12", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\w+?!", PCRE2_UTF, b"ab", PCRE2_PARTIAL_SOFT),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"(*CRLF).+", PCRE2_UTF, b"\xc3\xa9\r", PCRE2_PARTIAL_SOFT),
            (1, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"(*CRLF).{2}", PCRE2_UTF, b"\xc3\xa9\r", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"(*CRLF).+?x", PCRE2_UTF, b"\xc3\xa9\r", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"\\R+", PCRE2_UTF, b"\n\r", PCRE2_PARTIAL_HARD),
            (1, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\R{2}", PCRE2_UTF, b"\n\r", PCRE2_PARTIAL_SOFT),
            (1, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"\\C{3}", PCRE2_UTF, b"\xc3\xa9", PCRE2_PARTIAL_SOFT),
            (-1, vec![], (0, 0))
        );
        assert_eq!(
            found_as(b"\\C{1,3}", PCRE2_UTF, b"\xc3\xa9", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"(?s).*", PCRE2_UTF, b"\xc3\xa9", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(b"(?s).{1,4}", PCRE2_UTF, b"\xc3\xa9", PCRE2_PARTIAL_SOFT),
            (1, vec![0, 2], (0, 2))
        );
        assert_eq!(
            found_as(
                b"\\S{2,}?x",
                PCRE2_UTF,
                b"\xc3\xa9\xc3\xa8",
                PCRE2_PARTIAL_SOFT
            ),
            (-2, vec![0, 4], (0, 4))
        );
        // A digit that fails the least count of a negated type counts as
        // looked at.
        assert_eq!(
            found_as(b"(?:\\D{2}|\\x{e9})", PCRE2_UTF, b"\xc3\xa91", 0),
            (1, vec![0, 2], (0, 3))
        );
        // The least count of code units fails without a partial match.
        assert_eq!(
            found_as(b"a\\C{3}", PCRE2_UTF, b"a\xc3\xa9", PCRE2_PARTIAL_SOFT),
            (-1, vec![], (0, 0))
        );
        // A lazy repeat that takes a CR at the end may be in a CRLF.
        assert_eq!(
            found_as(
                b"(*CRLF).+?(?<=\\r)",
                PCRE2_UTF,
                b"\xc3\xa9\r",
                PCRE2_PARTIAL_HARD
            ),
            (-2, vec![0, 3], (0, 3))
        );
        assert_eq!(
            found_as(b"(*CRLF).+?(?<=\\r)", 0, b"a\r", PCRE2_PARTIAL_HARD),
            (-2, vec![0, 2], (0, 2))
        );
    }

    #[test]
    fn callouts_see_the_match_and_can_end_it() {
        use std::sync::{Arc, Mutex};
        // Each callout notes its number, position, start and string. It
        // gives what a table says for its number.
        let run = |pattern: &[u8], subject: &[u8], results: &'static [(u32, i32)]| {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let notes = Arc::clone(&seen);
            let mut context = MatchContext::new();
            context.set_callout(Some(Arc::new(move |cb: &callout::CalloutBlock| {
                let string = cb.callout_string.map(<[u8]>::to_vec);
                notes.lock().unwrap().push((
                    cb.callout_number,
                    cb.current_position,
                    cb.start_match,
                    string,
                ));
                results
                    .iter()
                    .find(|&&(number, _)| number == cb.callout_number)
                    .map_or(0, |&(_, rc)| rc)
            })));
            let code = compile(pattern, PCRE2_NO_START_OPTIMIZE, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(&context));
            let seen = seen.lock().unwrap().clone();
            (rc, seen)
        };
        assert_eq!(
            run(b"a(?C1)b(?C{x})y", b"aby", &[]),
            (1, vec![(1, 1, 0, None), (0, 2, 0, Some(b"x".to_vec()))])
        );
        // A positive result fails at the callout, so the match moves on.
        assert_eq!(
            run(b"a(?C1)", b"aa", &[(1, 1)]),
            (PCRE2_ERROR_NOMATCH, vec![(1, 1, 0, None), (1, 2, 1, None)])
        );
        // A negative result ends the match with it.
        assert_eq!(
            run(b"a(?C2)", b"aa", &[(2, PCRE2_ERROR_CALLOUT)]).0,
            PCRE2_ERROR_CALLOUT
        );
        // A callout before a condition runs before it.
        assert_eq!(run(b"(?(?C3)(?=a)a|b)", b"b", &[]).1, vec![(3, 0, 0, None)]);
        // Its result fails the condition or ends the match.
        assert_eq!(
            run(b"(?(?C3)(?=a)a|b)", b"b", &[(3, 1)]).0,
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(
            run(b"(?(?C3)(?=a)a|b)", b"b", &[(3, PCRE2_ERROR_CALLOUT)]).0,
            PCRE2_ERROR_CALLOUT
        );
        // The codes of the matcher itself are reserved, and a callout that
        // gives one ends the match with PCRE2_ERROR_CALLOUT.
        let accepted: &[u8] = b"(?=a(*ACCEPT))(a)(?=(?C1)b)";
        for results in [
            &[(1, MATCH_ACCEPT)],
            &[(1, MATCH_KETRPOS)],
            &[(1, PCRE2_ERROR_PARTIAL)],
            &[(1, -50)],
        ] {
            assert_eq!(run(accepted, b"ab", results).0, PCRE2_ERROR_CALLOUT);
        }
        // An error of the application passes through.
        assert_eq!(
            run(b"a(?C1)", b"a", &[(1, PCRE2_ERROR_CALLOUT_MAX)]).0,
            PCRE2_ERROR_CALLOUT_MAX
        );
        assert_eq!(run(b"a(?C1)", b"a", &[(1, i32::MIN)]).0, i32::MIN);
        // PCRE2_ERROR_NOMATCH ends the match at once, without trying the
        // later start positions and without a partial match.
        assert_eq!(
            run(b"a(?C1)b", b"aab", &[(1, PCRE2_ERROR_NOMATCH)]),
            (PCRE2_ERROR_NOMATCH, vec![(1, 1, 0, None)])
        );
    }

    #[test]
    #[cfg_attr(
        not(target_pointer_width = "64"),
        ignore = "sizes of the 64-bit original"
    )]
    fn a_match_takes_the_memory_of_the_original() {
        use crate::memory::tests::Recorder;
        // The traces are those of the original in tests/original_memory.txt,
        // without the request for the block of results.
        let fresh = |code: &Code, memory: &Recorder| {
            let data = MatchData::from_pattern_in(code, memory.clone()).unwrap();
            memory.take();
            data
        };
        let memory = Recorder::default();
        let abc = compile(b"abc", 0, None).unwrap();
        let mut data = fresh(&abc, &memory);
        let run = |code: &Code, subject: &[u8], options, data: &mut MatchData<u8, Recorder>| {
            let rc = match_in(code, subject, 0, options, &MatchSettings::default(), data);
            (memory.take(), rc)
        };
        let copy = PCRE2_COPY_MATCHED_SUBJECT;
        assert_eq!(run(&abc, b"abc", 0, &mut data), ("-null +20480".into(), 1));
        assert_eq!(run(&abc, b"abc", 0, &mut data), ("".into(), 1));
        assert_eq!(run(&abc, b"abc", copy, &mut data), ("+4".into(), 1));
        assert_eq!(run(&abc, b"abc", copy, &mut data), ("-4 +4".into(), 1));
        assert_eq!(run(&abc, b"abc", 0, &mut data), ("-4".into(), 1));
        assert_eq!(run(&abc, b"xyz", copy, &mut data), ("".into(), -1));
        assert_eq!(run(&abc, b"", copy, &mut data), ("".into(), -1));

        let star = compile(b"a*", 0, None).unwrap();
        assert_eq!(run(&star, b"", copy, &mut data), ("+1".into(), 1));
        assert_eq!(run(&abc, b"abc", 0, &mut data), ("-1".into(), 1));

        // The buffer of frames doubles and the old one goes back after the
        // new one is there.
        let looped = compile(b"(?:a|b)+c", 0, None).unwrap();
        let subject = [b"ab".repeat(3000), b"c".to_vec()].concat();
        let mut data = fresh(&looped, &memory);
        assert_eq!(
            run(&looped, &subject, 0, &mut data),
            (
                "-null +20480 +40960 -20480 +81920 -40960 +163840 -81920 +327680 -163840 +655360 -327680 +1310720 -655360"
                    .into(),
                1
            )
        );
        drop(data);
        assert_eq!(memory.take(), "-1310720 -136");

        let groups = compile("(a)".repeat(300).as_bytes(), 0, None).unwrap();
        let mut data = fresh(&groups, &memory);
        assert_eq!(
            run(&groups, &[b'a'; 300], 0, &mut data),
            (
                "-null +49200 +98400 -49200 +196800 -98400 +393600 -196800 +787200 -393600 +1574400 -787200"
                    .into(),
                301
            )
        );

        // A heap limit stops the growth, and below one buffer it makes the
        // first buffer smaller.
        let mut context = MatchContext::new();
        for (limit, trace) in [
            (
                100,
                "-null +20480 +40960 -20480 +81920 -40960 +102400 -81920",
            ),
            (10, "-null +10240"),
            (0, ""),
        ] {
            context.set_heap_limit(limit);
            let mut data = fresh(&looped, &memory);
            let rc = match_in(&looped, &subject, 0, 0, &context.settings(), &mut data);
            assert_eq!((memory.take().as_str(), rc), (trace, PCRE2_ERROR_HEAPLIMIT));
        }

        // A request that fails ends the match.
        for (budget, trace) in [
            (0, "-null +20480!"),
            (1, "-null +20480 +40960!"),
            (2, "-null +20480 +40960 -20480 +81920!"),
        ] {
            let memory = Recorder {
                budget: Some(budget + 1),
                ..Recorder::default()
            };
            let mut data = fresh(&looped, &memory);
            let rc = match_in(
                &looped,
                &subject,
                0,
                0,
                &MatchSettings::default(),
                &mut data,
            );
            assert_eq!((memory.take().as_str(), rc), (trace, PCRE2_ERROR_NOMEMORY));
        }
    }

    /// What a match leaves in its block of results.
    fn left(data: &MatchData, code: &Code) -> (i32, Vec<usize>, [usize; 3], Option<Vec<u8>>) {
        (
            data.rc(),
            data.ovector().to_vec(),
            [data.startchar(), data.leftchar(), data.rightchar()],
            data.mark(code).map(<[u8]>::to_vec),
        )
    }

    #[test]
    fn prepared_parts_serve_every_match_of_their_pattern() {
        const I: u32 = PCRE2_CASELESS;
        const M: u32 = PCRE2_MULTILINE;
        const UTF: u32 = PCRE2_UTF;
        // The patterns differ in what the start of a match knows: a first
        // code unit in one or two cases, a map of the first code units, the
        // start of a line, a code unit that a match must have, an anchor,
        // the first look and the form of the newline.
        let cases: &[(u32, &[u8], &[u8])] = &[
            (0, b"a", b"banana"),
            (I, b"a", b"bAnana"),
            (I, b"\xe9", b"\xc9 \xe9 e"),
            (I | PCRE2_UCP, b"\xe9", b"\xc9 \xe9 e"),
            (0, b"[ab]x", b"ax bx cx ab"),
            (0, br"\d+", b"a1b22c333"),
            (M, b"^a", b"a\nab\nba\na"),
            (M, b"(*CRLF)$", b"a\nb\r\nc\r\n"),
            (M, b"(*ANYCRLF)^", b"a\rb\r\nc\n"),
            (PCRE2_FIRSTLINE, b"a", b"b\naa"),
            (0, b"a.*z", b"az a-z b az"),
            (0, b"^a", b"aaa"),
            (0, br"\Ga", b"aaab a"),
            (0, b"a*", b"baac"),
            (0, br"\b", b"ab cd"),
            (0, b"", b"abc"),
            (0, b"(*NOTEMPTY)a*", b"baac"),
            (0, b"(*NOTEMPTY_ATSTART)a*", b"baac"),
            (0, br"(?<=a)b", b"abab b"),
            (0, b"(*MARK:m)a|(*MARK:n)b", b"cab"),
            (0, b"(?:a|b)+?c", b"abc bac c ac"),
            (0, b"a|(?:b+)+c", b"a bbbbbbbbbbd"),
            (0, b"b(*SKIP)c|a", b"abab"),
            (0, b"(a)??(?:bx|(c))", b"abc abx"),
            (0, b"(a)(b)x", b"ab abx"),
            (0, b"(a)b(*THEN)x|(c)", b"abc"),
            (UTF, br"\x{e9}", "\u{e9}t\u{e9} \u{c9}".as_bytes()),
            (UTF | I, br"\x{e9}", "\u{e9}t\u{e9} \u{c9}".as_bytes()),
            (UTF, br"\X", "e\u{301}a\u{e9}".as_bytes()),
            (UTF | PCRE2_UCP | I, br"\x{17f}", "s S \u{17f}".as_bytes()),
            (UTF, b"a", b"a\xffa"),
            (UTF | PCRE2_MATCH_INVALID_UTF, b"a.", b"ab\xffac"),
        ];
        let all_options = [
            0,
            PCRE2_NOTBOL,
            PCRE2_NOTEOL,
            PCRE2_NOTEMPTY,
            PCRE2_NOTEMPTY_ATSTART | PCRE2_ANCHORED,
            PCRE2_ENDANCHORED,
            PCRE2_PARTIAL_SOFT,
            PCRE2_PARTIAL_HARD,
            PCRE2_PARTIAL_HARD | PCRE2_ENDANCHORED,
            PCRE2_COPY_MATCHED_SUBJECT,
            PCRE2_LITERAL,
        ];
        // The limits of a context change from one match to the next.
        let limited = |set: fn(&mut MatchContext, u32) -> i32, limit| {
            let mut context = MatchContext::new();
            set(&mut context, limit);
            context
        };
        let mut offset_limit = MatchContext::new();
        offset_limit.set_offset_limit(1);
        let contexts = [
            MatchContext::new(),
            limited(MatchContext::set_match_limit, 3),
            limited(MatchContext::set_depth_limit, 1),
            limited(MatchContext::set_heap_limit, 0),
            limited(MatchContext::set_heap_limit, 1),
            offset_limit,
        ];

        let mut count = 0;
        for &(compile_options, pattern, subject) in cases {
            let code = compile(pattern, compile_options, None).unwrap();
            let re = code.real_code();
            let prepared = Prepared::new(&re);
            let mut single = MatchData::from_pattern(&code);
            let mut ready = MatchData::from_pattern(&code);
            for options in all_options {
                for context in &contexts {
                    for offset in 0..subject.len() + 2 {
                        let settings = context.settings();
                        let expected =
                            match_in(&code, subject, offset, options, &settings, &mut single);
                        let rc = match_prepared(
                            &prepared,
                            subject,
                            offset,
                            options,
                            &settings,
                            &mut ready,
                            &mut GlobalSearch::default(),
                        );
                        let at = (pattern, options, offset);
                        assert_eq!(rc, expected, "{at:?}");
                        assert_eq!(left(&ready, &code), left(&single, &code), "{at:?}");
                        count += 1;
                    }
                }
            }
        }
        assert!(count > 10000);
    }

    #[test]
    fn error_of_a_prepared_part_comes_at_its_place() {
        // A pattern whose newline convention is none of the known ones is
        // an internal error after the errors of the options, of the start
        // offset and of the subject, and before the one of the heap limit,
        // `pcre2_match()`.
        let code = compile(b"a", PCRE2_UTF, None).unwrap();
        let re = code.real_code();
        let base = Prepared::new(&re);
        let prepared = Prepared {
            plan: Plan {
                newline: None,
                ..base.plan
            },
            ..base
        };
        let mut data = MatchData::from_pattern(&code);
        let mut tight = MatchContext::new();
        tight.set_heap_limit(0);
        let mut limit = MatchContext::new();
        limit.set_offset_limit(1);
        let free = MatchContext::new();
        let mut run = |subject: &[u8], offset, options, context: &MatchContext| {
            let settings = context.settings();
            let scan = &mut GlobalSearch::default();
            match_prepared(
                &prepared, subject, offset, options, &settings, &mut data, scan,
            )
        };
        assert_eq!(run(b"a", 0, 0, &free), PCRE2_ERROR_INTERNAL);
        assert_eq!(run(b"a", 0, 0, &tight), PCRE2_ERROR_INTERNAL);
        assert_eq!(run(b"a", 0, PCRE2_LITERAL, &tight), PCRE2_ERROR_BADOPTION);
        assert_eq!(run(b"a", 2, 0, &tight), PCRE2_ERROR_BADOFFSET);
        assert_eq!(run(b"a", 0, 0, &limit), PCRE2_ERROR_BADOFFSETLIMIT);
        assert_eq!(run(b"a\xff", 0, 0, &tight), PCRE2_ERROR_UTF8_ERR21);
        assert_eq!(
            run(b"a\xff", 0, PCRE2_NO_UTF_CHECK, &tight),
            PCRE2_ERROR_INTERNAL
        );
        // With the newline in place the heap limit is the error.
        let prepared = Prepared::new(&re);
        let settings = tight.settings();
        let scan = &mut GlobalSearch::default();
        let rc = match_prepared(&prepared, b"a", 0, 0, &settings, &mut data, scan);
        assert_eq!(rc, PCRE2_ERROR_HEAPLIMIT);
    }

    #[test]
    fn offset_limit_beyond_the_subject_is_an_error() {
        // pcre2_match.c checks the limit after the start offset and before
        // the pattern, and keeps the code in the match data.
        let code = compile(b"a", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut context = MatchContext::new();
        context.set_offset_limit(2);
        let settings = context.settings();
        let rc = match_in(&code, b"a", 0, 0, &settings, &mut data);
        assert_eq!((rc, data.rc()), (PCRE2_ERROR_BADOFFSETLIMITVALUE, rc));
        let rc = match_in(&code, b"a", 2, 0, &settings, &mut data);
        assert_eq!(rc, PCRE2_ERROR_BADOFFSET);
        // A limit at the end of the subject needs the option of the pattern.
        context.set_offset_limit(1);
        let rc = match_in(&code, b"a", 0, 0, &context.settings(), &mut data);
        assert_eq!(rc, PCRE2_ERROR_BADOFFSETLIMIT);
    }

    /// The answers of a search that keeps the check of its subject from the
    /// searches before equal those of searches that check it each time.
    fn kept_check_answers<U: CodeUnit>(subjects: &[Vec<U>]) {
        let patterns = [
            r"\w+",
            r"\b",
            r".",
            r"(?<=\w)\b",
            r"(?<=ab|\x{100})c?",
            r"(?<=.{3})x|$",
        ];
        let options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
        let settings = MatchSettings::default();
        for pattern in patterns {
            let units: Vec<U> = pattern.chars().map(|c| U::from_u32(c.into())).collect();
            let code = compile(&units, options, None).unwrap();
            for subject in subjects {
                let mut fresh = MatchData::from_pattern(&code);
                let mut kept = MatchData::from_pattern(&code);
                let mut scan = GlobalSearch::default();
                // The offsets go forward as in a global search, then back,
                // where the check is made again.
                let length = subject.len();
                for offset in (0..=length).chain((0..=length).rev()) {
                    let expected = match_in(&code, subject, offset, 0, &settings, &mut fresh);
                    let rc = match_scan(&code, subject, offset, 0, &settings, &mut kept, &mut scan);
                    let at = (pattern, U::WIDTH, offset);
                    assert_eq!(rc, expected, "{at:?}");
                    assert_eq!(kept.ovector(), fresh.ovector(), "{at:?}");
                    assert_eq!(kept.startchar(), fresh.startchar(), "{at:?}");
                }
            }
        }
    }

    #[test]
    fn a_kept_check_of_bad_utf_gives_the_answers_of_the_original() {
        let narrow: [&[u8]; 4] = [
            b"ab\xffcd\x80\xc4\x80c ab\xe0\x80x",
            b"\x80\x80abc\xc4\x80c",
            b"abc\xc4",
            b"ab\xc4\x80cab\xff\xffabc",
        ];
        kept_check_answers::<u8>(&narrow.map(<[u8]>::to_vec));
        let wide = |units: &[u32]| units.iter().map(|&unit| unit as u16).collect::<Vec<_>>();
        kept_check_answers::<u16>(&[
            wide(&[0x61, 0x62, 0xd800, 0x63, 0xdc00, 0x100, 0x63, 0x20, 0x78]),
            wide(&[0xdc00, 0x61, 0x62, 0x63, 0xd83d, 0xde00, 0x61, 0xd800]),
        ]);
        kept_check_answers::<u32>(&[
            vec![0x61, 0x62, 0x110000, 0x63, 0xd800, 0x100, 0x63, 0x78],
            vec![0xdfff, 0x61, 0x62, 0x63, 0x78, 0x61, 0x62, 0xffff_ffff],
        ]);
    }

    #[test]
    fn a_check_of_the_same_subject_serves_later_offsets() {
        let subject = b"ab\xffcd\xc4\x80e".to_vec();
        let mut scan = GlobalSearch::default();
        let first_bad = |result: Result<(), UtfError>| result.unwrap_err().offset;
        assert_eq!(first_bad(scan.check(&subject, 0)), 2);
        assert_eq!(first_bad(scan.check(&subject, 1)), 2);
        assert_eq!(scan.from.map(|(_, _, from)| from), Some(0));
        // At the bad character and past it the check is made again.
        assert_eq!(first_bad(scan.check(&subject, 2)), 2);
        assert_eq!(scan.from.map(|(_, _, from)| from), Some(2));
        assert_eq!(scan.check(&subject, 3), Ok(()));
        assert_eq!(scan.check(&subject, 8), Ok(()));
        assert_eq!(scan.from.map(|(_, _, from)| from), Some(3));
        // An offset inside a character and another subject start a new
        // check.
        assert_eq!(first_bad(scan.check(&subject, 6)), 6);
        assert_eq!(scan.from.map(|(_, _, from)| from), Some(6));
        let other = subject.clone();
        assert_eq!(first_bad(scan.check(&other, 0)), 2);
        assert_eq!(scan.from.map(|(_, _, from)| from), Some(0));
    }
}
