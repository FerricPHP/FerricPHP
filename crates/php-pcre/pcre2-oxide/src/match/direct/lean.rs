//! Matches that run the native code by `Native::quick()`.
//!
//! One call of the code takes all the starts from the start offset up to
//! the last one with the room for a match. The code looks for the first
//! code unit and for the one that a match must have by itself. A start
//! that `StartUnits::skip()` would pass fails in it at once.

use super::{grow_depth, Prepared, Search, GROW};
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::find::find_unit;
use crate::match_data::Word;
use crate::memory::Block;
use crate::r#match::engine::{Frames, Results, MATCH_MATCH, MATCH_NOMATCH, READY_STEP};
use crate::r#match::frame::unset_captures;
use crate::r#match::native::{Call, PlainCode, StackNeeds, NATIVE_ROOM};

/// The words of captures that a match of code without a stack has room for.
pub(super) const CAPTURES: usize = 16;

/// A match of code without a stack.
#[inline(always)]
pub(super) fn run<U: CodeUnit, D: Frames + Results<U>>(
    search: &Search<'_, '_, U>,
    data: &mut D,
) -> Option<i32> {
    let plan = search.plan;
    data.release_subject();
    data.set_startchar(0);
    let mut words = [Word::UNSET; CAPTURES];
    let captures = words.get_mut(..plan.ovec_len)?;
    let (from, end) = (search.start_offset, search.bytes.len());
    let mut call = Call::new(search.bytes, from, search.tables, captures);
    let (rc, start) = if !search.at_once() {
        rest(search, &mut call, from)
    } else if let Some(last) = search.last_start() {
        search.begin(&mut call, from, last);
        if plan.required.is_some() {
            call.seek_required();
        }
        let rc = search.native.quick(&mut call);
        let done = call.start();
        if done < from || done > end {
            (PCRE2_ERROR_INTERNAL, from)
        } else if rc == MATCH_NOMATCH && done < end && plan.takes_end() {
            rest(search, &mut call, done + 1)
        } else {
            (rc, done)
        }
    } else {
        (MATCH_NOMATCH, from)
    };
    if rc == GROW {
        return None;
    }
    let (eptr, start_used, last_used) = call.ends();
    let captures = words.get(..plan.ovec_len).unwrap_or_default();
    let ends = (eptr, top_of(captures), (start_used, last_used.max(eptr)));
    let outcome = search.finish(data, rc, start, ends, captures);
    data.set(&outcome);
    Some(outcome.rc)
}

/// php-pcre: a match that `Prepared::run_plain()` takes, from the start offset
/// `from` on, or at it alone when it is the `single` start. It gives what
/// `run()` gives, without the loop of the starts and the parts of a result
/// that such a match has none of. A single start needs no look for the code
/// unit that a match must have: the code fails without it, and a limit that
/// it meets before turns back to the full way, which looks first.
#[inline(always)]
pub(super) fn plain<U: CodeUnit, D: Frames + Results<U>>(
    p: &Prepared<'_, U>,
    code: &PlainCode,
    from: usize,
    options: u32,
    single: bool,
    data: &mut D,
) -> Option<i32> {
    // The matches of a pattern without captures have a copy of the code of
    // their own, which makes no room for any and sets none.
    if p.plan.ovec_len == 0 {
        return plain_with(p, code, from, options, single, &mut [], data);
    }
    let mut words = [Word::UNSET; CAPTURES];
    let captures = words.get_mut(..p.plan.ovec_len)?;
    plain_with(p, code, from, options, single, captures, data)
}

