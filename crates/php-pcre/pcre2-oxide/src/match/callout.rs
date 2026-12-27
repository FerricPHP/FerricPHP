//! Callouts during a match. After `do_callout()` and the case
//! `OP_CALLOUT` of `match()` in pcre2_match.c, and `pcre2_callout_block`
//! of pcre2.h.

use crate::code_unit::CodeUnit;
use crate::consts::PCRE2_ERROR_INTERNAL;
use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use super::engine::*;
use super::frame::callout_words;
use crate::internal::*;
use crate::match_data::Word;

/// The vector of offsets that a callout sees, `offset_vector` of
/// `pcre2_callout_block`. During a match it is a part of the current
/// backtracking frame, as in the original, which a callout reads in place.
#[derive(Clone, Copy)]
pub struct OffsetVector<'a>(Source<'a>);

#[derive(Clone, Copy)]
enum Source<'a> {
    /// Words of a backtracking frame.
    Frame(&'a [Word]),
    /// The vector of a block of results, which a C program may read
    /// while a match writes it.
    Offsets(&'a [Cell<usize>]),
}

impl<'a> OffsetVector<'a> {
    pub(crate) fn of_frame(words: &'a [Word]) -> Self {
        OffsetVector(Source::Frame(words))
    }

    /// The count of offsets, two for each group.
    pub fn len(&self) -> usize {
        match self.0 {
            Source::Frame(words) => words.len(),
            Source::Offsets(offsets) => offsets.len(),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The offset at an index, or nothing after the end of the vector. A
    /// group that is not set has `PCRE2_UNSET` at both ends.
    pub fn get(&self, index: usize) -> Option<usize> {
        match self.0 {
            Source::Frame(words) => words.get(index).map(Word::whole),
            Source::Offsets(offsets) => offsets.get(index).map(Cell::get),
        }
    }

    /// The offsets from the first one on.
    pub fn iter(&self) -> impl Iterator<Item = usize> + 'a {
        let (words, offsets): (&[Word], &[Cell<usize>]) = match self.0 {
            Source::Frame(words) => (words, &[]),
            Source::Offsets(offsets) => (&[], offsets),
        };
        words
            .iter()
            .map(Word::whole)
            .chain(offsets.iter().map(Cell::get))
    }

    /// A copy of the offsets.
    pub fn to_vec(&self) -> Vec<usize> {
        self.iter().collect()
    }

    /// The address of the first offset, for a C program that reads the
    /// vector as `PCRE2_SIZE` values. A word of a frame is such a value
    /// where a size has eight bytes.
    #[cfg(target_pointer_width = "64")]
    #[doc(hidden)]
    pub fn as_ptr(&self) -> *const usize {
        match self.0 {
            Source::Frame(words) => words.as_ptr().cast(),
            Source::Offsets(offsets) => offsets.as_ptr().cast(),
        }
    }
}

impl<'a> From<&'a [Cell<usize>]> for OffsetVector<'a> {
    fn from(offsets: &'a [Cell<usize>]) -> Self {
        OffsetVector(Source::Offsets(offsets))
    }
}

impl fmt::Debug for OffsetVector<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// What a callout function gets, `pcre2_callout_block` of the original.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CalloutBlock<'a, U: CodeUnit = u8> {
    /// The version of the block, which is 2.
    pub version: u32,
    /// The number of a numbered callout, 255 for an automatic one, 0 for
    /// one with a string.
    pub callout_number: u32,
    /// One more than the highest group that is set.
    pub capture_top: u32,
    /// The most recent group that was set.
    pub capture_last: u32,
    /// The offsets of the groups, two for each, from group 0. The pair of
    /// group 0 is unset, as the match is not complete.
    pub offset_vector: OffsetVector<'a>,
    /// The most recent mark, if any.
    pub mark: Option<&'a [U]>,
    /// The subject of the match.
    pub subject: &'a [U],
    /// The offset at which this try of the match started.
    pub start_match: usize,
    /// The current position in the subject.
    pub current_position: usize,
    /// The offset of the next item in the pattern.
    pub pattern_position: usize,
    /// The length of the next item in the pattern.
    pub next_item_length: usize,
    /// The offset of the string of a callout with a string in the pattern.
    pub callout_string_offset: usize,
    /// The string of a callout with a string.
    pub callout_string: Option<&'a [U]>,
    /// The delimiter that the string starts with in the pattern. The
    /// original finds it in the byte before the string.
    pub callout_string_delimiter: u8,
    /// The code of the pattern, which the mark and the string are parts
    /// of. The C interface hands out pointers that reach the code units
    /// around them, as the original does.
    #[doc(hidden)]
    pub pattern_code: &'a [U],
    /// `PCRE2_CALLOUT_STARTMATCH` for the first callout of a try at a new
    /// position, `PCRE2_CALLOUT_BACKTRACK` after a backtrack.
    pub callout_flags: u32,
}

