//! The match of a compiled pattern by the alternative algorithm that finds
//! all the matches at a position at once, `pcre2_dfa_match()` of
//! pcre2_dfa_match.c. This part checks the arguments and tries the start
//! positions one after another. `internal` runs the pattern at one of them.

mod frame;
mod groups;
mod internal;
mod repeats;
mod single;
mod space;
#[cfg(test)]
mod tests;

use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, skip_continuation};
use crate::compile::{Compiled, RealCode};
use crate::consts::*;
use crate::context::{MatchContext, MatchSettings};
use crate::internal::*;
use crate::match_data::{MatchData, Outcome, Results};
use crate::memory::{Heap, Memory};
use crate::newline::{Newline, NLTYPE_ANY, NLTYPE_ANYCRLF};
use crate::r#match::callout::CalloutFn;
use crate::r#match::work::{Tally, Work, UNITS_PER_WORK};
use crate::r#match::{StartSubject, StartUnits};
use frame::{Frame, Store};
use groups::RwsBlocks;
pub(crate) use space::Waiting;
use space::{Caller, Calls, Need, Run, Space, BASE_VALUES, FRAME_ARRAY};

/// The result of a call of the matcher for a group or the pattern that did
/// not match at its position, `DFA_NOMATCH` in pcre2_dfa_match.c. It
/// differs from `PCRE2_ERROR_NOMATCH`, so that a callout that returns that
/// code ends the whole match.
pub(crate) const DFA_NOMATCH: i32 = -999;
const _: () = assert!(PCRE2_ERROR_CALLOUT_MAX < DFA_NOMATCH);

/// The options that a DFA match accepts, `PUBLIC_DFA_MATCH_OPTIONS`.
pub const PUBLIC_DFA_MATCH_OPTIONS: u32 = PCRE2_ANCHORED
    | PCRE2_ENDANCHORED
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_NO_UTF_CHECK
    | PCRE2_PARTIAL_HARD
    | PCRE2_PARTIAL_SOFT
    | PCRE2_DFA_SHORTEST
    | PCRE2_DFA_RESTART
    | PCRE2_COPY_MATCHED_SUBJECT;

/// The number of integers that a state takes in the workspace,
/// `INTS_PER_STATEBLOCK`.
const INTS_PER_STATEBLOCK: usize = 3;

/// The data of a match that does not change from one start position to
/// the next, `dfa_match_block` of the original.
pub(crate) struct MatchBlock<'a, U: CodeUnit = u8> {
    re: RealCode<'a, U>,
    code: &'a [U],
    /// The subject. Its start is the start of the processed string.
    subject: &'a [U],
    end_subject: usize,
    /// The start of the part of the subject that is valid UTF. Nothing is
    /// decoded before it.
    check_subject: usize,
    /// The offset at which the search started.
    start_offset: usize,
    moptions: u32,
    poptions: u32,
    utf: bool,
    utf_or_ucp: bool,
    newline: Newline,
    bsr_convention: u16,
    match_limit: u32,
    match_limit_depth: u32,
    heap_limit: u32,
    /// The heap memory that the workspaces for nested calls take in the
    /// original, in kibibytes.
    heap_used: usize,
    match_call_count: u32,
    /// The work over all start positions, when something limits it.
    work: Option<Work<'a>>,
    /// The leftmost and the rightmost place that the match looked at.
    start_used_ptr: usize,
    last_used_ptr: usize,
    /// A partial match may be empty, as the pattern has a lookbehind or
    /// can match an empty string.
    allowemptypartial: bool,
    callout: Option<&'a CalloutFn<U>>,
    /// The sizes of the blocks of workspace for nested calls, and what is
    /// free in them, as the original chains them.
    rws: RwsBlocks,
    /// The size in bytes of a block that a nested call asked for, which
    /// the loop of the calls gets from the memory functions next.
    new_block: Option<usize>,
    /// A nested call that an opcode asks for.
    call: Option<Frame>,
}

