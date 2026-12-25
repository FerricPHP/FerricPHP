//! Opcodes that test a character by its Unicode properties, without
//! repeats. After the cases `OP_PROP`, `OP_NOTPROP` and `OP_EXTUNI` of
//! `match()` in pcre2_match.c.

use super::engine::{Flow, Frames, Matcher, Results, Stack, Stop, FAIL};
use crate::code_unit::CodeUnit;
use crate::consts::PCRE2_ERROR_INTERNAL;
use crate::extuni::extuni;
use crate::internal::{
    MAX_UTF_CODE_POINT, OP_NOTPROP, PT_CLIST, PT_PXGRAPH, PT_PXPRINT, PT_PXPUNCT, PT_PXXDIGIT,
};
use crate::ucd::{get_ucd, UCD_CASELESS_SETS};
use crate::xclass::has_property;

/// Tells whether a character has the property that `OP_PROP` gives by a
/// type and a value. The types that only an extended class has give
/// nothing, like a damaged type, for which the original reports an
/// internal error.
pub(crate) fn has_prop(c: u32, ptype: u8, value: u8) -> Option<bool> {
    match ptype {
        // A list of the characters that are the same without case, which
        // ends with NOTACHAR, above every character of Unicode. A code
        // unit of 32 bits can be NOTACHAR itself and is in no list.
        PT_CLIST => {
            if c > MAX_UTF_CODE_POINT {
                return Some(false);
            }
            let set = UCD_CASELESS_SETS.get(usize::from(value)..)?;
            let other = set.iter().find(|&&other| c <= other)?;
            Some(c == *other)
        }
        PT_PXGRAPH | PT_PXPRINT | PT_PXPUNCT | PT_PXXDIGIT => None,
        _ => has_property(c, get_ucd(c), ptype, value),
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// `OP_PROP` and `OP_NOTPROP`, a character with or without a property.
    pub(super) fn prop(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        self.need_char(st)?;
        let c = self.next_char(st);
        let ecode = st.fr().ecode();
        let (ptype, value) = (self.op(ecode + 1), self.op(ecode + 2));
        let Some(has) = has_prop(c, ptype, value) else {
            return Err(Stop::Exit(PCRE2_ERROR_INTERNAL));
        };
        if has == (op == OP_NOTPROP) {
            return FAIL;
        }
        st.fm().set_ecode(ecode + 3);
        Ok(())
    }

    /// Moves past one extended grapheme cluster, for `OP_EXTUNI` alone and
    /// for its repeats. Gives the outcome of a failure, which is the end of
    /// the subject before the cluster or a hard partial match after it.
    pub(super) fn extuni_step(&mut self, st: &mut Stack<'_>) -> Flow {
        self.need_char(st)?;
        let first = st.fr().eptr();
        let c = self.next_char(st);
        let subject = &self.subject[..self.mb.end_subject];
        let start = st.fr().eptr();
        let cluster = extuni(c, subject, start, self.mb.check_subject, self.utf);
        st.fm().set_eptr(cluster.end);
        self.passed_in_repeat(cluster.end - first + cluster.looked_back)?;
        self.check_partial(st)?;
        Ok(())
    }

    /// `OP_EXTUNI`, an extended grapheme cluster, `\X`.
    pub(super) fn extuni(&mut self, st: &mut Stack<'_>) -> Flow {
        self.extuni_step(st)?;
        st.fm().add_ecode(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::internal::{PT_GC, PT_LAMP, PT_SC};
    use crate::ucd::{UCP_L, UCP_LATIN};

    #[test]
    fn caseless_lists_end_above_every_character() {
        // The list of k has K and the Kelvin sign.
        let set = get_ucd(u32::from(b'k')).caseset;
        for c in [0x4b, 0x6b, 0x212a] {
            assert_eq!(has_prop(c, PT_CLIST, set), Some(true), "{c:#x}");
        }
        for c in [0x4a, 0x6c, 0x212b, 0x10ffff] {
            assert_eq!(has_prop(c, PT_CLIST, set), Some(false), "{c:#x}");
        }
        // A damaged offset gives nothing.
        assert_eq!(has_prop(0x41, PT_CLIST, u8::MAX), None);
    }

    #[test]
    fn types_of_extended_classes_alone_are_refused() {
        for ptype in [PT_PXGRAPH, PT_PXPRINT, PT_PXPUNCT, PT_PXXDIGIT, 200] {
            assert_eq!(has_prop(0x41, ptype, 0), None);
        }
        assert_eq!(has_prop(0x41, PT_LAMP, 0), Some(true));
        assert_eq!(has_prop(0x41, PT_GC, UCP_L), Some(true));
        assert_eq!(has_prop(0x41, PT_SC, UCP_LATIN), Some(true));
    }
}
