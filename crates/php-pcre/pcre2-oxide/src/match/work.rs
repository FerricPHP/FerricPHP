//! The budget of work of a match and the function that can stop it. They
//! are additions of the port.
//!
//! The match limit of the original counts the frames of each start
//! position anew, so that a subject with many start positions can take far
//! more time than the limit suggests. The work of a match is one count for
//! all of its start positions. A frame is one unit, as is each start
//! position.
//!
//! One opcode can pass over a long part of the subject without a frame,
//! such as a possessive repeat, a back reference or `\X` after many
//! regional indicators. Such a pass counts by its length.
//!
//! The DFA matcher has no frames. Its work is the states that it acts on.

use super::engine::{Flow, Matcher, Stack};
use crate::code_unit::CodeUnit;
use crate::consts::{
    PCRE2_ERROR_CANCELLED, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_TIMEOUT, PCRE2_ERROR_WORKLIMIT,
};
use crate::context::MatchSettings;
use crate::match_data::{Frames, Results};
use std::sync::Arc;

/// A function that can stop a match. The match calls it again and again
/// while it runs, each time after some thousands of units of work. The
/// match goes on after a result of 0. `PCRE2_ERROR_TIMEOUT` ends it with
/// that error and any other result ends it with `PCRE2_ERROR_CANCELLED`.
pub type Interrupt = Arc<InterruptFn<'static>>;

/// The function behind an `Interrupt`.
pub type InterruptFn<'a> = dyn Fn() -> i32 + Send + Sync + 'a;

/// The work between two calls of the function that can stop a match. A
/// frame takes from 5 to 100 nanoseconds.
const STRIDE: u64 = 4096;

/// The size of a frame in machine words for which `STRIDE` is made. The
/// copy of a larger one, of a pattern with many groups, takes longer.
const FRAME_WORDS: usize = 256;

/// The length of the code of a pattern for which `STRIDE` is made. One frame
/// can go through all of a longer one.
const CODE_UNITS: usize = 1024;

/// The code units of the subject that the opcodes pass over between two
/// looks at the work. Each pass adds its length, so that many short ones
/// count as a long one does.
pub(crate) const PASSED_STEP: usize = 4096;

/// The length from which on a comparison with a group that fails tells how
/// far it came. A shorter one takes no longer than a few frames.
const LONG_COMPARISON: usize = 256;

/// The code units of a pass that are one unit of work.
pub(crate) const UNITS_PER_WORK: usize = 16;

/// The code units that a step from an open group to the one around it counts
/// as. It reads two frames that may be far apart.
pub(super) const UNITS_PER_GROUP: usize = 8;

/// The work of the matches that share one budget, such as the ones of a
/// substitution.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tally {
    spent: u64,
    /// The work at the last call of the function. Many short matches reach
    /// the next call together.
    called: u64,
    /// The next match calls the function at its start.
    due: bool,
}

impl Tally {
    /// Adds work over `units` code units that is done between matches. The
    /// next match looks at it.
    #[inline(always)]
    pub fn passed(&mut self, units: usize) {
        self.spent += (units / UNITS_PER_WORK) as u64;
    }

    /// A limit under which a match with this work comes to its end. A match
    /// looks at its limit before the next start position, which takes three
    /// units, and counts one of them.
    pub fn enough(&self) -> u64 {
        self.spent.saturating_add(3)
    }

    /// Lets the next match call the function at its start, after a function
    /// of the caller that can take any time.
    pub fn look_next(&mut self) {
        self.due = true;
    }
}

/// The work of a match that has a budget or a function to stop it.
pub(crate) struct Work<'a> {
    limit: u64,
    interrupt: Option<&'a InterruptFn<'a>>,
    /// The work that is done, without the frames of this start position
    /// after the first `settled` ones.
    spent: u64,
    settled: u32,
    /// The work at which the match looks at its budget and calls the
    /// function. It is never more than `limit`.
    next: u64,
    /// The work at the last call of the function.
    called: u64,
    stride: u64,
    /// The last start position. The search for the next one goes over the
    /// subject from there.
    start: usize,
}