impl<U: CodeUnit> MatchBlock<'_, U> {
    /// Counts `units` of work that are done. Gives the error of a match
    /// that has to stop.
    #[inline(always)]
    fn count_work(&mut self, units: usize) -> Result<(), i32> {
        self.work.as_mut().map_or(Ok(()), |work| work.count(units))
    }

    /// Counts a pass over `length` code units of the subject.
    #[inline(always)]
    fn count_pass(&mut self, length: usize) -> Result<(), i32> {
        self.count_work(length / UNITS_PER_WORK)
    }
}

/// Matches a compiled pattern against a subject from a start offset by
/// the DFA algorithm, `pcre2_dfa_match()`. Returns the number of matches
/// whose offsets are in the vector of `match_data`, the longest first, 0
/// when they do not all fit, or a negative error code such as
/// `PCRE2_ERROR_NOMATCH`.
///
/// The workspace takes the states of the match. After a partial match it
/// has what a later call with `PCRE2_DFA_RESTART` goes on from.
///
/// A match context of the library has no memory functions, so the blocks
/// of nested calls come from the memory of Rust, as for the other public
/// functions. The original takes them from the context or the pattern,
/// which the C interface and the test program give to `dfa_match_in()`.
pub fn dfa_match<U: CodeUnit, P: Compiled<U> + ?Sized, DataMemory: Memory>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: &mut MatchData<U, DataMemory>,
    mcontext: Option<&MatchContext<U>>,
    workspace: &mut [i32],
) -> i32 {
    let memory = Heap;
    dfa_match_in(
        code,
        subject,
        start_offset,
        options,
        match_data,
        &mcontext.map_or_else(MatchSettings::default, MatchContext::settings),
        workspace,
        &memory,
    )
}

/// `dfa_match()` with the memory functions for the blocks of workspace of
/// nested calls that do not fit into the first one, which is on the stack,
/// and any block of results.
#[allow(clippy::too_many_arguments)]
pub fn dfa_match_in<U: CodeUnit, P: Compiled<U> + ?Sized, M: Memory, D: Results<U> + ?Sized>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: &mut D,
    settings: &MatchSettings<'_, U>,
    workspace: &mut [i32],
    memory: &M,
) -> i32 {
    let rc = run_dfa_match(
        code,
        subject,
        start_offset,
        options,
        match_data,
        settings,
        workspace,
        memory,
    );
    match_data.set_rc(rc);
    rc
}

