//! One match attempt at one start position, `match()` of pcre2_match.c.
//!
//! The original keeps its backtracking points in a vector of frames on the
//! heap instead of the stack. `RMATCH` adds a frame and goes on with the
//! code of a group or with the rest of the pattern. `RRETURN` drops back
//! to an earlier frame and jumps to the place after the `RMATCH` that made
//! the frame after it. Here the opcodes of a frame run one after another
//! on a view of the frames until one of them stops the run. `Stop::Recurse`
//! makes the new frame and notes in the current one where it resumes, and
//! `resume()` takes the work up there when the new frame returns.

use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::*;
use crate::match_data::WORD_BYTES;
use crate::memory::Block;
use crate::newline::{Newline, NLTYPE_FIXED};
use crate::r#match::PARTIAL_STREAM;
use crate::reader;

use super::failures::Failures;
use super::frame::{first_frame, first_place, unset_captures};
pub(crate) use super::frame::{FrameMut, Stack, HEADER_WORDS};
use super::hot::TryStart;
use super::work::{Work, UNITS_PER_WORK};
pub(crate) use crate::match_data::{Frames, Results};

/// The results of `match()` and of its inner steps. The negative ones pass
/// a backtracking verb up to the level that handles it.
pub(crate) const MATCH_MATCH: i32 = 1;
pub(crate) const MATCH_NOMATCH: i32 = 0;
pub(crate) const MATCH_ACCEPT: i32 = -999;
pub(crate) const MATCH_KETRPOS: i32 = -998;
pub(crate) const MATCH_COMMIT: i32 = -997;
pub(crate) const MATCH_PRUNE: i32 = -996;
pub(crate) const MATCH_SKIP: i32 = -995;
pub(crate) const MATCH_SKIP_ARG: i32 = -994;
pub(crate) const MATCH_THEN: i32 = -993;

/// The kinds of frames that start a group. The low 16 bits have the number
/// of a capture group or of a called group.
pub(crate) const GF_CAPTURE: u32 = 0x0001_0000;
pub(crate) const GF_NOCAPTURE: u32 = 0x0002_0000;
pub(crate) const GF_CONDASSERT: u32 = 0x0003_0000;
pub(crate) const GF_RECURSE: u32 = 0x0004_0000;
/// The frame of a branch of an assertion other than a condition.
pub(crate) const GF_ASSERT: u32 = 0x0005_0000;
pub(crate) const GF_IDMASK: u32 = 0xffff_0000;
pub(crate) const GF_DATAMASK: u32 = 0x0000_ffff;

/// The current recursion when the match is in none.
pub(crate) const RECURSE_UNSET: u32 = u32::MAX;

/// The places where a frame resumes after `RMATCH`, with the numbers of
/// the original.
pub(crate) const RM1: u8 = 1;
pub(crate) const RM2: u8 = 2;
pub(crate) const RM3: u8 = 3;
pub(crate) const RM4: u8 = 4;
pub(crate) const RM5: u8 = 5;
pub(crate) const RM6: u8 = 6;
pub(crate) const RM7: u8 = 7;
pub(crate) const RM8: u8 = 8;
pub(crate) const RM9: u8 = 9;
pub(crate) const RM10: u8 = 10;
pub(crate) const RM11: u8 = 11;
pub(crate) const RM12: u8 = 12;
pub(crate) const RM13: u8 = 13;
pub(crate) const RM14: u8 = 14;
pub(crate) const RM15: u8 = 15;
pub(crate) const RM16: u8 = 16;
pub(crate) const RM17: u8 = 17;
pub(crate) const RM18: u8 = 18;
pub(crate) const RM19: u8 = 19;
pub(crate) const RM20: u8 = 20;
pub(crate) const RM21: u8 = 21;
pub(crate) const RM22: u8 = 22;
pub(crate) const RM23: u8 = 23;
pub(crate) const RM24: u8 = 24;
pub(crate) const RM25: u8 = 25;
pub(crate) const RM26: u8 = 26;
pub(crate) const RM27: u8 = 27;
pub(crate) const RM28: u8 = 28;
pub(crate) const RM29: u8 = 29;
pub(crate) const RM30: u8 = 30;
pub(crate) const RM31: u8 = 31;
pub(crate) const RM32: u8 = 32;
pub(crate) const RM33: u8 = 33;
pub(crate) const RM34: u8 = 34;
pub(crate) const RM35: u8 = 35;
pub(crate) const RM36: u8 = 36;
pub(crate) const RM37: u8 = 37;
pub(crate) const RM38: u8 = 38;
pub(crate) const RM39: u8 = 39;
pub(crate) const RM100: u8 = 100;
pub(crate) const RM101: u8 = 101;
pub(crate) const RM102: u8 = 102;
pub(crate) const RM103: u8 = 103;
pub(crate) const RM200: u8 = 200;
pub(crate) const RM201: u8 = 201;
pub(crate) const RM202: u8 = 202;
pub(crate) const RM203: u8 = 203;
pub(crate) const RM204: u8 = 204;
pub(crate) const RM205: u8 = 205;
pub(crate) const RM206: u8 = 206;
pub(crate) const RM207: u8 = 207;
pub(crate) const RM208: u8 = 208;
pub(crate) const RM209: u8 = 209;
pub(crate) const RM210: u8 = 210;
pub(crate) const RM211: u8 = 211;
pub(crate) const RM212: u8 = 212;
pub(crate) const RM213: u8 = 213;
pub(crate) const RM214: u8 = 214;
pub(crate) const RM215: u8 = 215;
pub(crate) const RM216: u8 = 216;
pub(crate) const RM217: u8 = 217;
pub(crate) const RM218: u8 = 218;
pub(crate) const RM219: u8 = 219;
pub(crate) const RM220: u8 = 220;
pub(crate) const RM221: u8 = 221;
pub(crate) const RM222: u8 = 222;
pub(crate) const RM223: u8 = 223;
pub(crate) const RM224: u8 = 224;

