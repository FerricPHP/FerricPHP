//! Repeats of Unicode properties and of `\X`, such as `\p{L}+` and `\X*?`.
//! After the parts for `OP_PROP`, `OP_NOTPROP` and `OP_EXTUNI` in the code
//! of `match()` in pcre2_match.c at `REPEATTYPE`. They are the same with
//! and without UTF mode.
//!
//! The original has a loop of its own for every type of property. Here the
//! common types have one, and the other types share a loop that asks the
//! test that `OP_PROP` alone uses.

use super::engine::*;
use super::property::has_prop;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS};
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_len};
use crate::consts::PCRE2_ERROR_INTERNAL;
use crate::internal::*;
use crate::ucd::{get_ucd, ucd_category, ucd_graphbreak, UCP_GBTABLE, UCP_LL, UCP_LT, UCP_LU};

/// The place where a minimizing repeat of a property resumes, with the
/// number that the original has for the type of the property. A type that
/// `\p` cannot give has none, and the original reports an internal error
/// for it.
///
/// php-pcre: the program of native code refuses the same types.
pub(super) fn prop_min_resume_point(ptype: u8) -> Option<u8> {
    Some(match ptype {
        PT_LAMP => RM208,
        PT_GC => RM209,
        PT_PC => RM210,
        PT_SC => RM211,
        PT_ALNUM => RM212,
        PT_SPACE | PT_PXSPACE => RM213,
        PT_WORD => RM214,
        PT_CLIST => RM215,
        PT_UCNC => RM216,
        PT_BOOL => RM222,
        PT_BIDICL => RM223,
        PT_SCX => RM224,
        _ => return None,
    })
}

/// What a repeat of a property took.
struct PropRun {
    /// The position after the least count, or `None` when there are not
    /// enough characters for it.
    start: Option<usize>,
    eptr: usize,
    /// Whether the end of the subject stopped the run.
    at_end: bool,
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether a character passes the property test of the repeat in
    /// the current frame. The frame has the opcode of the test in `ctype`,
    /// the type of the property in `byte1` and its value in `propvalue`.
    /// The original keeps the type out of the frame and has a resume point
    /// for each type instead.
    fn passes_prop(&self, st: &Stack<'_>, fc: u32) -> Result<bool, i32> {
        let ptype = st.fr().byte1();
        let repeat = st.fr().type_repeat();
        let has = has_prop(fc, ptype, repeat.propvalue() as u8).ok_or(PCRE2_ERROR_INTERNAL)?;
        Ok(has != (repeat.ctype() as u8 == OP_NOTPROP))
    }

    /// One more character of a minimizing repeat. Gives the outcome of a
    /// failure. A character that fails the test leaves the position after
    /// it, as in the original.
    fn prop_step(&mut self, st: &mut Stack<'_>) -> Flow {
        self.need_char(st)?;
        let fc = self.next_char(st);
        if self.passes_prop(st, fc)? {
            Ok(())
        } else {
            FAIL
        }
    }

    /// A repeat of `OP_PROP` or `OP_NOTPROP`. The counts and the opcode of
    /// the test are in the frame, and the code position is at the type of
    /// the property.
    #[inline(never)]
    pub(super) fn prop_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> Flow {
        let ecode = st.fr().ecode();
        let ptype = self.op(ecode);
        let value = self.op(ecode + 1);
        let mut frame = st.fm();
        frame.set_ecode(ecode + 2);
        frame.set_byte1(ptype);
        let mut repeat = frame.type_repeat();
        repeat.set_propvalue(u32::from(value));
        let (min, max) = (repeat.min(), repeat.max());

        // A repeat of no characters never looks at the type.
        if max == 0 {
            return Ok(());
        }
        let Some(min_resume) = prop_min_resume_point(ptype) else {
            return Err(Stop::Exit(PCRE2_ERROR_INTERNAL));
        };
        // The test of the property is read once, and the position lives in
        // a local until the run ends. The common types have loops of their
        // own, as in the original. A minimizing repeat takes the least
        // count here.
        let minimize = reptype == REPTYPE_MIN;
        let counts = (min, if minimize { min } else { max });
        let negated = st.fr().type_repeat().ctype() as u8 == OP_NOTPROP;
        let from = st.fr().eptr();
        let run = match ptype {
            PT_GC => self.prop_run(from, counts, negated, |c| ucd_category(c) == value),
            PT_PC => self.prop_run(from, counts, negated, |c| get_ucd(c).chartype == value),
            PT_SC => self.prop_run(from, counts, negated, |c| get_ucd(c).script == value),
            PT_LAMP => self.prop_run(from, counts, negated, |c| {
                matches!(get_ucd(c).chartype, UCP_LU | UCP_LL | UCP_LT)
            }),
            // The resume point above has ruled out the unknown types.
            _ => self.prop_run(from, counts, negated, |c| {
                has_prop(c, ptype, value).unwrap_or(false)
            }),
        };
        st.fm().set_eptr(run.eptr);
        self.passed(run.eptr - from);
        if run.at_end {
            self.scheck_partial(st)?;
        }
        let Some(start) = run.start else {
            return FAIL;
        };
        if min == max || reptype == REPTYPE_POS {
            return Ok(());
        }
        if minimize {
            return self.try_rest(st, min_resume);
        }
        st.fm().type_repeat().set_start_eptr(start);
        // The backing off is the one of the other character types, with
        // `RM221`.
        self.type_back(st)
    }