/// A callout function. A positive result fails the match at this point and
/// zero lets it go on. `PCRE2_ERROR_NOMATCH` ends the match without a match,
/// and a value up to `PCRE2_ERROR_CALLOUT_MAX` ends it with that value as an
/// error. The other negative values end it with `PCRE2_ERROR_CALLOUT`.
pub type Callout<U = u8> = Arc<CalloutFn<U>>;

/// The function behind a `Callout`.
pub type CalloutFn<U = u8> = dyn Fn(&CalloutBlock<U>) -> i32 + Send + Sync;

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Calls the callout function for the callout at `ecode` in the frame
    /// at `f` of the buffer `words`, `do_callout()`. Gives its result, or 0
    /// without a function, and the length of the callout item.
    pub(super) fn do_callout(
        &mut self,
        words: &mut [Word],
        f: usize,
        ecode: usize,
    ) -> (i32, usize) {
        let numbered = self.op(ecode) == OP_CALLOUT;
        let length = self.callout_length(ecode);
        let Some(callout) = self.callout else {
            return (0, length);
        };

        let Some(st) = Stack::at(words, f, self.frame_words) else {
            return (PCRE2_ERROR_INTERNAL, length);
        };
        let frame = st.fr();
        let (offset_top, capture_last, eptr, start_match) = (
            frame.offset_top(),
            frame.capture_last(),
            frame.eptr(),
            frame.start_match(),
        );
        // The offsets start with an unset pair for the whole match. The
        // original passes its vector of offsets from two places before the
        // vector of the frame, where the last two fields of the frame are.
        // They are unset for the call and put back after it, as the
        // original keeps them in `save0` and `save1`.
        let Some(vector) = callout_words(words, f, self.frame_words) else {
            return (PCRE2_ERROR_INTERNAL, length);
        };
        let Some(pair) = vector.first_chunk_mut::<2>() else {
            return (PCRE2_ERROR_INTERNAL, length);
        };
        let saved = std::mem::replace(pair, [Word::UNSET; 2]);
        let mark = self
            .mb
            .nomatch_mark
            .map(|at| self.units(at, crate::reader::unit(self.code, at - 1) as usize));
        let (callout_number, string_offset, string, delimiter) = if numbered {
            (u32::from(self.op(ecode + 1 + 2 * U::LINK_SIZE)), 0, None, 0)
        } else {
            let start = ecode + 1 + 4 * U::LINK_SIZE;
            let string_length = length.saturating_sub(1 + 4 * U::LINK_SIZE + 2);
            (
                0,
                self.link(ecode + 1 + 3 * U::LINK_SIZE),
                Some(self.units(start + 1, string_length)),
                self.op(start),
            )
        };
        let block = CalloutBlock {
            version: 2,
            callout_number,
            capture_top: (offset_top / 2 + 1) as u32,
            capture_last,
            offset_vector: OffsetVector::of_frame(vector),
            mark,
            subject: &self.subject[..self.callout_subject_length],
            start_match,
            current_position: eptr,
            pattern_position: self.link(ecode + 1),
            next_item_length: self.link(ecode + 1 + U::LINK_SIZE),
            callout_string_offset: string_offset,
            callout_string: string,
            callout_string_delimiter: delimiter,
            pattern_code: self.code,
            callout_flags: self.mb.callout_flags,
        };
        let mut rc = crate::internal::callout_result(callout(&block));
        // The function can take any time.
        if let (0, Some(work)) = (rc, &mut self.work) {
            rc = work.look().err().unwrap_or(0);
        }
        self.mb.callout_flags = 0;
        if let Some(pair) = vector.first_chunk_mut() {
            *pair = saved;
        }
        (rc, length)
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// The length of the callout item at `ecode`.
    fn callout_length(&self, ecode: usize) -> usize {
        if self.op(ecode) == OP_CALLOUT {
            U::OP_LENGTHS[usize::from(OP_CALLOUT)]
        } else {
            // A length of zero, which only damaged code has, would keep
            // the match at this item.
            self.link(ecode + 1 + 2 * U::LINK_SIZE).max(1)
        }
    }

    /// The result and the length of the callout at `ecode`, or nothing
    /// when the loop of the engine has to run it first. Without a callout
    /// function the result is 0 at once, as `do_callout()` gives it. A
    /// result that the loop ran for another item is an internal error.
    pub(super) fn callout_ready(&mut self, ecode: usize) -> Result<Option<(i32, usize)>, i32> {
        if self.callout.is_none() {
            return Ok(Some((0, self.callout_length(ecode))));
        }
        match self.callout_result.take() {
            Some(result) if self.callout_at == ecode => Ok(Some(result)),
            Some(_) => Err(PCRE2_ERROR_INTERNAL),
            None => {
                self.callout_at = ecode;
                Ok(None)
            }
        }
    }

    /// `OP_CALLOUT` and `OP_CALLOUT_STR`. A positive result backtracks, a
    /// negative one passes back as an error. The callout gets the words
    /// of the frame as one slice, which a view has in two parts. So the
    /// loop of the engine runs it and comes to the opcode again with the
    /// result.
    pub(super) fn callout_op(&mut self, st: &mut Stack<'_>) -> Flow {
        let Some((rc, length)) = self.callout_ready(st.fr().ecode())? else {
            return Err(Stop::Callout);
        };
        if rc > 0 {
            return FAIL;
        }
        if rc < 0 {
            return Err(Stop::Return(rc));
        }
        st.fm().add_ecode(length);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::consts::*;
    use crate::context::MatchContext;
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;
    use std::sync::Mutex;

    /// Both kinds of vector report their length, print their offsets and
    /// give the address of their first word to a C program.
    #[test]
    fn an_offset_vector_of_a_frame_or_of_results_reads_alike() {
        let mut words = [Word::UNSET; 2];
        words[0].set_whole(3);
        let frame = OffsetVector::of_frame(&words);
        let cells = [Cell::new(3), Cell::new(PCRE2_UNSET)];
        let results = OffsetVector::from(&cells[..]);
        for vector in [frame, results] {
            assert!(!vector.is_empty());
            assert_eq!(format!("{vector:?}"), format!("[3, {PCRE2_UNSET}]"));
        }
        assert!(OffsetVector::of_frame(&[]).is_empty());
        assert!(OffsetVector::from(&cells[..0]).is_empty());
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(frame.as_ptr(), words.as_ptr().cast());
            assert_eq!(results.as_ptr(), cells.as_ptr().cast());
        }
    }

    #[test]
    fn a_callout_sees_the_captures_so_far_and_why_it_runs() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let callout: Callout = Arc::new(move |block: &CalloutBlock| {
            record.lock().unwrap().push((
                block.callout_number,
                block.offset_vector.to_vec(),
                block.offset_vector.len(),
                block.capture_top,
                block.callout_flags,
            ));
            0
        });
        let mut context = MatchContext::new();
        context.set_callout(Some(callout));
        let code = compile(b"(a)(?C1)b|(a)(?C2)c", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"ac", 0, 0, &mut data, Some(&context)),
            3
        );

        // The pair of the whole match is unset. The second callout comes
        // after a backtrack and no longer starts the try.
        let unset = PCRE2_UNSET;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                (
                    1,
                    vec![unset, unset, 0, 1, unset, unset],
                    6,
                    2,
                    PCRE2_CALLOUT_STARTMATCH
                ),
                (
                    2,
                    vec![unset, unset, unset, unset, 0, 1],
                    6,
                    3,
                    PCRE2_CALLOUT_BACKTRACK
                ),
            ]
        );
        // The fields of the frame that the callouts saw as the unset pair
        // are back, and the match has its captures.
        assert_eq!(data.ovector(), [0, 2, unset, unset, 0, 1]);
    }

    /// The callouts of a match on `subject` as the number, the position,
    /// the start of the try and the flags.
    fn callouts(pattern: &[u8], subject: &[u8]) -> Vec<(u32, usize, usize, u32)> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let callout: Callout = Arc::new(move |block: &CalloutBlock| {
            record.lock().unwrap().push((
                block.callout_number,
                block.current_position,
                block.start_match,
                block.callout_flags,
            ));
            0
        });
        let mut context = MatchContext::new();
        context.set_callout(Some(callout));
        let code = compile(pattern, 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        match_pattern(&code, subject, 0, 0, &mut data, Some(&context));
        let seen = seen.lock().unwrap().clone();
        seen
    }

    #[test]
    fn a_backtrack_shows_in_the_flags_after_branches_that_failed_at_once() {
        // The tries at 0 fail in their first characters without frames. The
        // flags of the original show the backtrack all the same.
        assert_eq!(
            callouts(b"ab(?C1)c|xb(?C2)", b"aabc"),
            [(1, 3, 1, PCRE2_CALLOUT_STARTMATCH | PCRE2_CALLOUT_BACKTRACK)]
        );
        assert_eq!(
            callouts(b"(?C1)(?:ab|ax)(?C2)c", b"axc"),
            [
                (1, 0, 0, PCRE2_CALLOUT_STARTMATCH),
                (2, 2, 0, PCRE2_CALLOUT_BACKTRACK)
            ]
        );
    }

    #[test]
    fn a_backtrack_shows_in_the_flags_after_a_try_in_the_first_frame() {
        // The first frame runs the one branch of the pattern. When the try
        // at 0 fails, the original returns from the frame of the branch to
        // the first frame, which is a backtrack for the first callout of
        // the next try. The answers are the ones of the original.
        const START: u32 = PCRE2_CALLOUT_STARTMATCH;
        const BACK: u32 = PCRE2_CALLOUT_BACKTRACK;
        let both = [(1, 0, 0, START), (2, 1, 0, 0), (1, 2, 2, START | BACK)];
        let all = [both[0], both[1], both[2], (2, 3, 2, 0)];
        assert_eq!(callouts(b"(?C1)(a)(?C2)b", b"acab"), all);
        assert_eq!(callouts(b"(?C1)a(?C2)b", b"acab"), all);
        assert_eq!(callouts(b"(?C1)(a)(*THEN)(?C2)b", b"acab"), all);
        assert_eq!(callouts(br"(?C1)\b(a)(?C2)b", b"acab"), both);
    }

    #[test]
    fn a_backtrack_shows_in_the_flags_after_a_lookahead_that_failed_at_once() {
        // A lookahead whose branch fails or matches in its simple opcodes
        // has no frame for the branch. A callout in the branch runs only
        // after the opcodes before it pass, and the one after the
        // lookahead sees the backtrack out of the branch. The answers are
        // the ones of the original, as maint/lookahead_fuzz.py prints them.
        type Seen = &'static [(u32, usize, usize, u32)];
        #[rustfmt::skip]
        let cases: &[(&[u8], &[u8], Seen)] = &[
            (br"(?C1)\w+(?=\d(?C2))(?C3)", b"ab c1", &[(1, 0, 0, 1), (1, 1, 1, 3), (1, 3, 3, 3), (2, 5, 3, 2), (3, 4, 3, 0)]),
            (br"(?C1)\w+(?!\d(?C2))(?C3)", b"a1 b", &[(1, 0, 0, 1), (3, 2, 0, 2)]),
            (b"a(?!b)(?C1)", b"abac", &[(1, 3, 2, 3)]),
            (br"\w+?(?=\d)(?C1)", b"ab1", &[(1, 2, 0, 3)]),
        ];
        for &(pattern, subject, seen) in cases {
            assert_eq!(
                callouts(pattern, subject),
                seen,
                "{}",
                pattern.escape_ascii()
            );
        }
    }

    #[test]
    fn a_callout_with_the_code_of_accept_is_an_error() {
        // The internal codes of the matcher are reserved, so a callout
        // cannot pass one off as an (*ACCEPT) in a lookahead.
        let callout: Callout = Arc::new(|_: &CalloutBlock| -999);
        let mut context = MatchContext::new();
        context.set_callout(Some(callout));
        for rest in ["a*b", "[ab]*b", "(?:b|a1)"] {
            let pattern = format!("(?:(?:(?=(a)(*ACCEPT))zz|(?:a|x){rest}|q)|a)(?=(?C1)x)");
            let code = compile(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            let rc = match_pattern(&code, b"aac", 0, 0, &mut data, Some(&context));
            assert_eq!(rc, PCRE2_ERROR_CALLOUT, "{rest}");
        }
    }
}