/// The least size of the buffer of frames in bytes, `START_FRAMES_SIZE`.
pub(crate) const START_FRAMES_SIZE: usize = 20480;
/// The count of words that are made ready in one step when the frames
/// reach a part of their buffer for the first time. The original uses the
/// memory as it comes. The port writes zeros to it first, and a part of a
/// large buffer that no match reaches is left alone.
pub(crate) const READY_STEP: usize = 512;

/// What ends the run of the opcodes of a frame one after another. It
/// stays small enough to be returned in a register, which matters for each
/// opcode.
pub(crate) enum Stop {
    /// `RMATCH`, made by `Matcher::rmatch()`, which writes the place to
    /// resume at in the current frame and keeps the other arguments in the
    /// matcher.
    Recurse,
    /// `RRETURN`. The frame gives its result back to the frame before.
    Return(i32),
    /// A return from `match()` at once with a result or an error, as a
    /// direct return of the original.
    Exit(i32),
    /// The opcode asks for the callout at `callout_at` and comes again.
    Callout,
    /// (*ACCEPT) in a call, after which the frame at `jump_to` goes on.
    Jump,
}

/// What an opcode gives the loop of the engine: nothing, when the opcode
/// at the code position of the frame comes next, or what stops the run.
pub(crate) type Flow = Result<(), Stop>;

/// A failure that backtracks.
pub(crate) const FAIL: Flow = Err(Stop::Return(MATCH_NOMATCH));

impl MatchBlock {
    /// Goes on with another end of the subject. In a part of a stream the
    /// end of a substring is final, so nothing more can come after it.
    #[inline(always)]
    pub fn set_end(&mut self, end: usize, true_end: usize) {
        self.end_subject = end;
        self.true_end_subject = true_end;
        if let Some(part_end) = self.part_end {
            self.partial = if end == part_end { PARTIAL_STREAM } else { 0 };
        }
    }
}

impl From<i32> for Stop {
    /// An error of a helper ends the match.
    #[inline(always)]
    fn from(rc: i32) -> Self {
        Stop::Exit(rc)
    }
}

/// The arguments of `RMATCH` for the new frame, which goes on at `ecode`
/// with a group frame type or 0.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Rmatch {
    pub ecode: usize,
    /// The subject position at which the new frame starts, when its simple
    /// opcodes were run already. `PCRE2_UNSET` leaves the position of the
    /// current frame.
    pub eptr: usize,
    pub group: u32,
}

/// The data that does not change between the frames of a match,
/// `match_block` of the original.
#[derive(Debug, Clone)]
pub(crate) struct MatchBlock {
    pub heap_limit: u32,
    pub match_limit: u32,
    /// The count of frames at which the match stops to look at its limits.
    /// It is the match limit, or less in a match that looks at its work on
    /// the way.
    pub count_stop: u32,
    /// A return to a frame before this offset looks at the work.
    pub look_below: usize,
    /// The code units that the opcodes can still pass over before the match
    /// looks at its work.
    pub pass_room: usize,
    pub match_limit_depth: u32,
    /// The count of frames made so far.
    pub match_call_count: u32,
    /// The match reached the end of the subject, for partial matching.
    pub hitend: bool,
    /// The pattern has (*THEN).
    pub hasthen: bool,
    /// An empty string may give a hard partial match.
    pub allowemptypartial: bool,
    /// `\K` may stand in a lookaround.
    pub allowlookaroundbsk: bool,
    pub start_offset: usize,
    /// The count of offsets in use at the end of a match.
    pub end_offset_top: usize,
    /// 0 for no partial matching, 1 for soft, 2 for hard, and
    /// `PARTIAL_STREAM`.
    pub partial: u16,
    /// The end of a part of a stream, where the text can go on.
    pub part_end: Option<usize>,
    pub bsr_convention: u16,
    /// The start of the part of the subject that was checked for UTF. A
    /// lookbehind cannot go back further.
    pub check_subject: usize,
    /// The end of the subject that the match may use.
    pub end_subject: usize,
    /// The real end of the subject.
    pub true_end_subject: usize,
    /// The position at the end of a match.
    pub end_match_ptr: usize,
    /// The earliest and the latest character that the match looked at.
    pub start_used_ptr: usize,
    pub last_used_ptr: usize,
    /// The mark for a match and for a failed match.
    pub mark: Option<usize>,
    pub nomatch_mark: Option<usize>,
    /// The code position of the verb that a backtrack passes back.
    pub verb_ecode_ptr: usize,
    /// The position in the subject that (*SKIP) passes back.
    pub verb_skip_ptr: usize,
    /// The position in the code of the name that (*SKIP:NAME) passes back.
    /// The original keeps it in the same field as the position.
    pub verb_skip_name: usize,
    /// The group of the innermost recursion when a verb passed its code
    /// back.
    pub verb_current_recurse: u32,
    /// The options of the match and of the pattern.
    pub moptions: u32,
    pub poptions: u32,
    pub skip_arg_count: u32,
    pub ignore_skip_arg: u32,
    pub newline: Newline,
    /// The flags for the next callout.
    pub callout_flags: u32,
}

