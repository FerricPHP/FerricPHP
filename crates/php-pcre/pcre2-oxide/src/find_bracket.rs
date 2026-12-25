//! Steps through compiled code. After pcre2_find_bracket.c and
//! `find_recurse()` of pcre2_compile.c.

use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::reader::{imm2, next_item, op};

/// Finds the start of a capture group by its number, from an index in the
/// code. A negative number finds the next step back of a lookbehind
/// instead. `_pcre2_find_bracket()` of the original.
pub(crate) fn find_bracket<U: CodeUnit>(
    code: &[U],
    mut index: usize,
    utf: bool,
    number: i32,
) -> Option<usize> {
    loop {
        let c = op(code, index);
        if c == OP_END {
            return None;
        }
        if (c == OP_REVERSE || c == OP_VREVERSE) && number < 0 {
            return Some(index);
        }
        if matches!(c, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS)
            && imm2(code, index + 1 + U::LINK_SIZE) as i32 == number
        {
            return Some(index);
        }
        let next = next_item(code, index, utf);
        if next <= index {
            return None;
        }
        index = next;
    }
}

/// Finds the next call of a group from an index in the code.
/// `find_recurse()` of the original.
pub(crate) fn find_recurse<U: CodeUnit>(code: &[U], mut index: usize, utf: bool) -> Option<usize> {
    loop {
        let c = op(code, index);
        if c == OP_END {
            return None;
        }
        if c == OP_RECURSE {
            return Some(index);
        }
        let next = next_item(code, index, utf);
        if next <= index {
            return None;
        }
        index = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LINK_SIZE;

    #[test]
    fn capture_group_is_found_by_its_number() {
        let code = [
            OP_BRA, 0, 21, OP_CBRA, 0, 7, 0, 1, OP_CHAR, b'a', OP_KET, 0, 7, OP_SCBRA, 0, 5, 0, 2,
            OP_KET, 0, 5, OP_KET, 0, 21, OP_END,
        ];
        assert_eq!(find_bracket(&code, 0, false, 1), Some(3));
        assert_eq!(find_bracket(&code, 0, false, 2), Some(13));
        assert_eq!(find_bracket(&code, 4, false, 1), None);
        assert_eq!(find_bracket(&code, 0, false, 3), None);
        assert_eq!(find_bracket(&code, 0, false, -1), None);
    }

    #[test]
    fn step_back_of_a_lookbehind_is_found_with_a_negative_number() {
        let code = [
            OP_BRA,
            0,
            13,
            OP_ASSERTBACK,
            0,
            7,
            OP_REVERSE,
            0,
            1,
            OP_CHAR,
            b'a',
            OP_KET,
            0,
            7,
            OP_KET,
            0,
            13,
            OP_END,
        ];
        assert_eq!(find_bracket(&code, 0, false, -1), Some(6));
        assert_eq!(find_bracket(&code, 0, false, 1), None);
    }

    #[test]
    fn call_of_a_group_is_found() {
        let code = [
            OP_BRA, 0, 9, OP_CHAR, b'a', OP_RECURSE, 0, 0, OP_KET, 0, 9, OP_END,
        ];
        assert_eq!(find_recurse(&code, 0, false), Some(5));
        assert_eq!(find_recurse(&code, 6 + LINK_SIZE, false), None);
        // The search ends at the end of the code, also without its opcode.
        assert_eq!(find_recurse(&code[..5], 0, false), None);
    }
}