    /// Moves past characters that pass the test, or fail it when `negated`,
    /// from the least count of them up to the greatest one.
    #[inline(always)]
    fn prop_run(
        &self,
        mut eptr: usize,
        (min, max): (u32, u32),
        negated: bool,
        test: impl Fn(u32) -> bool,
    ) -> PropRun {
        let end = self.mb.end_subject;
        let mut start = None;
        for count in [min, max.saturating_sub(min)] {
            for _ in 0..count {
                if eptr >= end {
                    return PropRun {
                        start,
                        eptr,
                        at_end: true,
                    };
                }
                let (fc, length) = get_char_len(self.subject, eptr, self.utf);
                if test(fc) == negated {
                    // A failure of the least count leaves the position
                    // after the character, as in the original.
                    if start.is_none() {
                        eptr += length;
                    }
                    return PropRun {
                        start,
                        eptr,
                        at_end: false,
                    };
                }
                eptr += length;
            }
            start = start.or(Some(eptr));
        }
        PropRun {
            start,
            eptr,
            at_end: false,
        }
    }

    /// `RM208` to `RM216` and `RM222` to `RM224`, after a try of a
    /// minimizing repeat of a property.
    pub(super) fn prop_min_resume(&mut self, st: &mut Stack<'_>, rm: u8, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().type_repeat().count_up() {
            return FAIL;
        }
        self.prop_step(st)?;
        self.try_rest(st, rm)
    }

    /// A repeat of `OP_EXTUNI`. The counts are in the frame.
    #[inline(never)]
    pub(super) fn extuni_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> Flow {
        let repeat = st.fr().type_repeat();
        let (min, max) = (repeat.min(), repeat.max());
        // Each step counts its own pass.
        (0..min).try_for_each(|_| self.extuni_step(st))?;
        if min == max {
            return Ok(());
        }
        if reptype == REPTYPE_MIN {
            return self.try_rest(st, RM217);
        }

        let start = st.fr().eptr();
        st.fm().type_repeat().set_start_eptr(start);
        for _ in min..max {
            // The end of the subject ends the run without a failure.
            if st.fr().eptr() >= self.mb.end_subject {
                self.scheck_partial(st)?;
                break;
            }
            self.extuni_step(st)?;
        }
        if reptype == REPTYPE_POS {
            return Ok(());
        }
        self.extuni_back(st)
    }

    /// `RM217`, after a try of a minimizing repeat of `\X`.
    pub(super) fn extuni_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        if !st.fm().type_repeat().count_up() {
            return FAIL;
        }
        self.extuni_step(st)?;
        self.try_rest(st, RM217)
    }

    /// The backing off of a maximizing repeat of `\X`. The last try goes
    /// on in this frame. After `\C` in UTF mode the start of the run may be
    /// inside a character, so a position before it ends the run too.
    fn extuni_back(&mut self, st: &mut Stack<'_>) -> Flow {
        if st.fr().eptr() <= st.fr().type_repeat().start_eptr() {
            return Ok(());
        }
        self.try_rest(st, RM219)
    }

    /// The character that starts at or before a position and its start.
    fn char_back_from(&self, ptr: usize) -> (u32, usize) {
        let start = if self.utf {
            back_char(self.subject, ptr)
        } else {
            ptr
        };
        (get_char_len(self.subject, start, self.utf).0, start)
    }

    /// `RM219`, after a try of a maximizing repeat of `\X`. The repeat
    /// gives back a whole grapheme cluster. It moves back over one
    /// character and then over the characters before it for as long as no
    /// break is allowed between two of them.
    pub(super) fn extuni_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        let start_eptr = st.fr().type_repeat().start_eptr();
        let end = st.fr().eptr();
        let (fc, mut eptr) = self.char_back_from(end - 1);
        let mut rgb = ucd_graphbreak(fc);
        while eptr > start_eptr {
            let (fc, fptr) = self.char_back_from(eptr - 1);
            let lgb = ucd_graphbreak(fc);
            if UCP_GBTABLE[usize::from(lgb)] & (1 << rgb) == 0 {
                break;
            }
            eptr = fptr;
            rgb = lgb;
        }
        st.fm().set_eptr(eptr);
        self.passed(end - eptr);
        self.extuni_back(st)
    }
}