/// The body of `pcre2_dfa_match()`. Every result goes into the match data
/// as its return code.
#[allow(clippy::too_many_arguments)]
fn run_dfa_match<U: CodeUnit, P: Compiled<U> + ?Sized, M: Memory, D: Results<U> + ?Sized>(
    code: &P,
    subject: &[U],
    start_offset: usize,
    options: u32,
    match_data: &mut D,
    settings: &MatchSettings<'_, U>,
    workspace: &mut [i32],
    memory: &M,
) -> i32 {
    let re = code.real_code();
    let original_options = options;
    let mut options = options;
    let length = subject.len();
    let wscount = workspace.len();

    if options & !PUBLIC_DFA_MATCH_OPTIONS != 0 {
        return PCRE2_ERROR_BADOPTION;
    }
    if wscount < 20 {
        return PCRE2_ERROR_DFA_WSSIZE;
    }
    if start_offset > length {
        return PCRE2_ERROR_BADOFFSET;
    }
    // pcre2_dfa_match.c rejects an offset limit beyond the subject.
    if settings.offset_limit != PCRE2_UNSET && settings.offset_limit > length {
        return PCRE2_ERROR_BADOFFSETLIMITVALUE;
    }
    let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if partial && (re.overall_options | options) & PCRE2_ENDANCHORED != 0 {
        return PCRE2_ERROR_BADOPTION;
    }
    if re.overall_options & PCRE2_MATCH_INVALID_UTF != 0 {
        return PCRE2_ERROR_DFA_UINVALID_UTF;
    }

    // (*NOTEMPTY) and (*NOTEMPTY_ATSTART) in the pattern set the match
    // options of the same names.
    const SET: u32 = PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET;
    const NOTEMPTY: u32 = PCRE2_NOTEMPTY | PCRE2_NOTEMPTY_ATSTART;
    options |= (re.flags & SET) >> (SET.trailing_zeros() - NOTEMPTY.trailing_zeros());

    // A restart goes on from the states that a partial match left in the
    // workspace. The first two ints say which of the two lists of states is
    // active and how many states it has. Each list has room for the same
    // number of states, and the workspace is indexed with an int, so the
    // room counts only the part of it that an int reaches,
    // pcre2_dfa_match.c, PCRE2_DFA_RESTART.
    if options & PCRE2_DFA_RESTART != 0 {
        let room = (wscount.min(i32::MAX as usize) - 2) / (2 * INTS_PER_STATEBLOCK);
        let count = workspace[1];
        if workspace[0] & -2 != 0 || count < 1 || count as usize > room {
            return PCRE2_ERROR_DFA_BADRESTART;
        }
    }

    let utf = re.overall_options & PCRE2_UTF != 0;
    let ucp = re.overall_options & PCRE2_UCP != 0;
    let start_match = start_offset;
    let end_subject = length;
    let anchored = options & (PCRE2_ANCHORED | PCRE2_DFA_RESTART) != 0
        || re.overall_options & PCRE2_ANCHORED != 0;
    let firstline = !anchored && re.overall_options & PCRE2_FIRSTLINE != 0;

    let bumpalong_limit = match settings.offset_limit {
        PCRE2_UNSET => end_subject,
        _ if re.overall_options & PCRE2_USE_OFFSET_LIMIT == 0 => {
            return PCRE2_ERROR_BADOFFSETLIMIT;
        }
        limit => limit,
    };

    let Some(newline) = Newline::from_convention(u32::from(re.newline_convention)) else {
        return PCRE2_ERROR_INTERNAL;
    };

    // A UTF subject is checked from the start offset, less the longest
    // lookbehind, to its end.
    let mut check_subject = 0;
    let mut tally = Tally::default();
    if utf && options & PCRE2_NO_UTF_CHECK == 0 {
        check_subject = start_match;
        if start_offset > 0 {
            if start_match < end_subject && U::not_first_cu(subject[start_match]) {
                return PCRE2_ERROR_BADUTFOFFSET;
            }
            for _ in 0..re.max_lookbehind {
                if check_subject == 0 {
                    break;
                }
                check_subject = back_char(subject, check_subject - 1);
            }
        }
        tally.passed(length - check_subject);
        if let Err(error) = U::valid_utf(&subject[check_subject..]) {
            match_data.set_startchar(check_subject + error.offset);
            return error.code;
        }
    }

    let units = StartUnits::of(re, utf, ucp);
    // `pcre2_dfa_match()`.
    match_data.release_subject();
    match_data.start_dfa(re.id(), original_options);

    let mut mb = MatchBlock {
        re,
        code: re.code,
        subject,
        end_subject,
        check_subject,
        start_offset,
        moptions: options,
        poptions: re.overall_options,
        utf,
        utf_or_ucp: utf || ucp,
        newline,
        bsr_convention: re.bsr_convention,
        match_limit: settings.match_limit.min(re.limit_match),
        match_limit_depth: settings.depth_limit.min(re.limit_depth),
        heap_limit: settings.heap_limit.min(re.limit_heap),
        heap_used: 0,
        match_call_count: 0,
        work: Work::new(settings, &tally, start_match, 0, re.code.len()),
        start_used_ptr: start_match,
        last_used_ptr: start_match,
        allowemptypartial: re.max_lookbehind > 0 || re.flags & PCRE2_MATCH_EMPTY != 0,
        callout: settings.callout,
        rws: RwsBlocks::new(),
        new_block: None,
        call: None,
    };
    let search = Search {
        units,
        at: StartSubject {
            re: re.header,
            subject,
            end_subject,
            check_subject,
            utf,
            partial: u16::from(partial),
            newline,
        },
        anchored,
        firstline,
        bumpalong_limit,
        workspace_size: workspace.len().min(i32::MAX as usize),
    };
    let mut run = Run {
        line_end: None,
        f: Frame::default(),
        result: None,
        child: None,
        running: false,
        start_match,
        req_cu_ptr: None,
    };
    let mut caller = Caller {
        ws: workspace,
        ov: match_data.offsets(),
    };
    let rc = run_dfa(&mut mb, &search, &mut run, &mut caller, Space::new(memory));

    // `pcre2_dfa_match()` and NOMATCH_EXIT. Any other error leaves
    // the block as the start of the match set it.
    let mut outcome = Outcome {
        rc,
        code_id: re.id(),
        mark: None,
        options: original_options,
        subject,
        start_offset,
        startchar: match_data.startchar(),
        used: None,
        dfa: true,
    };
    if rc >= 0 || rc == PCRE2_ERROR_PARTIAL {
        outcome.used = Some((mb.start_used_ptr, mb.last_used_ptr));
        outcome.startchar = run.start_match;
        if rc >= 0 && options & PCRE2_COPY_MATCHED_SUBJECT != 0 && !match_data.keep_subject(subject)
        {
            outcome.rc = PCRE2_ERROR_NOMEMORY;
        }
    } else if rc != PCRE2_ERROR_NOMATCH {
        return rc;
    }
    match_data.set(&outcome);
    outcome.rc
}