/// `plain()` with the words of the captures.
#[inline(always)]
fn plain_with<U: CodeUnit, D: Frames + Results<U>>(
    p: &Prepared<'_, U>,
    code: &PlainCode,
    from: usize,
    options: u32,
    single: bool,
    captures: &mut [Word],
    data: &mut D,
) -> Option<i32> {
    let (plan, end) = (p.plan, p.bytes.len());
    // Any limit turns back, as in `Native::quick()`.
    let limit = p.limit.checked_sub(code.frames)?;
    let flags = match options & PCRE2_NOTEMPTY_ATSTART {
        0 => code.flags,
        _ => code.flags_not_empty,
    };
    let least = plan.least.max(1);
    let room = end - from >= least;
    // Without the room for a match with text, `from` is the end of the
    // subject when an empty one is left.
    let found = if room || plan.takes_end() {
        let last = if room && !single { end - least } else { from };
        let req = match single || plan.required.is_none() {
            true => usize::MAX,
            false => 0,
        };
        let starts = (from, last);
        let mut call = Call::plain(p.bytes, starts, p.tables, captures, flags, limit, req);
        let mut rc = p.native.run_plain(&mut call);
        if rc == MATCH_NOMATCH && plan.takes_end() && !single && last < end && call.start() < end {
            call.plain_at_end(limit);
            rc = p.native.run_plain(&mut call);
        }
        (rc, call.start(), call.ends())
    } else {
        (MATCH_NOMATCH, from, (from, from, from))
    };
    let (rc, start, (eptr, start_used, last_used)) = found;
    let rc = if rc == MATCH_NOMATCH {
        data.set_startchar(0);
        PCRE2_ERROR_NOMATCH
    } else if rc == MATCH_MATCH && start >= from && eptr >= start && eptr <= end {
        let top = top_of(captures);
        let [first, second, pairs @ ..] = data.offsets() else {
            return None;
        };
        first.set(start);
        second.set(eptr);
        let rc = match top <= pairs.len() {
            true => (top / 2 + 1) as i32,
            false => 0,
        };
        for (k, (to, word)) in pairs.iter().zip(&*captures).enumerate() {
            to.set(if k < top { word.whole() } else { PCRE2_UNSET });
        }
        data.set_startchar(start);
        data.set_used(start_used, last_used.max(eptr));
        rc
    } else {
        return plain_error(p, rc, options, data);
    };
    data.set_rc(rc);
    data.set_pattern(plan.id, None, options, false);
    data.set_lengths(end, from);
    data.set_subject(Some(p.subject));
    Some(rc)
}

/// The end of a match of `plain()` that turns back or has an error of the
/// native code, which leaves no result.
#[cold]
#[inline(never)]
fn plain_error<U: CodeUnit, D: Frames + Results<U>>(
    p: &Prepared<'_, U>,
    rc: i32,
    options: u32,
    data: &mut D,
) -> Option<i32> {
    if rc == GROW {
        return None;
    }
    let rc = match rc {
        MATCH_MATCH => PCRE2_ERROR_INTERNAL,
        rc => rc,
    };
    data.release_subject();
    data.set_startchar(0);
    data.set_rc(rc);
    data.set_pattern(p.plan.id, None, options, false);
    Some(rc)
}

/// The loop of the starts from `from` on. php-pcre: it takes the search
/// by reference, which costs a call less than a copy of it.
#[inline(never)]
fn rest<U: CodeUnit>(search: &Search<'_, '_, U>, call: &mut Call<'_>, from: usize) -> (i32, usize) {
    search.starts().run(from, |first, last| {
        search.begin(call, first, last);
        (search.native.quick(call), call.start())
    })
}

/// The number of words up to the end of the last capture that is set.
/// php-pcre: a loop of its own, which a pattern without captures passes at
/// once, where the search of a reversed range took a call.
#[inline(always)]
fn top_of(captures: &[Word]) -> usize {
    let mut top = captures.len() & !1;
    while top > 0 {
        if captures[top - 1] != Word::UNSET {
            break;
        }
        top -= 2;
    }
    top
}

/// The words of the buffer that the captures and the stack of the code may
/// take, when the interpreter makes the buffer larger at a depth of `grow`
/// frames. The heap limit of a later match meets the buffer that is left,
/// so a match that could go that deep is for the interpreter, and there
/// are no words for it. The words on the stack tell how many iterations
/// are finished.
pub(super) fn most_words(needs: StackNeeds, ovec_len: usize, grow: usize) -> Option<usize> {
    if grow <= needs.depth {
        return None;
    }
    let need = ovec_len + needs.reserve;
    Some(match needs.iteration {
        (0, _) => usize::MAX,
        (frames, words) => need + (grow - 1 - needs.depth) * words / frames,
    })
}

