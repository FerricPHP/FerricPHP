//! Backtracking verbs and marks. After the cases of `match()` in
//! pcre2_match.c from `OP_MARK` to `OP_THEN_ARG`.
//!
//! A verb tries the rest of the pattern first. When that fails, it passes
//! its own code back, which the levels above act on, up to the loop over
//! the start positions in `match.rs`.

use super::engine::*;
use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::reader;

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// The code position after a verb, with its name if it has one.
    fn after_verb(&self, st: &Stack<'_>, op: u8) -> usize {
        let ecode = st.fr().ecode();
        let name_length = if matches!(op, OP_COMMIT | OP_PRUNE | OP_SKIP | OP_THEN) {
            0
        } else {
            reader::unit(self.code, ecode + 1) as usize
        };
        ecode + self.op_length(ecode) + name_length
    }

    /// Tells whether two names in the code are the same. A name ends with
    /// a zero, as the original compares them with `strcmp`.
    fn same_name(&self, a: usize, b: usize) -> bool {
        let name = |at: usize| {
            let tail = self.code.get(at..).unwrap_or_default();
            &tail[..tail
                .iter()
                .position(|&c| c == U::default())
                .unwrap_or(tail.len())]
        };
        name(a) == name(b)
    }

    /// Notes the name of a verb as the mark of the frame and of a failed
    /// match.
    fn set_mark(&mut self, st: &mut Stack<'_>) {
        let name = st.fr().ecode() + 2;
        st.fm().set_mark(Some(name));
        self.mb.nomatch_mark = Some(name);
    }

    /// The verbs from `OP_MARK` to `OP_THEN_ARG`.
    pub(super) fn verb(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let rm = match op {
            OP_MARK => RM12,
            OP_COMMIT => RM13,
            OP_COMMIT_ARG => RM36,
            OP_PRUNE => RM14,
            OP_PRUNE_ARG => RM15,
            OP_SKIP => RM16,
            OP_SKIP_ARG => RM17,
            OP_THEN => RM18,
            _ => RM19,
        };
        if matches!(op, OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_THEN_ARG) {
            self.set_mark(st);
        }
        let next = self.after_verb(st, op);
        if op == OP_SKIP_ARG {
            // A skip that a rerun of the match ignores does nothing.
            self.mb.skip_arg_count += 1;
            if self.mb.skip_arg_count <= self.mb.ignore_skip_arg {
                st.fm().set_ecode(next);
                return Ok(());
            }
        }
        self.rmatch(st, next, rm, 0)
    }

    /// `RM12`, after the rest of the pattern behind a mark. A (*SKIP) with
    /// the name of this mark skips to the position of the mark.
    pub(super) fn mark_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Flow {
        if rrc == MATCH_SKIP_ARG && self.same_name(st.fr().ecode() + 2, self.mb.verb_skip_name) {
            self.mb.verb_skip_ptr = st.fr().eptr();
            return Err(Stop::Return(MATCH_SKIP));
        }
        Err(Stop::Return(rrc))
    }

    /// `RM13` to `RM19` and `RM36`. When the rest of the pattern fails, the
    /// verb passes its code back with what the levels above need.
    pub(super) fn verb_resume(&mut self, st: &mut Stack<'_>, rm: u8, rrc: i32) -> Flow {
        if rrc != MATCH_NOMATCH {
            return Err(Stop::Return(rrc));
        }
        self.mb.verb_current_recurse = st.fr().current_recurse();
        let code = match rm {
            RM13 | RM36 => MATCH_COMMIT,
            RM14 | RM15 => MATCH_PRUNE,
            RM16 => {
                self.mb.verb_skip_ptr = st.fr().eptr();
                MATCH_SKIP
            }
            RM17 => {
                self.mb.verb_skip_name = st.fr().ecode() + 2;
                MATCH_SKIP_ARG
            }
            _ => {
                self.mb.verb_ecode_ptr = st.fr().ecode();
                MATCH_THEN
            }
        };
        Err(Stop::Return(code))
    }
}