/// One match of a pattern against a subject. It keeps the match block
/// over the attempts at all start positions. The buffer of the frames,
/// `match_data->heapframes`, comes to `run()` from outside, and the opcodes
/// see it through a view.
pub(crate) struct Matcher<'a, U: CodeUnit, D: Frames + Results<U>> {
    /// The pattern. A copy of the view here makes the start of each match
    /// slower by a few nanoseconds.
    pub re: &'a RealCode<'a, U>,
    /// The compiled code. Positions in the code index it.
    pub code: &'a [U],
    pub subject: &'a [U],
    pub mb: MatchBlock,
    pub utf: bool,
    pub ucp: bool,
    /// The look that a try can have before its first frame is made.
    pub first_look: super::hot::FirstLook,
    /// The block of results, which gives a larger buffer when the frames
    /// need one and gets the offsets of a match.
    pub data: &'a mut D,
    /// The count of words of a frame, `frame_size` of the original in
    /// words: the fields and the vector of offsets.
    pub frame_words: usize,
    /// The count of offsets in the vector of a frame.
    pub ovec_len: usize,
    /// The size of the buffer in bytes, `match_data->heapframes_size`.
    pub heapframes_size: usize,
    /// A new frame at an offset below this one has its room in the buffer,
    /// so that a new frame needs one test. `make_room()` moves it up.
    pub frames_ready: usize,
    /// The frame of an (*ACCEPT) in an assertion, with its captures.
    pub assert_accept_frame: Option<usize>,
    /// The frame that goes on after `Stop::Jump`.
    pub jump_to: usize,
    /// The pattern has one branch, which the first frame of a try runs in
    /// place as a capture group of one branch does.
    pub first_in_place: bool,
    /// The end of the branch before the closing of a group.
    pub branch_end: Option<usize>,
    /// The arguments of the last `Stop::Recurse`.
    pub rmatch: Rmatch,
    /// The callout function of the match context, the part of the subject
    /// that callouts see, all of the length passed to the match.
    pub callout: Option<&'a super::callout::CalloutFn<U>>,
    pub callout_subject_length: usize,
    /// The code position of the callout that an opcode asks for, and the
    /// result and the length of that callout for the opcode when it comes
    /// again.
    pub callout_at: usize,
    pub callout_result: Option<(i32, usize)>,
    /// The work of a match with a budget or a function to stop it.
    pub work: Option<&'a mut Work<'a>>,
    /// The places that failed, for a match that uses them.
    pub failures: Option<&'a mut Failures>,
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// `RMATCH`. A new frame goes on at `ecode`, with a group frame type
    /// or 0, and the current frame resumes at `rm` when it returns.
    #[inline(always)]
    pub fn rmatch(&mut self, st: &mut Stack<'_>, ecode: usize, rm: u8, group: u32) -> Flow {
        st.fm().set_return_id(rm);
        self.rmatch = Rmatch {
            ecode,
            eptr: PCRE2_UNSET,
            group,
        };
        Err(Stop::Recurse)
    }

    /// `RMATCH` after `frame_start()` ran the simple opcodes at the start
    /// of the new frame, to the positions after them.
    #[inline(always)]
    pub fn rmatch_at(
        &mut self,
        st: &mut Stack<'_>,
        (ecode, eptr): (usize, usize),
        rm: u8,
        group: u32,
    ) -> Flow {
        st.fm().set_return_id(rm);
        self.rmatch = Rmatch { ecode, eptr, group };
        Err(Stop::Recurse)
    }

    /// The code unit at a position of the code.
    pub fn op(&self, pos: usize) -> u8 {
        reader::op(self.code, pos)
    }

    /// A link in the code, `GET`.
    pub fn link(&self, pos: usize) -> usize {
        reader::link(self.code, pos)
    }

    /// A number of `IMM2_SIZE` code units in the code, `GET2`.
    pub fn imm2(&self, pos: usize) -> u32 {
        reader::imm2(self.code, pos)
    }

    /// The length of the item at a position of the code. An opcode that
    /// only damaged code has counts as one code unit.
    pub fn op_length(&self, pos: usize) -> usize {
        U::OP_LENGTHS
            .get(usize::from(self.op(pos)))
            .copied()
            .unwrap_or(1)
    }

    /// Code units of the pattern, such as a name or a character. Damaged
    /// code can lead past the end of the code, where there are none.
    pub fn units(&self, pos: usize, length: usize) -> &[U] {
        self.code
            .get(pos..pos.saturating_add(length))
            .unwrap_or_default()
    }

    /// The lower case of a character by the tables of the pattern, which
    /// cover the characters below 256. The others stay as they are,
    /// `TABLE_GET(c, mb->lcc, c)`.
    pub fn lcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.re.tables[LCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    /// The other case of a character by the tables of the pattern,
    /// `TABLE_GET(c, mb->fcc, c)`.
    pub fn fcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.re.tables[FCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    pub fn ctypes(&self, c: u32) -> u8 {
        self.re.tables[CTYPES_OFFSET + c as usize]
    }

    /// The entry of a character in the table of character types, which is
    /// 0 for a character above 255.
    #[inline(always)]
    pub fn ctype_bits(&self, c: u32) -> u8 {
        if c <= 255 {
            self.ctypes(c)
        } else {
            0
        }
    }

    /// Tests for a newline at a position, `IS_NEWLINE`. A newline of a
    /// varying kind leaves its length in the match block, as in the
    /// original.
    pub fn is_newline(&mut self, ptr: usize) -> bool {
        let end = self.mb.end_subject;
        match self.mb.newline.at(&self.subject[..end], ptr, self.utf) {
            Some(length) => {
                if self.mb.newline.nltype != NLTYPE_FIXED {
                    self.mb.newline.nllen = length;
                }
                true
            }
            None => false,
        }
    }

    /// Tests for a newline before a position, `WAS_NEWLINE`, which looks
    /// back as far as the start of the subject.
    // php-pcre: not only as far as `check_subject`, as in `Newline::before`.
    pub fn was_newline(&mut self, ptr: usize) -> bool {
        let nl = self.mb.newline;
        if nl.nltype != NLTYPE_FIXED {
            let found = crate::newline::was_newline(self.subject, ptr, nl.nltype, 0, self.utf);
            return match found {
                Some(length) => {
                    self.mb.newline.nllen = length;
                    true
                }
                None => false,
            };
        }
        ptr >= nl.nllen
            && self.subject[ptr - nl.nllen].to_u32() == u32::from(nl.nl[0])
            && (nl.nllen == 1 || self.subject[ptr - nl.nllen + 1].to_u32() == u32::from(nl.nl[1]))
    }

    /// Notes a partial match at the end of the subject, `SCHECK_PARTIAL`.
    /// A hard partial match ends the match.
    pub fn scheck_partial(&mut self, st: &Stack<'_>) -> Result<(), i32> {
        if self.mb.partial != 0
            && (st.fr().eptr() > self.mb.start_used_ptr || self.mb.allowemptypartial)
        {
            self.mb.hitend = true;
            if self.mb.partial > 1 {
                return Err(PCRE2_ERROR_PARTIAL);
            }
        }
        Ok(())
    }

    /// `CHECK_PARTIAL`, for a position that may be before the end.
    pub fn check_partial(&mut self, st: &Stack<'_>) -> Result<(), i32> {
        if st.fr().eptr() >= self.mb.end_subject {
            self.scheck_partial(st)?;
        }
        Ok(())
    }

    /// Ends a match in a part of a stream at the end of the subject, where
    /// a partial match of the original takes the end as it is.
    pub fn part_end(&mut self) -> Result<(), i32> {
        if self.mb.partial == PARTIAL_STREAM {
            return self.hit_end();
        }
        Ok(())
    }

    /// Notes the end of the subject for a partial match, which a hard
    /// partial match returns at once.
    pub fn hit_end(&mut self) -> Result<(), i32> {
        if self.mb.partial != 0 {
            self.mb.hitend = true;
            if self.mb.partial > 1 {
                return Err(PCRE2_ERROR_PARTIAL);
            }
        }
        Ok(())
    }

    /// Tells whether one more frame can be counted right away. Without
    /// that the frame is made by `between_views()`, which looks at the
    /// match limit and at the work of the match. The paths that count a
    /// frame without making it, or make it in place, leave it to that as
    /// they do when the buffer has no room. So none of them goes on after
    /// a look at the work, which would cost each frame some instructions.
    #[inline(always)]
    pub(super) fn can_count(&self) -> bool {
        self.mb.match_call_count < self.mb.count_stop
    }

    /// Counts a new frame after `can_count()`, with the limit on the depth
    /// of frames, the rest of `NEW_FRAME` of the original.
    #[inline(always)]
    pub(super) fn count_frame(&mut self, rdepth: u32) -> Result<(), i32> {
        self.mb.match_call_count += 1;
        if rdepth >= self.mb.match_limit_depth {
            return Err(PCRE2_ERROR_DEPTHLIMIT);
        }
        Ok(())
    }
}

/// Goes on with the next opcode in the loop of `run()`, or gives what
/// stops the run of the opcodes.
macro_rules! go {
    ($flow:expr) => {
        match $flow {
            Ok(()) => continue,
            Err(stop) => stop,
        }
    };
}

/// Runs the opcode `$op` at the code position of the current frame and
/// gives what stops the run. The table stands in the loop of `run()`
/// itself, as the opcodes of the original are cases of one function. An
/// opcode that goes on with the next one continues the loop at once, as
/// `break` in a case of the original does. A function that gives the flow
/// of the opcode made the matches slower by 2 percent on average and a
/// short match by 7 percent. Each opcode has its name here, because the
/// opcodes of a range pattern are told apart by compares after the jump of
/// the table.
macro_rules! execute {
    ($core:ident, $st:ident, $op:ident) => {
        match $op {
            OP_CLOSE => go!($core.close(&mut $st)),
            OP_ASSERT_ACCEPT | OP_ACCEPT | OP_END => go!($core.end(&mut $st, $op)),
            OP_ANY | OP_ALLANY | OP_ANYBYTE => go!($core.any(&mut $st, $op)),
            OP_CHAR => go!($core.char(&mut $st)),
            OP_CHARI => go!($core.chari(&mut $st)),
            OP_NOT | OP_NOTI => go!($core.not(&mut $st, $op)),
            OP_STAR | OP_MINSTAR | OP_PLUS | OP_MINPLUS | OP_QUERY | OP_MINQUERY | OP_UPTO
            | OP_MINUPTO | OP_EXACT | OP_POSSTAR | OP_POSPLUS | OP_POSQUERY | OP_POSUPTO
            | OP_STARI | OP_MINSTARI | OP_PLUSI | OP_MINPLUSI | OP_QUERYI | OP_MINQUERYI
            | OP_UPTOI | OP_MINUPTOI | OP_EXACTI | OP_POSSTARI | OP_POSPLUSI | OP_POSQUERYI
            | OP_POSUPTOI => {
                go!($core.char_repeat(&mut $st, $op))
            }
            OP_NOTSTAR | OP_NOTMINSTAR | OP_NOTPLUS | OP_NOTMINPLUS | OP_NOTQUERY
            | OP_NOTMINQUERY | OP_NOTUPTO | OP_NOTMINUPTO | OP_NOTEXACT | OP_NOTPOSSTAR
            | OP_NOTPOSPLUS | OP_NOTPOSQUERY | OP_NOTPOSUPTO | OP_NOTSTARI | OP_NOTMINSTARI
            | OP_NOTPLUSI | OP_NOTMINPLUSI | OP_NOTQUERYI | OP_NOTMINQUERYI | OP_NOTUPTOI
            | OP_NOTMINUPTOI | OP_NOTEXACTI | OP_NOTPOSSTARI | OP_NOTPOSPLUSI | OP_NOTPOSQUERYI
            | OP_NOTPOSUPTOI => {
                go!($core.not_repeat(&mut $st, $op))
            }
            OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEQUERY
            | OP_TYPEMINQUERY | OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEEXACT | OP_TYPEPOSSTAR
            | OP_TYPEPOSPLUS | OP_TYPEPOSQUERY | OP_TYPEPOSUPTO => {
                go!($core.type_repeat(&mut $st, $op))
            }
            OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => go!($core.class(&mut $st)),
            OP_PROP | OP_NOTPROP => go!($core.prop(&mut $st, $op)),
            OP_EXTUNI => go!($core.extuni(&mut $st)),
            OP_NOT_DIGIT | OP_DIGIT | OP_NOT_WHITESPACE | OP_WHITESPACE | OP_NOT_WORDCHAR
            | OP_WORDCHAR => {
                go!($core.char_type(&mut $st, $op))
            }
            OP_ANYNL => go!($core.anynl(&mut $st)),
            OP_NOT_HSPACE | OP_HSPACE | OP_NOT_VSPACE | OP_VSPACE => {
                go!($core.space(&mut $st, $op))
            }
            OP_BRA => go!($core.bra(&mut $st)),
            OP_CBRA | OP_SCBRA => go!($core.capture_group(&mut $st)),
            OP_ONCE | OP_SCRIPT_RUN | OP_SBRA => go!($core.group_loop(&mut $st, GF_NOCAPTURE)),
            OP_ALT => go!($core.alt(&mut $st)),
            OP_RECURSE => go!($core.recursion(&mut $st)),
            // The list of groups after a call is read at the end of the
            // call, and the match goes on after it.
            OP_CREF => Stop::Exit(PCRE2_ERROR_INTERNAL),
            OP_ASSERT | OP_ASSERTBACK | OP_ASSERT_NA | OP_ASSERTBACK_NA => {
                go!($core.assert(&mut $st))
            }
            OP_ASSERT_NOT | OP_ASSERTBACK_NOT => go!($core.assert_not(&mut $st)),
            OP_ASSERT_SCS => go!($core.assert_scs(&mut $st)),
            OP_COND | OP_SCOND => go!($core.cond(&mut $st)),
            OP_REVERSE => go!($core.reverse(&mut $st)),
            OP_VREVERSE => go!($core.vreverse(&mut $st)),
            OP_FAIL => Stop::Return(MATCH_NOMATCH),
            OP_CALLOUT | OP_CALLOUT_STR => go!($core.callout_op(&mut $st)),
            OP_MARK | OP_COMMIT | OP_COMMIT_ARG | OP_PRUNE | OP_PRUNE_ARG | OP_SKIP
            | OP_SKIP_ARG | OP_THEN | OP_THEN_ARG => go!($core.verb(&mut $st, $op)),
            OP_REF | OP_REFI | OP_DNREF | OP_DNREFI => go!($core.reference(&mut $st, $op)),
            OP_BRAZERO => go!($core.brazero(&mut $st)),
            OP_BRAMINZERO => go!($core.braminzero(&mut $st)),
            OP_SKIPZERO => go!($core.skipzero(&mut $st)),
            OP_BRAPOSZERO | OP_BRAPOS | OP_SBRAPOS | OP_CBRAPOS | OP_SCBRAPOS => {
                go!($core.brapos(&mut $st, $op))
            }
            OP_KET | OP_KETRMIN | OP_KETRMAX | OP_KETRPOS => go!($core.ket(&mut $st, $op)),
            OP_CIRC | OP_SOD | OP_DOLL | OP_EOD | OP_EODN | OP_CIRCM | OP_DOLLM | OP_SOM => {
                go!($core.anchor(&mut $st, $op))
            }
            OP_SET_SOM => {
                let mut frame = $st.fm();
                frame.set_start_match(frame.eptr());
                frame.add_ecode(1);
                continue;
            }
            OP_NOT_WORD_BOUNDARY
            | OP_WORD_BOUNDARY
            | OP_NOT_UCP_WORD_BOUNDARY
            | OP_UCP_WORD_BOUNDARY => go!($core.word_boundary(&mut $st, $op)),
            // The compiler writes no other opcode.
            _ => Stop::Exit(PCRE2_ERROR_INTERNAL),
        }
    };
}

/// What the matcher does between two views of the frames, with the buffer
/// in one piece.
enum Whole {
    /// A new frame that the buffer has no room for, or that comes when the
    /// match has to look at its limits.
    Recurse,
    /// A callout, which gets the words of the frame as one slice.
    Callout,
}

/// Marks the branch that calls it as a rare one, as `std::hint::cold_path()`
/// of Rust 1.95 does.
#[cold]
#[inline(always)]
fn cold_path() {}

/// Sets up a frame to go on at `ecode`, `NEW_FRAME` of the original.
/// `place` is the offset of the frame in the buffer and the count of
/// words of a frame.
#[inline(always)]
fn start_frame(frame: &mut FrameMut<'_>, (index, words): (usize, usize), ecode: usize, group: u32) {
    frame.set_group_frame_type(group);
    frame.set_ecode(ecode);
    frame.set_back_frame(words);
    if group != 0 {
        frame.set_last_group_offset(index);
        if group & GF_IDMASK == GF_RECURSE {
            frame.set_current_recurse(group & GF_DATAMASK);
        }
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Runs the pattern at one start position with its frames in `frames`.
    /// Returns `MATCH_MATCH`, `MATCH_NOMATCH`, a verb that reached the top
    /// or an error. `start` is what `fails_at_once()` found out about the
    /// try.
    pub fn run(&mut self, frames: &mut D::Buffer, start_eptr: usize, start: TryStart) -> i32 {
        // The ways out before the loop are cold ones. The compiler weighs
        // the opcodes in the loop against the entry of the function, and
        // it leaves the ones that look rare out of line.
        let frame_words = self.frame_words;
        // The frame of a branch starts as a copy of the first frame, whose
        // captures are never set in the original, `pcre2_match()`. Here
        // the first frame runs the one branch of the pattern itself, so an
        // earlier try may have set them.
        if self.first_in_place {
            match frames.ready_mut().get_mut(HEADER_WORDS..frame_words) {
                Some(captures) => unset_captures(captures),
                None => {
                    cold_path();
                    return PCRE2_ERROR_INTERNAL;
                }
            }
        }
        let Some(mut first) = first_frame(frames.ready_mut()) else {
            cold_path();
            return PCRE2_ERROR_INTERNAL;
        };
        first.set_rdepth(0);
        first.set_extra(0);
        first.set_capture_last(0);
        first.set_current_recurse(RECURSE_UNSET);
        first.set_start_match(start_eptr);
        first.set_eptr(start_eptr);
        first.set_mark(None);
        first.set_offset_top(0);
        first.set_last_group_offset(PCRE2_UNSET);
        start_frame(&mut first, (0, frame_words), 0, 0);
        self.branch_end = None;
        // `start_count()` leaves room in the count for the first two frames
        // of a try, unless the match limit is below that.
        if !self.can_count() {
            cold_path();
            return PCRE2_ERROR_MATCHLIMIT;
        }
        if let Err(rc) = self.count_frame(0) {
            cold_path();
            return rc;
        }

        // The offset of the current frame in the buffer, in words.
        let mut f = 0;
        // The first frame has `OP_BRA` of the whole pattern, which makes a
        // frame for its first branch, pcre2_match.c `OP_BRA` and
        // `GROUPLOOP`. When the start of that frame is known and the
        // buffer has its room, the try starts in it. Otherwise it starts
        // at `OP_BRA`, which makes the room.
        match start.first_branch() {
            Some((ecode, eptr)) if frame_words < self.frames_ready => {
                if !self.can_count() {
                    cold_path();
                    return PCRE2_ERROR_MATCHLIMIT;
                }
                if self.first_in_place {
                    // The first frame goes on as the frame of the one
                    // branch of the pattern, as `open_in_place()` does it
                    // for a group. The branch counts as a frame that is
                    // made.
                    if let Err(rc) = self.count_frame(1) {
                        cold_path();
                        return rc;
                    }
                    first.set_rdepth(1);
                    // A frame has two words for each of 65535 groups at
                    // most.
                    first.set_extra(frame_words as u32);
                    first.set_ecode(ecode);
                    if eptr != PCRE2_UNSET {
                        first.set_eptr(eptr);
                    }
                    // The place of the branch has the start of the try,
                    // from which the first frame returns in the original.
                    // It is the first place of the frame.
                    let Some(mut place) = first_place(frames.ready_mut(), frame_words) else {
                        return PCRE2_ERROR_INTERNAL;
                    };
                    place.set_eptr(start_eptr);
                    place.set_start_match(0);
                } else {
                    // The first frame stays as the group loop leaves it.
                    first.set_op(OP_BRA);
                    first.set_return_id(RM2);
                    first.op_bra().set_frame_type(0);
                    let Some(mut st) = Stack::at(frames.ready_mut(), 0, frame_words) else {
                        return PCRE2_ERROR_INTERNAL;
                    };
                    f = frame_words;
                    let branch = Rmatch {
                        ecode,
                        eptr,
                        group: 0,
                    };
                    if let Err(rc) = self.recurse(&mut st, f, branch) {
                        return rc;
                    }
                }
            }
            _ => {}
        }
        // The result of the frames after the current one, when the match
        // comes back to it.
        let mut resume = None;
        loop {
            // The opcodes run here on a view of one frame. A new frame, a
            // return and a jump make another view.
            let whole = {
                let Some(mut st) = Stack::at(frames.ready_mut(), f, frame_words) else {
                    return PCRE2_ERROR_INTERNAL;
                };
                let stop = 'ops: {
                    if let Some(rrc) = resume.take() {
                        let rm = st.fr().return_id();
                        if let Err(stop) = self.resume(&mut st, rm, rrc) {
                            break 'ops stop;
                        }
                    }
                    loop {
                        let op = self.op(st.fr().ecode());
                        st.fm().set_op(op);
                        break 'ops execute!(self, st, op);
                    }
                };
                match stop {
                    // The new frame comes after the places of the groups
                    // that the current one runs in place.
                    Stop::Recurse => {
                        let extra = st.fr().extra() as usize;
                        if !self.can_count() {
                            // The limits are looked at with the buffer in
                            // one piece.
                        } else if extra == 0 {
                            if f + frame_words < self.frames_ready {
                                f += frame_words;
                                if let Err(rc) = self.recurse(&mut st, f, self.rmatch) {
                                    return rc;
                                }
                                continue;
                            }
                        } else if f + frame_words + extra < self.frames_ready {
                            f += frame_words + extra;
                            if let Err(rc) = self.recurse_after(&mut st, extra, self.rmatch) {
                                return rc;
                            }
                            continue;
                        }
                        Whole::Recurse
                    }
                    // RETURN_SWITCH of the original.
                    Stop::Return(rrc) => {
                        let frame = st.fr();
                        let (eptr, extra, back_frame) =
                            (frame.eptr(), frame.extra(), frame.back_frame());
                        if eptr > self.mb.last_used_ptr {
                            self.mb.last_used_ptr = eptr;
                        }
                        // The frames of the groups that this one ran in
                        // place return after it in the original, each
                        // from the start of its group.
                        if extra != 0 {
                            self.passed_starts(&st, extra as usize);
                        }
                        // A frame goes back to a frame before it. The first
                        // frame, at the start of the buffer, has none, and
                        // its return ends the try. Its depth does not tell
                        // it, as a frame that ran a group in place has the
                        // depth of the frame of the branch.
                        let back = f.wrapping_sub(back_frame);
                        if back >= f {
                            return if f == 0 { rrc } else { PCRE2_ERROR_INTERNAL };
                        }
                        f = back;
                        self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
                        resume = Some(rrc);
                        if f < self.mb.look_below {
                            if let Err(rc) = self.went_back(f, back_frame, rrc) {
                                return rc;
                            }
                        }
                        continue;
                    }
                    Stop::Exit(rc) => return rc,
                    Stop::Callout => Whole::Callout,
                    Stop::Jump => {
                        f = self.jump_to;
                        continue;
                    }
                }
            };

            // The rest needs the buffer in one piece.
            match self.between_views(frames, f, whole) {
                Ok(Some(next)) => f = next,
                // The new frame fails without being made.
                Ok(None) => resume = Some(MATCH_NOMATCH),
                Err(rc) => return rc,
            }
        }
    }

    /// Makes the frame after the current one at the offset `n`,
    /// `MATCH_RECURSE` of the original. The new frame takes the tail of the
    /// current one and its captures, as the copy of the original does.
    #[inline(always)]
    fn recurse(&mut self, st: &mut Stack<'_>, n: usize, args: Rmatch) -> Result<(), i32> {
        let Rmatch { ecode, eptr, group } = args;
        let rdepth = st.fr().rdepth() + 1;
        let Some(mut frame) = st.new_frame() else {
            return Err(PCRE2_ERROR_INTERNAL);
        };
        frame.set_rdepth(rdepth);
        frame.set_extra(0);
        start_frame(&mut frame, (n, self.frame_words), ecode, group);
        if eptr != PCRE2_UNSET {
            frame.set_eptr(eptr);
        }
        self.count_frame(rdepth)
    }

    /// `recurse()` from a frame that runs groups in place. The new frame
    /// comes after the `extra` words of their places, and its way back
    /// leads over them.
    #[inline(always)]
    fn recurse_after(&mut self, st: &mut Stack<'_>, extra: usize, args: Rmatch) -> Result<(), i32> {
        let Rmatch { ecode, eptr, group } = args;
        let rdepth = st.fr().rdepth() + 1;
        let back = self.frame_words + extra;
        let n = st.f() + back;
        let Some(mut frame) = st.new_frame_after(extra) else {
            return Err(PCRE2_ERROR_INTERNAL);
        };
        frame.set_rdepth(rdepth);
        frame.set_extra(0);
        start_frame(&mut frame, (n, back), ecode, group);
        if eptr != PCRE2_UNSET {
            frame.set_eptr(eptr);
        }
        self.count_frame(rdepth)
    }

    /// The returns of the frames of the original that the current frame
    /// stands for, one for each group that it ran in place,
    /// pcre2_match.c `RETURN_SWITCH`. Each notes the start of its group as
    /// the last character looked at, and a backtrack for the callouts.
    /// `extra` is the count of words of the places of the frame.
    #[inline(never)]
    fn passed_starts(&mut self, st: &Stack<'_>, extra: usize) {
        // The first place tells where the starts that count begin. The
        // closing of an atomic group or of an assertion in this frame
        // dropped the frames of the groups before it.
        let mut at = st.place(0).map_or(extra, |first| first.start_match());
        while at < extra {
            if let Some(place) = st.place(at) {
                let start = place.eptr();
                if start > self.mb.last_used_ptr {
                    self.mb.last_used_ptr = start;
                }
            }
            at += self.frame_words;
        }
        self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
    }

    /// Does what the opcodes cannot do on a view of one frame, with the
    /// buffer in one piece, and gives the frame that goes on, or `None`
    /// when the new frame would fail as an earlier one at its place did.
    /// It is a function of its own so that the loop of the engine stays
    /// free of its code.
    #[inline(never)]
    fn between_views(
        &mut self,
        frames: &mut D::Buffer,
        f: usize,
        whole: Whole,
    ) -> Result<Option<usize>, i32> {
        match whole {
            // The room is made where the new frame goes, after the
            // places of the groups that the current one runs in place.
            Whole::Recurse => {
                let Some(st) = Stack::at(frames.ready_mut(), f, self.frame_words) else {
                    return Err(PCRE2_ERROR_INTERNAL);
                };
                let extra = st.fr().extra() as usize;
                let n = f + self.frame_words + extra;
                if self.failures.is_some() && self.failed_before(&st, n, self.rmatch) {
                    // A repeat can come to many such places in a row.
                    self.passed_in_repeat(UNITS_PER_WORK)?;
                    return Ok(None);
                }
                if n >= self.frames_ready {
                    self.make_room(frames, n)?;
                }
                if !self.can_count() {
                    self.count_stopped()?;
                    self.look_from(n);
                }
                let Some(mut st) = Stack::at(frames.ready_mut(), f, self.frame_words) else {
                    return Err(PCRE2_ERROR_INTERNAL);
                };
                if extra == 0 {
                    self.recurse(&mut st, n, self.rmatch)?;
                } else {
                    self.recurse_after(&mut st, extra, self.rmatch)?;
                }
                Ok(Some(n))
            }
            // The opcode that asked comes again and finds the result.
            Whole::Callout => {
                let result = self.do_callout(frames.ready_mut(), f, self.callout_at);
                self.callout_result = Some(result);
                Ok(Some(f))
            }
        }
    }

    /// Makes the room for a new frame at the offset `n`, and for the ones
    /// after it as far as the buffer goes. The buffer grows when the frame
    /// does not fit into it, `match()`, and its words up to the
    /// end of the frame are made ready. Afterwards a new frame below
    /// `frames_ready` needs no check.
    #[cold]
    #[inline(never)]
    fn make_room(&mut self, frames: &mut D::Buffer, n: usize) -> Result<(), i32> {
        let end = n.saturating_add(self.frame_words);
        if end.saturating_mul(WORD_BYTES) >= self.heapframes_size {
            self.grow(frames, n)?;
        }
        frames.extend(end.saturating_add(READY_STEP));
        // Only a buffer smaller than its size would lack the words.
        if frames.ready().len() < end {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        // The frame at `n` is ready even where the buffer has just the
        // room for it, which a heap limit can lead to.
        self.frames_ready = self.room_for_frames(frames).max(n + 1);
        Ok(())
    }

    /// The offset below which a new frame has its room in the buffer. Its
    /// end is before the end of the buffer, as the original wants it
    /// before it makes the buffer larger, and its words are ready.
    pub(super) fn room_for_frames(&self, frames: &D::Buffer) -> usize {
        let size = self.heapframes_size.div_ceil(WORD_BYTES);
        let ready = frames.ready().len().saturating_add(1);
        size.min(ready).saturating_sub(self.frame_words)
    }

    /// Gets a buffer of twice the size for the frames, within the heap
    /// limit, which is in KiB, `match()`. The words before the
    /// offset `n` are in use and move to the new buffer.
    fn grow(&mut self, frames: &mut D::Buffer, n: usize) -> Result<(), i32> {
        self.grow_with(frames, n, n)
    }

    /// `grow()` for frames that take `n` words in the original, whose
    /// words in the buffer are the first `used` ones, as the points of
    /// native code have them.
    pub(super) fn grow_with(
        &mut self,
        frames: &mut D::Buffer,
        n: usize,
        used: usize,
    ) -> Result<(), i32> {
        let size = self.heapframes_size;
        let usedsize = n.saturating_mul(WORD_BYTES);
        let frame_size = self.frame_words.saturating_mul(WORD_BYTES);
        let mut newsize = if size >= usize::MAX / 2 {
            if size == usize::MAX - 1 {
                return Err(PCRE2_ERROR_NOMEMORY);
            }
            usize::MAX - 1
        } else {
            size * 2
        };

        let heap_limit = self.mb.heap_limit as usize;
        if newsize / 1024 >= heap_limit {
            let old_size = size / 1024;
            if heap_limit <= old_size {
                return Err(PCRE2_ERROR_HEAPLIMIT);
            }
            let mut max_delta = 1024 * (heap_limit - old_size);
            let over_bytes = size % 1024;
            if over_bytes != 0 {
                max_delta -= 1024 - over_bytes;
            }
            newsize = size + max_delta;
        }

        // With a heap limit the room may be too small for another frame.
        if newsize.saturating_sub(usedsize) < frame_size {
            return Err(PCRE2_ERROR_HEAPLIMIT);
        }
        if !self.data.grow(frames, newsize, used) {
            return Err(PCRE2_ERROR_NOMEMORY);
        }
        self.heapframes_size = newsize;
        Ok(())
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Takes the work of the current frame up again after `RMATCH`, with
    /// the result of the frames after it. The `L_RM` labels of the
    /// original.
    #[inline(always)]
    fn resume(&mut self, st: &mut Stack<'_>, rm: u8, rrc: i32) -> Flow {
        match rm {
            RM1 => self.bra_resume(st, rrc),
            RM2 => self.group_loop_resume(st, rrc),
            RM3 => self.assert_resume(st, rrc),
            RM4 => self.assert_not_resume(st, rrc),
            RM5 => self.cond_resume(st, rrc),
            RM6 | RM7 => self.ket_resume(st, rm, rrc),
            RM8 => self.brapos_resume(st, rrc),
            RM9 => self.brazero_resume(st, rrc),
            RM10 => self.braminzero_resume(rrc),
            RM11 => self.recursion_resume(st, rrc),
            RM12 => self.mark_resume(st, rrc),
            RM13..=RM19 | RM36 => self.verb_resume(st, rm, rrc),
            RM20 => self.ref_min_resume(st, rrc),
            RM21 => self.ref_max_resume(st, rrc),
            RM22 => self.ref_lengths_resume(st, rrc),
            RM23 | RM100 | RM102 | RM200 => self.class_min_resume(st, rrc),
            RM24 | RM101 | RM103 | RM201 => self.class_max_resume(st, rm, rrc),
            RM25 | RM27 => self.char_min_resume(st, rrc),
            RM26 | RM28 => self.char_max_resume(st, rrc),
            RM29 | RM31 | RM204 | RM206 => self.not_min_resume(st, rrc),
            RM30 | RM32 | RM205 | RM207 => self.not_max_resume(st, rrc),
            RM33 | RM218 => self.type_min_resume(st, rrc),
            RM34 | RM220 | RM221 => self.type_max_resume(st, rrc),
            RM35 => self.scond_resume(rrc),
            RM37 => self.vreverse_resume(st, rrc),
            RM38 => self.assert_scs_resume(st, rrc),
            RM39 => self.scs_ket_resume(st, rrc),
            RM202 => self.wide_char_min_resume(st, rrc),
            RM203 => self.wide_char_max_resume(st, rrc),
            RM208..=RM216 | RM222..=RM224 => self.prop_min_resume(st, rm, rrc),
            RM217 => self.extuni_min_resume(st, rrc),
            RM219 => self.extuni_max_resume(st, rrc),
            _ => Err(Stop::Exit(PCRE2_ERROR_INTERNAL)),
        }
    }
}