/// A match of code with a stack, which is the words of the buffer of the
/// frames after the captures.
#[inline(never)]
pub(super) fn run_with_stack<U: CodeUnit, D: Frames + Results<U>>(
    search: Search<'_, '_, U>,
    needs: StackNeeds,
    data: &mut D,
) -> Option<i32> {
    let plan = search.plan;
    let (from, end) = (search.start_offset, search.bytes.len());
    let size = data.size();
    let most = if size == plan.size {
        plan.first_most
    } else {
        most_words(needs, plan.ovec_len, grow_depth(size, plan.frame_words))
    }?;
    data.release_subject();
    data.set_startchar(0);

    // The code unit that a match must have is looked for here first, so
    // that a subject without it takes no buffer and no call of the code.
    let mut found = None;
    let mut last = search.last_start();
    if let (Some(_), Some((cu, cu2))) = (last, plan.required) {
        let after = from + usize::from(plan.first.is_some());
        found = search
            .bytes
            .get(after..)
            .and_then(|units| find_unit(units, cu, cu2))
            .map(|offset| after + offset);
        last = last.filter(|_| found.is_some());
    }
    let Some(mut last) = last else {
        let outcome = search.finish(data, MATCH_NOMATCH, from, (from, 0, (from, from)), &[]);
        data.set(&outcome);
        return Some(outcome.rc);
    };

    let need = plan.ovec_len + needs.reserve;
    let mut frames = data.take()?;
    let mut cap = frames.extend(READY_STEP.max(plan.frame_words)).len();
    if cap < need {
        cap = frames.extend(need.saturating_add(READY_STEP)).len();
    }
    let mut start = from;
    let (rc, start, ends) = loop {
        let words = frames.ready_mut();
        if let Some(captures) = words.get_mut(..plan.ovec_len) {
            unset_captures(captures);
        }
        let (bytes, tables) = (search.bytes, search.tables);
        let call = Call::with_stack(bytes, from, tables, words, plan.ovec_len, cap.min(most));
        let Some(mut call) = call.filter(|_| cap >= need) else {
            break (GROW, start, (start, start, start));
        };
        search.begin(&mut call, start, last);
        match found.take() {
            Some(at) => call.seek_required_after(at),
            // A longer stack takes the search from its beginning.
            None if plan.required.is_some() => call.seek_required(),
            None => {}
        }
        let rc = search.native.quick(&mut call);
        let (done, ends) = (call.start(), call.ends());
        if done < start || done > end {
            break (PCRE2_ERROR_INTERNAL, start, ends);
        }
        if rc == MATCH_NOMATCH && done < end && plan.takes_end() {
            (start, last) = (end, end);
            continue;
        }
        if rc != NATIVE_ROOM {
            break (rc, done, ends);
        }
        // The try at `done` takes a longer stack, up to the depth of
        // growth.
        if cap >= most {
            break (GROW, done, ends);
        }
        start = done;
        let want = most.min(cap.saturating_mul(2));
        cap = frames.extend(want.saturating_add(READY_STEP)).len();
        if cap < want {
            break (GROW, start, ends);
        }
    };
    if rc == GROW {
        data.put(frames, size);
        return None;
    }
    let (eptr, start_used, last_used) = ends;
    let captures = frames.ready().get(..plan.ovec_len).unwrap_or_default();
    let top = if rc == MATCH_MATCH {
        top_of(captures)
    } else {
        0
    };
    let ends = (eptr, top, (start_used, last_used.max(eptr)));
    let outcome = search.finish(data, rc, start, ends, captures);
    data.put(frames, size);
    data.set(&outcome);
    Some(outcome.rc)
}