impl<'a> Work<'a> {
    /// The work of a new match after the one in `tally`, or `None` for a
    /// match that has neither a budget nor a function. It starts at `start`
    /// and its frames have `frame_words` words. The code of the pattern has
    /// `code_units` code units.
    pub fn new<U: CodeUnit>(
        settings: &MatchSettings<'a, U>,
        tally: &Tally,
        start: usize,
        frame_words: usize,
        code_units: usize,
    ) -> Option<Self> {
        let (limit, interrupt) = (settings.work_limit, settings.interrupt);
        let slower = 1 + frame_words / FRAME_WORDS + code_units / CODE_UNITS;
        // A start position takes three units, see `start_work()`.
        let stride = (STRIDE / slower as u64).max(3);
        (limit != u64::MAX || interrupt.is_some()).then(|| Work {
            limit,
            interrupt,
            spent: tally.spent,
            settled: 0,
            next: limit.min(match tally.due {
                true => tally.spent,
                false => tally.called.saturating_add(stride),
            }),
            called: tally.called,
            stride,
            start,
        })
    }

    /// Looks at the budget and calls the function, when the next `units` of
    /// work go over the point for that. Afterwards the match can do them.
    fn check(&mut self, units: u64) -> Result<(), i32> {
        let after = self.spent.saturating_add(units);
        if after <= self.next {
            return Ok(());
        }
        if after > self.limit {
            return Err(PCRE2_ERROR_WORKLIMIT);
        }
        self.call()
    }

    /// Calls the function and sets the point for the next look.
    fn call(&mut self) -> Result<(), i32> {
        match self.interrupt.map_or(0, |interrupt| interrupt()) {
            0 => {}
            PCRE2_ERROR_TIMEOUT => return Err(PCRE2_ERROR_TIMEOUT),
            _ => return Err(PCRE2_ERROR_CANCELLED),
        }
        self.called = self.spent;
        self.next = self.limit.min(self.spent.saturating_add(self.stride));
        Ok(())
    }

    /// Adds `units` of work that are done and looks at the budget.
    #[cold]
    #[inline(never)]
    pub fn count(&mut self, units: usize) -> Result<(), i32> {
        self.spent = self.spent.saturating_add(units as u64);
        self.check(0)
    }

    /// Calls the function now, after one that can take any time.
    #[cold]
    #[inline(never)]
    pub fn look(&mut self) -> Result<(), i32> {
        if self.spent > self.limit {
            return Err(PCRE2_ERROR_WORKLIMIT);
        }
        self.call()
    }

    /// Adds the search for a start position that came to `start`.
    pub fn search_to(&mut self, start: usize) {
        self.spent += (start.saturating_sub(self.start) / UNITS_PER_WORK) as u64;
        self.start = start;
    }

    /// Adds the frames of this start position up to `count` to the work, and
    /// the passes that left `room` of `PASSED_STEP`.
    fn settle(&mut self, count: u32, room: &mut usize) {
        let passed = PASSED_STEP.wrapping_sub(*room);
        self.spent += u64::from(count - self.settled) + (passed / UNITS_PER_WORK) as u64;
        self.settled = count;
        *room = PASSED_STEP - passed % UNITS_PER_WORK;
    }