/// What the search over the start positions keeps from the start.
struct Search<'a, U: CodeUnit> {
    units: StartUnits<'a>,
    at: StartSubject<'a, U>,
    anchored: bool,
    firstline: bool,
    bumpalong_limit: usize,
    workspace_size: usize,
}

/// Runs the match with the memory of its nested calls in `space`. When a
/// nested call needs more room on the stack, a call with that room in its
/// frame runs the rest of the match, so the room lasts to its end.
fn run_dfa<U: CodeUnit, M: Memory>(
    mb: &mut MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
    caller: &mut Caller<'_>,
    space: Space<'_, M>,
) -> i32 {
    let mut space = space;
    match drive(mb, search, run, caller, &mut space) {
        Ok(rc) => rc,
        Err(Need::Frames) => more_frames(mb, search, run, caller, space),
        Err(Need::Base) => with_base(mb, search, run, caller, space),
    }
}

/// `run_dfa()` with one more array of the list of calls that wait.
#[inline(never)]
fn more_frames<U: CodeUnit, M: Memory>(
    mb: &mut MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
    caller: &mut Caller<'_>,
    have: Space<'_, M>,
) -> i32 {
    let mut array: [Option<Frame>; FRAME_ARRAY] = std::array::from_fn(|_| None);
    let mut space = have;
    space.frames.add_array(&mut array);
    run_dfa(mb, search, run, caller, space)
}

/// `run_dfa()` with the first block of workspace for nested calls, which
/// the original has on its stack.
#[inline(never)]
fn with_base<U: CodeUnit, M: Memory>(
    mb: &mut MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
    caller: &mut Caller<'_>,
    have: Space<'_, M>,
) -> i32 {
    let mut base = [0i32; BASE_VALUES];
    let mut space = have;
    space.base = Some(&mut base);
    run_dfa(mb, search, run, caller, space)
}