    /// The count of frames of this start position at which the match has
    /// to look at its work.
    fn stop(&self, match_limit: u32) -> u32 {
        let left = u32::try_from(self.next.saturating_sub(self.spent)).unwrap_or(u32::MAX);
        match_limit.min(self.settled.saturating_add(left))
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Starts the count of frames of a start position. The frames of the
    /// one before go to the work of the match.
    #[inline(always)]
    pub(crate) fn start_count(&mut self, start: usize) -> Result<(), i32> {
        if self.work.is_some() {
            self.start_work(start)?;
        }
        self.mb.match_call_count = 0;
        Ok(())
    }

    /// The work at the end of the match, for the next one of its scan.
    #[cold]
    #[inline(never)]
    pub(crate) fn tally(&mut self) -> Option<Tally> {
        let work = self.work.as_mut()?;
        work.settle(self.mb.match_call_count, &mut self.mb.pass_room);
        Some(Tally {
            spent: work.spent,
            called: work.called,
            due: false,
        })
    }

    #[cold]
    #[inline(never)]
    fn start_work(&mut self, start: usize) -> Result<(), i32> {
        let Some(work) = &mut self.work else {
            return Ok(());
        };
        work.settle(self.mb.match_call_count, &mut self.mb.pass_room);
        work.settled = 0;
        work.search_to(start);
        // Each try has the first frame and the frame of a branch, which
        // `run()` counts without a look at the work.
        work.check(3)?;
        work.spent += 1;
        self.set_count_stop();
        Ok(())
    }

    /// Looks at the match limit and at the work, when `can_count()` tells
    /// that the count came to the point for that. Afterwards at least one
    /// more frame can be counted.
    #[cold]
    #[inline(never)]
    pub(super) fn count_stopped(&mut self) -> Result<(), i32> {
        let count = self.mb.match_call_count;
        if count >= self.mb.match_limit {
            return Err(PCRE2_ERROR_MATCHLIMIT);
        }
        if let Some(work) = &mut self.work {
            work.settle(count, &mut self.mb.pass_room);
            work.check(1)?;
        }
        self.use_failures();
        self.set_count_stop();
        Ok(())
    }

    /// Sets the count of frames at which the match looks at its work or at
    /// its memory of failures.
    fn set_count_stop(&mut self) {
        let mut stop = self.mb.match_limit;
        if let Some(work) = &self.work {
            stop = work.stop(stop);
        }
        if let Some(failures) = &self.failures {
            stop = stop.min(failures.stop());
        }
        self.mb.count_stop = stop;
    }

    /// Looks at the work when the match went back over many frames, or went
    /// back after a long pass. A match that uses its memory of failures
    /// comes here from each frame that returns, which is `back_frame`
    /// words after `f` and gives `rrc`.
    #[cold]
    #[inline(never)]
    pub(super) fn went_back(&mut self, f: usize, back_frame: usize, rrc: i32) -> Result<(), i32> {
        if self.failures.is_some() {
            self.returned(f + back_frame, f, rrc);
            if !self.looks_below(f) {
                return Ok(());
            }
        }
        if let Some(work) = &mut self.work {
            work.settle(self.mb.match_call_count, &mut self.mb.pass_room);
            // The way back is no work for the budget, but it takes time.
            work.look()?;
            self.set_count_stop();
        }
        self.look_from(f);
        Ok(())
    }

    /// Sets the next look on the way back from the frame at `f`.
    pub(super) fn look_from(&mut self, f: usize) {
        if let Some(work) = &self.work {
            self.set_look_below(f.saturating_sub(work.stride as usize * self.frame_words));
        }
    }

    /// Counts a pass over `units` code units of the subject that made no
    /// frames. The next frame or start position looks at the work, and so
    /// does the next return to a frame.
    #[inline(always)]
    pub(super) fn passed(&mut self, units: usize) {
        if self.uses_room(units) {
            self.passed_step();
        }
    }

    /// Takes a pass from the room for passes before the next look. Going
    /// below zero is cheaper to see than a sum that came to a limit.
    #[inline(always)]
    fn uses_room(&mut self, units: usize) -> bool {
        let (room, used) = self.mb.pass_room.overflowing_sub(units);
        self.mb.pass_room = room;
        used
    }

    #[cold]
    #[inline(never)]
    fn passed_step(&mut self) {
        let Some(work) = &mut self.work else {
            self.mb.pass_room = PASSED_STEP;
            return;
        };
        work.settle(self.mb.match_call_count, &mut self.mb.pass_room);
        // A match that goes back makes no new frame that would look.
        if work.spent > work.next {
            self.set_look_below(usize::MAX);
        }
        self.set_count_stop();
    }

    /// `passed()` for one of the passes of a repeat, which can have any
    /// number of them before the next frame. It looks at the work itself.
    #[inline(always)]
    pub(super) fn passed_in_repeat(&mut self, units: usize) -> Result<(), i32> {
        if self.uses_room(units) {
            self.passed_step();
            if let Some(work) = &mut self.work {
                work.check(0)?;
                self.set_count_stop();
            }
        }
        Ok(())
    }

    /// Takes the least count of a repeat in single steps. A step that
    /// fails gives the outcome of the failure.
    #[inline(always)]
    pub(super) fn least_count(
        &mut self,
        st: &mut Stack<'_>,
        min: u32,
        mut step: impl FnMut(&mut Self, &mut Stack<'_>) -> Flow,
    ) -> Flow {
        let start = st.fr().eptr();
        let outcome = (0..min).try_for_each(|_| step(self, st));
        if min > 1 {
            self.passed(st.fr().eptr().saturating_sub(start));
        }
        outcome
    }

    /// Whether `match_ref()` has to tell how far a comparison of `length`
    /// code units came that failed.
    #[inline(always)]
    pub(super) fn counts_pass(&self, length: usize) -> bool {
        length >= LONG_COMPARISON && self.work.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;
    use crate::raw::{compile, match_pattern, substitute, MatchContext, MatchData};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The result of a match and its offsets.
    fn run(pattern: &[u8], subject: &[u8], context: &MatchContext) -> (i32, Vec<usize>) {
        let code = compile(pattern, 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(context));
        let offsets = if rc > 0 {
            data.ovector().to_vec()
        } else {
            Vec::new()
        };
        (rc, offsets)
    }

    /// A function that counts its calls and gives `rc` from the call
    /// `last` on.
    fn counting(last: u32, rc: i32) -> (Arc<AtomicU32>, Interrupt) {
        let calls = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&calls);
        let interrupt = move || match seen.fetch_add(1, Ordering::Relaxed) + 1 {
            call if call >= last => rc,
            _ => 0,
        };
        (calls, Arc::new(interrupt))
    }

    /// Takes work that grows with the square of the subject, with few
    /// frames for each start position.
    const SQUARE: &[u8] = b"(?:a|b)+c";

    #[test]
    fn a_work_limit_counts_over_all_start_positions() {
        let work = |pattern: &[u8], subject: &[u8], limit| {
            let mut context = MatchContext::new();
            context.set_work_limit(limit);
            run(pattern, subject, &context).0
        };
        // `limits_count_frames_like_the_original()` has 5 frames for the
        // one start position.
        assert_eq!(work(b"(a)(b)(c)", b"abc", 0), PCRE2_ERROR_WORKLIMIT);
        assert_eq!(work(b"(a)(b)(c)", b"abc", 5), PCRE2_ERROR_WORKLIMIT);
        assert_eq!(work(b"(a)(b)(c)", b"abc", 6), 4);

        let subject = [&b"ab".repeat(400)[..], b"-c"].concat();
        let least = (1..)
            .map(|power| 1u64 << power)
            .find(|&limit| work(SQUARE, &subject, limit) == PCRE2_ERROR_NOMATCH)
            .unwrap();
        // The frames of one start position are far below the count.
        let mut context = MatchContext::new();
        context.set_match_limit(10_000);
        assert_eq!(run(SQUARE, &subject, &context).0, PCRE2_ERROR_NOMATCH);
        assert!(least > 300_000, "{least}");
        assert_eq!(work(SQUARE, &subject, least / 2), PCRE2_ERROR_WORKLIMIT);
    }

    #[test]
    fn each_budget_below_the_work_of_a_match_stops_it() {
        let subject = [&b"ab".repeat(12)[..], b"-abc"].concat();
        for pattern in [
            SQUARE,
            br"(?:a|b)*?-\w(b|c)c",
            br"\w+-(\w)+$",
            br"(?=(?:a|b)+-)\w+?-a(?!c)",
            b"ba-|bb|-b|-a",
        ] {
            let full = run(pattern, &subject, &MatchContext::new());
            let mut enough = false;
            for limit in 0..3_000 {
                let mut context = MatchContext::new();
                context.set_work_limit(limit);
                let result = run(pattern, &subject, &context);
                if enough || result.0 != PCRE2_ERROR_WORKLIMIT {
                    assert_eq!(result, full, "{limit}");
                    enough = true;
                }
            }
            assert!(enough, "{}", String::from_utf8_lossy(pattern));
        }
    }

    #[test]
    fn a_function_can_stop_a_match() {
        let subject = [&b"ab".repeat(400)[..], b"-c"].concat();
        let stopped = |last, rc| {
            let (calls, interrupt) = counting(last, rc);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            let result = run(SQUARE, &subject, &context).0;
            (result, calls.load(Ordering::Relaxed))
        };
        let (rc, calls) = stopped(u32::MAX, 0);
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
        assert!(calls > 50, "{calls}");
        assert_eq!(stopped(1, 1), (PCRE2_ERROR_CANCELLED, 1));
        assert_eq!(stopped(7, PCRE2_ERROR_TIMEOUT), (PCRE2_ERROR_TIMEOUT, 7));
        // No result passes for one of the matcher or for no match.
        for rc in [-1, -2, -47, -995, -999, i32::MIN, i32::MAX] {
            assert_eq!(stopped(3, rc), (PCRE2_ERROR_CANCELLED, 3));
        }
    }

    #[test]
    fn a_stop_inside_of_groups_and_assertions_ends_the_match() {
        // The required character comes after the part that can match.
        let subject = [&b"a".repeat(60)[..], b"-b"].concat();
        for pattern in [
            &br"(?:a?)*?(?:a|a)+b"[..],
            br"(?=(?:a|aa)+b)a",
            br"(?!(?:a|aa)+b)a-b",
            br"(?>(?:a|aa)+b)",
            br"((?:a|aa)+b|(?1)c)",
            br"(?:a|aa)+b(*SKIP)a|(?:a|aa)+c",
            br"(?(?=(?:a|aa)+b)a|b)",
        ] {
            let (calls, interrupt) = counting(5, PCRE2_ERROR_TIMEOUT);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            let rc = run(pattern, &subject, &context).0;
            let text = String::from_utf8_lossy(pattern);
            assert_eq!(rc, PCRE2_ERROR_TIMEOUT, "{text}");
            assert_eq!(calls.load(Ordering::Relaxed), 5, "{text}");
        }
    }

    #[test]
    fn the_other_limits_stay_exact_with_a_work_limit() {
        let subject = [&b"ab".repeat(40)[..], b"-abc"].concat();
        for limit in (1..400).chain([5_000, 10_000]) {
            let mut plain = MatchContext::new();
            plain.set_match_limit(limit);
            let mut metered = plain.clone();
            metered.set_work_limit(1 << 40);
            metered.set_interrupt(Some(counting(u32::MAX, 0).1));
            for pattern in [SQUARE, br"(?:a|b)*?-\w(b|c)c", br"\w+-(\w)+$"] {
                assert_eq!(
                    run(pattern, &subject, &metered),
                    run(pattern, &subject, &plain)
                );
            }
        }
    }

    /// Matches with a function that stops the match at its call `last`,
    /// and gives the result and the count of its calls.
    fn stopped(options: u32, pattern: &[u8], subject: &[u8], last: u32) -> (i32, u32) {
        let code = compile(pattern, options, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let (calls, interrupt) = counting(last, PCRE2_ERROR_TIMEOUT);
        let mut context = MatchContext::new();
        context.set_interrupt(Some(interrupt));
        let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(&context));
        (rc, calls.load(Ordering::Relaxed))
    }

    #[test]
    fn long_passes_of_one_opcode_count_as_work() {
        let a = b"a".repeat(6_000);
        let wide = "\u{e9}".repeat(6_000);
        let wide = wide.as_bytes();
        let cases: &[(u32, &[u8], &[u8])] = &[
            // Runs that the next opcode refuses.
            (0, b"a++(?<!a)", &a),
            (0, b"(?i)a++(?<!a)", &a),
            (0, b"[ab]++(?<!a)", &a),
            (0, b"[^b]++(?<!a)", &a),
            (0, br"\w++(?<!a)", &a),
            (0, br"\H++(?<!a)", &a),
            (0, b".++(?<!a)", &a),
            (PCRE2_UTF, b"a++(?<!a)", &a),
            (PCRE2_UTF, b".++(?<!a)", &a),
            (PCRE2_UTF, br"\p{L}++(?<!a)", &a),
            (PCRE2_UTF, "\u{e9}++(?<!\u{e9})".as_bytes(), wide),
            (PCRE2_UTF, "[^\u{100}]++(?<!\u{e9})".as_bytes(), wide),
            (PCRE2_UTF, "[\u{e9}\u{100}]++(?<!\u{e9})".as_bytes(), wide),
            (PCRE2_UTF, br"\X++(?<!\x{e9})", wide),
            // A least count, which makes no frames in the original either.
            (0, br"a{3000}(?<!a)", &a),
            (0, br"(?i)a{3000}(?<!a)", &a),
            (0, br"[^b]{3000}(?<!a)", &a),
            (0, br"\H{3000}(?<!a)", &a),
            (0, br"[ab]{3000}(?<!a)", &a),
            (PCRE2_UTF, br"a{3000}(?<!a)", &a),
            (PCRE2_UTF, br"\p{L}{3000}(?<!a)", &a),
            (PCRE2_UTF, "\u{e9}{3000}(?<!\u{e9})".as_bytes(), wide),
            (PCRE2_UTF, br"\X{3000}(?<!\x{e9})", wide),
        ];
        for &(options, pattern, subject) in cases {
            let text = String::from_utf8_lossy(pattern);
            let (rc, calls) = stopped(options | PCRE2_NO_START_OPTIMIZE, pattern, subject, 100);
            assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 100), "{text}");
        }
    }

    #[test]
    fn short_passes_of_one_opcode_add_up() {
        let a = b"a".repeat(6_000);
        let wide = "\u{e9}".repeat(6_000);
        let cases: &[(u32, &[u8], &[u8])] = &[
            (0, br"a{250}b", &a),
            (0, br"[ab]{250}b", &a),
            (0, br"\w{250}b", &a),
            (PCRE2_UTF, br"\p{L}{250}b", &a),
            (PCRE2_UTF, br"\X{250}b", wide.as_bytes()),
            (PCRE2_UTF, "\u{e9}{125}b".as_bytes(), wide.as_bytes()),
        ];
        for &(options, pattern, subject) in cases {
            let text = String::from_utf8_lossy(pattern);
            let (rc, calls) = stopped(options | PCRE2_NO_START_OPTIMIZE, pattern, subject, 15);
            assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 15), "{text}");
        }
    }

    #[test]
    fn long_back_references_count_as_work() {
        // The reference compares the group with the subject at each step of
        // the backing off.
        let mut subject = b"a".repeat(8_000);
        subject.push(b'b');
        for (options, pattern) in [
            (0, &br"^(a{2000})a*\1c"[..]),
            (PCRE2_CASELESS, br"^(a{2000})a*\1c"),
            (PCRE2_CASELESS | PCRE2_UTF, br"^(a{2000})a*\1c"),
            (0, br"^(a{2})(?:a*\1{1000}c)"),
            (0, br"^(a{2})(?:a*\1{900,1000}+c)"),
        ] {
            let text = String::from_utf8_lossy(pattern);
            let full = options | PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS;
            let (rc, calls) = stopped(full, pattern, &subject, 50);
            assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 50), "{text}");
        }
        // Short repeats add up.
        let pattern = br"^(a{2})(?:a*\1{63}c)";
        assert!(calls(PCRE2_NO_START_OPTIMIZE, pattern, &subject) > 10);
        // A comparison that fails at its start is no work.
        let mut subject = b"a".repeat(4_000);
        subject.extend(b"b".repeat(4_000));
        let (rc, calls) = stopped(0, br"^(a{4000})b*\1c?", &subject, 50);
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
        assert!(calls < 5, "{calls}");
    }

    #[test]
    fn regional_indicators_count_as_work_inside_of_one_repeat() {
        // Each cluster of two counts all of the indicators before it.
        let flags = "\u{1f1e6}".repeat(4_000);
        for pattern in [&br"^\X++$"[..], br"^\X{2000}$", br"^\X+$"] {
            let (rc, calls) = stopped(PCRE2_UTF, pattern, flags.as_bytes(), 100);
            assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 100));
        }
    }

    #[test]
    fn script_runs_and_lookbehinds_count_as_work() {
        let a = b"a".repeat(6_000);
        for pattern in [
            &br"(*sr:\w{1000})(?<!a)"[..],
            br"(?<=a{1000})(?<!a)",
            br"(?<=a{1000}|a{900})(?<!a)",
        ] {
            let text = String::from_utf8_lossy(pattern);
            let (rc, calls) = stopped(PCRE2_UTF | PCRE2_NO_START_OPTIMIZE, pattern, &a, 100);
            assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 100), "{text}");
        }
    }

    #[test]
    fn the_search_for_a_start_counts_as_work() {
        // Each start is far from the last one and fails at once.
        let subject = [&b"-".repeat(1_000)[..], b"ab"].concat().repeat(1_000);
        let (rc, calls) = stopped(0, b"ab(?=b)", &subject, 10);
        assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 10));
    }

    /// The calls of the function in a whole match.
    fn calls(options: u32, pattern: &[u8], subject: &[u8]) -> u32 {
        stopped(options, pattern, subject, u32::MAX).1
    }

    #[test]
    fn a_return_over_many_frames_looks_at_the_work() {
        // Each step back scans to the end without a new frame.
        let a = b"a".repeat(4_000);
        let (rc, calls) = stopped(PCRE2_NO_START_OPTIMIZE, br"^(?:a|b)*\w*+c", &a, 100);
        assert_eq!((rc, calls), (PCRE2_ERROR_TIMEOUT, 100));
    }

    #[test]
    fn long_extended_classes_count_by_their_length() {
        let class = |items| format!(r"^[{}\p{{L}}]++$", r"\p{Lu}\p{Nd}".repeat(items)).into_bytes();
        let wide = "\u{3b1}".repeat(6_000);
        let few = calls(PCRE2_UTF, &class(2), wide.as_bytes());
        let many = calls(PCRE2_UTF, &class(3_000), wide.as_bytes());
        assert!(many > 10 * few.max(1), "{few} {many}");
    }

    #[test]
    fn the_search_for_the_first_line_is_made_once() {
        // With a search at each start this takes 10^10 steps.
        let subject = b"ab".repeat(100_000);
        let code = compile(b"a(?=c)", PCRE2_FIRSTLINE, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut context = MatchContext::new();
        context.set_work_limit(1_000_000);
        let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn the_first_line_ends_at_its_newline() {
        let find = |pattern: &[u8], subject: &[u8], start| {
            let code = compile(pattern, PCRE2_FIRSTLINE, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            match match_pattern(&code, subject, start, 0, &mut data, None) {
                rc if rc > 0 => Some(data.ovector()[0]),
                _ => None,
            }
        };
        assert_eq!(find(b"a(?=c)", b"abab\nac", 0), None);
        assert_eq!(find(b"a(?=c)", b"abac\nac", 0), Some(2));
        assert_eq!(find(b"a(?=c)", b"abab\nac", 5), Some(5));
        assert_eq!(find(b"\na", b"ab\nac", 0), Some(2));
    }

    #[test]
    fn the_match_limit_at_its_end_stays_exact_with_a_function() {
        let mut context = MatchContext::new();
        context.set_match_limit(u32::MAX);
        context.set_interrupt(Some(counting(u32::MAX, 0).1));
        assert_eq!(run(b"(?:a|b)+c", b"ababc", &context), (1, vec![0, 5]));
    }

    #[test]
    fn a_stride_is_never_shorter_than_a_start_position() {
        let interrupt = || 0;
        let settings = MatchSettings::<u8> {
            interrupt: Some(&interrupt),
            ..MatchSettings::default()
        };
        let mut work = Work::new(&settings, &Tally::default(), 0, usize::MAX / 2, 0).unwrap();
        // After a look the match can do the units that it asked for.
        for _ in 0..3 {
            work.check(3).unwrap();
            assert!(work.next >= work.spent + 3);
            work.spent += 3;
        }
    }

    #[test]
    fn each_callout_looks_at_the_function() {
        let code = compile(b"a(?C1)b(?C2)c", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        for last in 1..=2 {
            let (calls, interrupt) = counting(last, PCRE2_ERROR_TIMEOUT);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            context.set_callout(Some(Arc::new(|_: &_| 0)));
            let rc = match_pattern(&code, b"abc", 0, 0, &mut data, Some(&context));
            assert_eq!(rc, PCRE2_ERROR_TIMEOUT);
            assert_eq!(calls.load(Ordering::Relaxed), last);
        }
    }

    #[test]
    fn the_check_of_a_utf_subject_counts_as_work() {
        let subject = b"a".repeat(1_000_000);
        assert_eq!(stopped(0, b"^a", &subject, 1), (1, 0));
        assert_eq!(
            stopped(PCRE2_UTF, b"^a", &subject, 1),
            (PCRE2_ERROR_TIMEOUT, 1)
        );
    }

    #[test]
    fn large_frames_call_the_function_more_often() {
        let calls = |groups: usize| {
            let pattern = [&b"(?:a|b)+c"[..], &b"(x)?".repeat(groups)].concat();
            stopped(
                PCRE2_NO_START_OPTIMIZE,
                &pattern,
                &b"ab".repeat(400),
                u32::MAX,
            )
            .1
        };
        let (few, many) = (calls(1), calls(2_000));
        assert!(many > 5 * few, "{few} {many}");
    }

    #[test]
    fn calls_inside_of_calls_count_as_work() {
        // The first ends all of its calls in one frame after each step back.
        // The second looks through all the open groups for the first group.
        for pattern in [&b"(a(?1)?a|a)+b"[..], b"(a)((?1)(?2)?|z)+c"] {
            let code = compile(pattern, PCRE2_NO_START_OPTIMIZE, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let (calls, interrupt) = counting(u32::MAX, 0);
            let mut context = MatchContext::new();
            context.set_interrupt(Some(interrupt));
            context.set_match_limit(12_000);
            let subject = b"a".repeat(3_000);
            let rc = match_pattern(&code, &subject, 0, 0, &mut data, Some(&context));
            assert_eq!(rc, PCRE2_ERROR_MATCHLIMIT);
            let calls = calls.load(Ordering::Relaxed);
            assert!(calls > 100, "{calls}");
        }
    }

    #[test]
    fn long_patterns_call_the_function_more_often() {
        let calls = |length: usize| {
            let pattern = [&b"(?:a|b)+c"[..], &br"\w".repeat(length)].concat();
            let subject = b"ab".repeat(400);
            stopped(PCRE2_NO_START_OPTIMIZE, &pattern, &subject, u32::MAX).1
        };
        let (few, many) = (calls(1), calls(10_000));
        assert!(many > 5 * few, "{few} {many}");
    }

    /// Replaces each match, and gives the result.
    fn replaced(pattern: &[u8], subject: &[u8], replacement: &[u8], context: &MatchContext) -> i32 {
        let code = compile(pattern, 0, None).unwrap();
        let mut buffer = vec![0; subject.len() * (replacement.len() + 1) + 1];
        let mut length = 0;
        substitute(
            &code,
            subject,
            0,
            PCRE2_SUBSTITUTE_GLOBAL,
            None,
            Some(context),
            replacement,
            &mut buffer,
            &mut length,
        )
    }

    #[test]
    fn the_matches_of_a_substitution_share_their_work() {
        let subject = b"ab".repeat(20_000);
        let mut context = MatchContext::new();
        // One match takes a few units, and all of them far more.
        context.set_work_limit(20_000);
        assert_eq!(run(b"a(b)", &subject, &context).0, 2);
        let result = replaced(b"a(b)", &subject, b"-", &context);
        assert_eq!(result, PCRE2_ERROR_WORKLIMIT);
        context.set_work_limit(1_000_000);
        assert_eq!(replaced(b"a(b)", &subject, b"-", &context), 20_000);

        let (calls, interrupt) = counting(5, PCRE2_ERROR_TIMEOUT);
        let mut context = MatchContext::new();
        context.set_interrupt(Some(interrupt));
        let result = replaced(b"a(b)", &subject, b"-", &context);
        assert_eq!(result, PCRE2_ERROR_TIMEOUT);
        assert_eq!(calls.load(Ordering::Relaxed), 5);
    }

    #[test]
    fn replacements_without_room_count_as_work() {
        let code = compile(b"a", 0, None).unwrap();
        let (calls, interrupt) = counting(50, 1);
        let mut context = MatchContext::new();
        context.set_interrupt(Some(interrupt));
        let mut length = 0;
        let rc = substitute(
            &code,
            &b"a".repeat(200),
            0,
            PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
            None,
            Some(&context),
            &b"x".repeat(40_000),
            &mut [0; 1],
            &mut length,
        );
        assert_eq!(rc, PCRE2_ERROR_CANCELLED);
        assert_eq!(calls.load(Ordering::Relaxed), 50);
    }

    #[test]
    fn long_replacements_count_as_work() {
        let (calls, interrupt) = counting(50, 1);
        let mut context = MatchContext::new();
        context.set_interrupt(Some(interrupt));
        let replacement = b"x".repeat(40_000);
        let result = replaced(b"a", &b"a".repeat(200), &replacement, &context);
        assert_eq!(result, PCRE2_ERROR_CANCELLED);
        assert_eq!(calls.load(Ordering::Relaxed), 50);
    }
}