/// The loop of `pcre2_dfa_match()` over the start positions, from where
/// `run` is. Gives the result, or what a nested call needs on the stack.
fn drive<U: CodeUnit, M: Memory>(
    mb: &mut MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
    caller: &mut Caller<'_>,
    space: &mut Space<'_, M>,
) -> Result<i32, Need> {
    loop {
        if !run.running {
            if let Some(rc) = next_start(mb, search, run) {
                return Ok(rc);
            }
            if let Some(work) = &mut mb.work {
                work.search_to(run.start_match);
            }
            run.f = Frame::new(
                0,
                run.start_match,
                mb.start_offset,
                caller.ov.len(),
                search.workspace_size,
                Store::Caller,
            );
            run.result = None;
            run.child = None;
            mb.start_used_ptr = run.start_match;
            mb.last_used_ptr = run.start_match;
            run.running = true;
        }
        match mb.run_calls(run, caller, space) {
            Calls::Need(need) => return Err(need),
            Calls::Ended(rc) => {
                run.running = false;
                if let Some(rc) = after_start(mb, search, run, caller, rc) {
                    return Ok(rc);
                }
            }
        }
    }
}

/// Finds the next position from which a match may start. Gives
/// `PCRE2_ERROR_NOMATCH` when there is none. The optimizations of the start
/// skip the ones where no match can begin. A restart has none of them.
fn next_start<U: CodeUnit>(
    mb: &MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
) -> Option<i32> {
    let re = mb.re;
    let partial = mb.moptions & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0
        && mb.moptions & PCRE2_DFA_RESTART == 0
    {
        let at = &search.at;
        let end = match search.firstline {
            true => at.first_line(run.start_match, &mut run.line_end),
            false => mb.end_subject,
        };
        match search.units.skip(
            at,
            run.start_match,
            mb.start_offset,
            search.anchored,
            end,
            &mut run.req_cu_ptr,
        ) {
            Some(next) => run.start_match = next,
            None => return Some(PCRE2_ERROR_NOMATCH),
        }
        if !partial
            && !search
                .units
                .may_match(at, run.start_match, search.anchored, &mut run.req_cu_ptr)
        {
            return Some(PCRE2_ERROR_NOMATCH);
        }
    }
    if run.start_match > search.bumpalong_limit {
        return Some(PCRE2_ERROR_NOMATCH);
    }
    None
}

/// Takes the result of a match from a start position. Anything but a
/// failure ends the search, and so does a failure of an anchored match.
/// Otherwise the next start position follows and nothing is given.
fn after_start<U: CodeUnit>(
    mb: &MatchBlock<'_, U>,
    search: &Search<'_, U>,
    run: &mut Run,
    caller: &mut Caller<'_>,
    rc: i32,
) -> Option<i32> {
    // A callout that returns PCRE2_ERROR_NOMATCH ends the match.
    if rc != DFA_NOMATCH || search.anchored {
        if rc == DFA_NOMATCH {
            return Some(PCRE2_ERROR_NOMATCH);
        }
        if rc == PCRE2_ERROR_PARTIAL {
            if let [first, second, ..] = caller.ov {
                first.set(run.start_match);
                second.set(mb.end_subject);
            }
        }
        return Some(rc);
    }

    // With PCRE2_FIRSTLINE a match must start in the first line.
    let (subject, end_subject) = (mb.subject, mb.end_subject);
    if search.firstline && mb.newline.at(subject, run.start_match, mb.utf).is_some() {
        return Some(PCRE2_ERROR_NOMATCH);
    }
    run.start_match += 1;
    if mb.utf {
        run.start_match = skip_continuation(subject, run.start_match, end_subject);
    }
    if run.start_match > end_subject {
        return Some(PCRE2_ERROR_NOMATCH);
    }

    // A start after CR goes past the LF of a CRLF, unless the pattern has
    // an explicit CR or LF.
    let start = run.start_match;
    let newline = mb.newline;
    if subject[start - 1].to_u32() == 0x0d
        && start < end_subject
        && subject[start].to_u32() == 0x0a
        && mb.re.flags & PCRE2_HASCRORLF == 0
        && (newline.nltype == NLTYPE_ANY || newline.nltype == NLTYPE_ANYCRLF || newline.nllen == 2)
    {
        run.start_match += 1;
    }
    None
}
