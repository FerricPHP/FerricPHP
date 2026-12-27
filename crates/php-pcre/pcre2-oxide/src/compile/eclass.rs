//! Classes with set operators and the extended classes of Perl, such as
//! `[\w--\d]` and `(?[ [a-z] & [^aeiou] ])`. After the ECLASS functions of
//! pcre2_compile_class.c, from `fold_negation()` to
//! `_pcre2_compile_class_nested()`.
//!
//! Each operand is compiled like a class without set operators. Its map of
//! the characters below 256 is taken out and combined with the others while
//! the class is compiled. For the characters from 256 on the operands stay
//! as extended classes, and the operators follow them in reverse Polish
//! order. An operand that matches all or none of these characters is folded
//! away, so that a class may end up as a plain class, an extended class or
//! the opcode for any character.

use super::errors::{ERR20, ERR89};
use super::generate::{max_pattern_size, Generator};
use super::meta::*;
use super::parse_class::CLASS_IS_ECLASS;
use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::memory::Memory;

/// What the parts of one class share. `eclass_context` of the original.
struct Context {
    options: u32,
    xoptions: u32,
    /// An operand has characters below 256 that the map must show.
    needs_bitmap: bool,
}

/// The code of an operand, or of the operands combined so far.
/// `eclass_op_info` of the original.
struct OpInfo {
    /// The index of the code. The first run does not write it.
    code_start: usize,
    /// The length of the code.
    length: usize,
    /// `ECL_ANY`, `ECL_NONE` or `ECL_XCLASS` for code of one item, zero for
    /// combined code.
    single: u8,
    /// The map of the characters below 256.
    bits: [u8; 32],
}

impl OpInfo {
    fn new(code_start: usize) -> OpInfo {
        OpInfo {
            code_start,
            length: 0,
            single: 0,
            bits: [0; 32],
        }
    }
}

/// Whether a code of the parsed pattern is a set operator or `!`.
fn is_operator(item: u32) -> bool {
    (META_ECLASS_AND..=META_ECLASS_NOT).contains(&item)
}

impl<U: CodeUnit, M: Memory> Generator<'_, '_, U, M> {
    /// Compiles a class with set operators at `*pptr` into one item, which
    /// is left at `*pptr` with its end at `*pcode`. `*pptr` is left at the
    /// end of the class. `_pcre2_compile_class_nested()` of the original.
    pub(super) fn compile_class_nested(
        &mut self,
        options: u32,
        xoptions: u32,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        let mut context = Context {
            options,
            xoptions,
            needs_bitmap: false,
        };
        let previous_length = *lengthptr;
        let previous = *pcode;
        let header = 2 + U::LINK_SIZE;

        // The operands go after the opcode, the link and the flags.
        self.put(previous, OP_ECLASS);
        self.put(previous + 1 + U::LINK_SIZE, 0u8);
        let mut code = previous + header;
        let info = self.compile_eclass_nested(&mut context, false, pptr, &mut code, lengthptr)?;
        if self.lengthrun {
            // The length now counts all the room that the second run needs
            // for the class, the header included.
            *lengthptr += code - previous;
        }
        code = previous;
        let allbitsone = info.bits.iter().all(|&bits| bits == 0xff);

        // The first run writes the class item without its operands. A
        // repeat after it reads its length. So the length counts the rest
        // and the room that the second run needs, whichever is more.
        let reserve = |lengthptr: &mut usize, required: usize, written: usize| {
            *lengthptr = (*lengthptr).max(previous_length + required) - written;
        };

        match info.single {
            // Everything is folded into one item of any kind of character.
            ECL_ANY if allbitsone => {
                if self.lengthrun {
                    *lengthptr -= 1;
                }
                self.put(code, OP_ALLANY);
                code += 1;
            }
            ECL_ANY | ECL_NONE => {
                // pcre2_compile_class.c reserves the map in code units.
                let required = 1 + U::CLASS_MAP_SIZE;
                if self.lengthrun {
                    reserve(lengthptr, required, required);
                }
                self.put(
                    code,
                    if info.single == ECL_ANY {
                        OP_NCLASS
                    } else {
                        OP_CLASS
                    },
                );
                self.put_map(code + 1, &info.bits);
                code += 1 + U::CLASS_MAP_SIZE;
            }
            // One extended class. Its map goes back in.
            ECL_XCLASS => {
                let map = if context.needs_bitmap {
                    U::CLASS_MAP_SIZE
                } else {
                    0
                };
                let required = info.length + map;
                if self.lengthrun {
                    reserve(lengthptr, required, header);
                    self.put(code, OP_XCLASS);
                    self.put_link(code + 1, header as u32);
                    self.put(code + 1 + U::LINK_SIZE, 0u8);
                    code += header;
                } else {
                    let rest = info.code_start + header;
                    let rest_len = info.code_start + info.length - rest;
                    let flags = self.get(info.code_start + 1 + U::LINK_SIZE);
                    self.copy_code(rest, code + header + map, rest_len);
                    self.put(code, OP_XCLASS);
                    self.put_link(code + 1, required as u32);
                    let map_flag = if map > 0 { XCL_MAP } else { 0 };
                    self.put(code + 1 + U::LINK_SIZE, flags | map_flag);
                    code += header;
                    if map > 0 {
                        self.put_map(code, &info.bits);
                        code += map;
                    }
                    code += rest_len;
                }
            }
            // The class stays an extended class with operators. Its map
            // goes after the flags.
            _ => {
                let map = if context.needs_bitmap {
                    U::CLASS_MAP_SIZE
                } else {
                    0
                };
                let required = header + map + info.length;
                if self.lengthrun {
                    reserve(lengthptr, required, header);
                    self.put(code, OP_ECLASS);
                    self.put_link(code + 1, header as u32);
                    self.put(code + 1 + U::LINK_SIZE, 0u8);
                    code += header;
                } else {
                    code = info.code_start + info.length;
                    if map > 0 {
                        let map_start = previous + header;
                        let flags = self.get(previous + 1 + U::LINK_SIZE);
                        self.put(previous + 1 + U::LINK_SIZE, flags | ECL_MAP);
                        self.copy_code(map_start, map_start + map, code - map_start);
                        self.put_map(map_start, &info.bits);
                        code += map;
                    }
                    self.put_link(previous + 1, (code - previous) as u32);
                }
            }
        }
        *pcode = code;
        Ok(())
    }

    /// Compiles a class with set operators that starts at `*pptr`, which
    /// is left at its end. `compile_eclass_nested()` of the original.
    fn compile_eclass_nested(
        &mut self,
        context: &mut Context,
        mut negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        if self.at(*pptr) == META_CLASS_NOT | CLASS_IS_ECLASS {
            negated = !negated;
        }
        *pptr += 1;
        let info = self.compile_class_binary_loose(context, negated, pptr, pcode, lengthptr)?;
        if self.at(*pptr) != META_CLASS_END {
            return Err(ERR89);
        }
        Ok(info)
    }

    /// Compiles operands with the operators that bind loosely, which are
    /// `||`, `--` and `~~`. `compile_class_binary_loose()` of the original.
    ///
    /// A negation of the whole is moved into the operands before the
    /// operator is known, because every operator has a form that fits.
    /// So in 8-bit mode without UTF the class folds into one plain class.
    fn compile_class_binary_loose(
        &mut self,
        context: &mut Context,
        negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        let mut info = self.compile_class_binary_tight(context, negated, pptr, pcode, lengthptr)?;
        loop {
            let item = self.at(*pptr);
            if !(META_ECLASS_OR..=META_ECLASS_XOR).contains(&item) {
                break;
            }
            // !(A || B) is !A && !B, !(A -- B) is !A || B and !(A ~~ B) is
            // the negation of !A ~~ !B. A -- B is A && !B.
            let (op, op_neg, rhs_negated) = match (negated, item) {
                (true, META_ECLASS_OR) => (ECL_AND, false, true),
                (true, META_ECLASS_SUB) => (ECL_OR, false, false),
                (true, _) => (ECL_XOR, true, true),
                (false, META_ECLASS_OR) => (ECL_OR, false, false),
                (false, META_ECLASS_SUB) => (ECL_AND, false, true),
                (false, _) => (ECL_XOR, false, false),
            };
            *pptr += 1;
            let rhs =
                self.compile_class_binary_tight(context, rhs_negated, pptr, pcode, lengthptr)?;
            self.fold_binary(op, &mut info, &rhs, lengthptr);
            if op_neg {
                self.fold_negation(&mut info, lengthptr, false);
            }
            if !self.lengthrun {
                *pcode = info.code_start + info.length;
            }
        }
        Ok(info)
    }

    /// Compiles operands with the operator that binds tightly, `&&`.
    /// `compile_class_binary_tight()` of the original.
    fn compile_class_binary_tight(
        &mut self,
        context: &mut Context,
        negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        let mut info = self.compile_class_unary(context, negated, pptr, pcode, lengthptr)?;
        while self.at(*pptr) == META_ECLASS_AND {
            // !(A && B) is !A || !B.
            let op = if negated { ECL_OR } else { ECL_AND };
            *pptr += 1;
            let rhs = self.compile_class_unary(context, negated, pptr, pcode, lengthptr)?;
            self.fold_binary(op, &mut info, &rhs, lengthptr);
            if !self.lengthrun {
                *pcode = info.code_start + info.length;
            }
        }
        Ok(info)
    }

    /// Compiles an operand after any count of `!`.
    /// `compile_class_unary()` of the original.
    fn compile_class_unary(
        &mut self,
        context: &mut Context,
        mut negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        while self.at(*pptr) == META_ECLASS_NOT {
            *pptr += 1;
            negated = !negated;
        }
        self.compile_class_juxtaposition(context, negated, pptr, pcode, lengthptr)
    }

    /// Compiles operands that stand next to each other, which make their
    /// union. `compile_class_juxtaposition()` of the original.
    fn compile_class_juxtaposition(
        &mut self,
        context: &mut Context,
        negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        let mut info = self.compile_class_operand(context, negated, pptr, pcode, lengthptr)?;
        loop {
            let item = self.at(*pptr);
            if item == META_CLASS_END || is_operator(item) {
                break;
            }
            // The negation of A next to B is !A && !B.
            let op = if negated { ECL_AND } else { ECL_OR };
            let rhs = self.compile_class_operand(context, negated, pptr, pcode, lengthptr)?;
            self.fold_binary(op, &mut info, &rhs, lengthptr);
            if !self.lengthrun {
                *pcode = info.code_start + info.length;
            }
        }
        Ok(info)
    }

    /// Compiles one operand. It is an empty class, a nested class with set
    /// operators, or a run of characters, ranges and properties with or
    /// without brackets around it. `compile_class_operand()` of the
    /// original.
    fn compile_class_operand(
        &mut self,
        context: &mut Context,
        negated: bool,
        pptr: &mut usize,
        pcode: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<OpInfo, i32> {
        let mut ptr = *pptr;
        let code_start = *pcode;
        let mut code = code_start;
        let prev_length = *lengthptr;
        let item = self.at(ptr);
        let meta = meta_code(item);
        let mut info = OpInfo::new(code_start);

        match meta {
            META_CLASS_EMPTY | META_CLASS_EMPTY_NOT => {
                ptr += 1;
                info.length = 1;
                if (meta == META_CLASS_EMPTY) == negated {
                    info.single = ECL_ANY;
                    info.bits = [0xff; 32];
                } else {
                    info.single = ECL_NONE;
                }
                self.put(code, info.single);
                code += 1;
            }
            META_CLASS | META_CLASS_NOT if item & CLASS_IS_ECLASS != 0 => {
                let info =
                    self.compile_eclass_nested(context, negated, &mut ptr, pcode, lengthptr)?;
                *pptr = ptr + 1;
                return Ok(info);
            }
            _ => {
                // A run without brackets, as in [a-z_--m], is an operand
                // too.
                let bracketed = meta == META_CLASS || meta == META_CLASS_NOT;
                if bracketed {
                    ptr += 1;
                }
                let start = ptr;
                ptr = self.compile_class_not_nested(
                    context.options,
                    context.xoptions,
                    ptr,
                    &mut code,
                    (meta == META_CLASS_NOT) != negated,
                    Some(&mut context.needs_bitmap),
                    lengthptr,
                )?;
                // Each operand moves on in the parsed pattern, which ends
                // the loops over them.
                if ptr <= start || code <= code_start {
                    return Err(ERR89);
                }
                if bracketed {
                    ptr += 1;
                }
                // In the first run the items of an extended class are only
                // counted.
                let extra_length = if self.lengthrun {
                    *lengthptr - prev_length
                } else {
                    0
                };

                // The map of the item is taken out of it.
                match self.get(code_start) {
                    OP_ALLANY => {
                        info.length = 1;
                        info.single = ECL_ANY;
                        info.bits = [0xff; 32];
                        self.put(code_start, ECL_ANY);
                    }
                    op @ (OP_CLASS | OP_NCLASS) => {
                        info.length = 1;
                        info.single = if op == OP_CLASS { ECL_NONE } else { ECL_ANY };
                        self.put(code_start, info.single);
                        info.bits = self.get_map(code_start + 1);
                        // The room of the map is still needed for a while.
                        if self.lengthrun {
                            let room = code - (code_start + 1);
                            if *lengthptr > max_pattern_size::<U>() - room {
                                self.cb.erroroffset = 0;
                                return Err(ERR20);
                            }
                            *lengthptr += room;
                        }
                        code = code_start + 1;
                        if context.needs_bitmap
                            || info.single != ECL_NONE
                            || info.bits.iter().any(|&bits| bits != 0)
                        {
                            context.needs_bitmap = true;
                        }
                    }
                    _ => {
                        self.put(code_start, ECL_XCLASS);
                        info.single = ECL_XCLASS;
                        info.bits = self.classbits;
                        info.length = (code - code_start) + extra_length;
                    }
                }
            }
        }

        if self.lengthrun {
            *lengthptr += code - code_start;
            code = code_start;
        }
        *pptr = ptr;
        *pcode = code;
        Ok(info)
    }

    /// Negates the code of `info`. Code of one item is changed in place,
    /// combined code gets `ECL_NOT`. `fold_negation()` of the original.
    ///
    /// The map is left alone when `preserve_classbits` is set, because the
    /// caller deals with it.
    fn fold_negation(
        &mut self,
        info: &mut OpInfo,
        lengthptr: &mut usize,
        preserve_classbits: bool,
    ) {
        match info.single {
            // Pushing the negation down into combined code could take time
            // that grows with the square of the length of the class.
            0 => {
                if self.lengthrun {
                    *lengthptr += 1;
                } else {
                    self.put(info.code_start + info.length, ECL_NOT);
                }
                info.length += 1;
            }
            ECL_ANY | ECL_NONE => {
                info.single = if info.single == ECL_NONE {
                    ECL_ANY
                } else {
                    ECL_NONE
                };
                if !self.lengthrun {
                    self.put(info.code_start, info.single);
                }
            }
            _ => {
                if !self.lengthrun {
                    let flags = info.code_start + 1 + U::LINK_SIZE;
                    self.put(flags, self.get(flags) ^ XCL_NOT);
                }
            }
        }
        if !preserve_classbits {
            for bits in &mut info.bits {
                *bits = !*bits;
            }
        }
    }

    /// Combines the code of two operands with `ECL_AND`, `ECL_OR` or
    /// `ECL_XOR` into `lhs`. The code of `rhs` follows the code of `lhs`.
    /// An operand that matches all or none of the characters from 256 on
    /// is folded away. `fold_binary()` of the original.
    fn fold_binary(&mut self, op: u8, lhs: &mut OpInfo, rhs: &OpInfo, lengthptr: &mut usize) {
        // The operand that leaves the other one as it is, and the other
        // kind of single item. With AND the second one makes the result,
        // with OR too, and with XOR it negates the other operand.
        let (identity, other) = if op == ECL_AND {
            (ECL_ANY, ECL_NONE)
        } else {
            (ECL_NONE, ECL_ANY)
        };

        if rhs.single == identity {
            // The result is the left operand.
        } else if lhs.single == identity {
            self.take_operand(lhs, rhs);
        } else if rhs.single == other {
            if op == ECL_XOR {
                self.fold_negation(lhs, lengthptr, true);
            } else {
                if !self.lengthrun {
                    self.put(lhs.code_start, other);
                }
                lhs.length = 1;
                lhs.single = other;
            }
        } else if lhs.single == other {
            if op == ECL_XOR {
                self.take_operand(lhs, rhs);
                self.fold_negation(lhs, lengthptr, true);
            }
        } else {
            // Both are extended classes or combined code.
            if self.lengthrun {
                *lengthptr += 1;
            } else {
                self.put(rhs.code_start + rhs.length, op);
            }
            lhs.length += rhs.length + 1;
            lhs.single = 0;
        }

        for (bits, &rhs_bits) in lhs.bits.iter_mut().zip(&rhs.bits) {
            match op {
                ECL_AND => *bits &= rhs_bits,
                ECL_OR => *bits |= rhs_bits,
                _ => *bits ^= rhs_bits,
            }
        }
    }

    /// Puts the code of `rhs` in the place of the code of `lhs`.
    fn take_operand(&mut self, lhs: &mut OpInfo, rhs: &OpInfo) {
        if !self.lengthrun {
            self.copy_code(rhs.code_start, lhs.code_start, rhs.length);
        }
        lhs.length = rhs.length;
        lhs.single = rhs.single;
    }
}

#[cfg(test)]
mod tests {
    use crate::consts::{PCRE2_ALT_EXTENDED_CLASS, PCRE2_UTF};
    use crate::context::CompileContext;
    use crate::internal::*;

    const SETS: u32 = PCRE2_ALT_EXTENDED_CLASS;
    const UTF_SETS: u32 = PCRE2_ALT_EXTENDED_CLASS | PCRE2_UTF;

    /// The code of a pattern, from the item after the opening bracket.
    fn item(pattern: &[u8], options: u32) -> Vec<u8> {
        let code = crate::compile(pattern, options, None).expect("a valid pattern");
        code.real_code().code[3..].to_vec()
    }

    #[test]
    fn class_without_utf_folds_into_a_map() {
        // php-pcre: not (?[...]), which the 10.44 parser refuses.
        let code = item(b"[a-z--[aeiou]]", SETS);
        assert_eq!(code[0], OP_CLASS);
        let has = |c: u8| code[1 + usize::from(c / 8)] & (1 << (c % 8)) != 0;
        assert!(has(b'b') && has(b'z'));
        assert!(!has(b'a') && !has(b'u') && !has(b'-') && !has(b'['));
        assert_eq!(code[33], OP_KET);
    }

    #[test]
    fn class_of_everything_is_any_character() {
        assert_eq!(item(br"[\w||\W]", UTF_SETS)[0], OP_ALLANY);
    }

    #[test]
    fn operands_from_256_on_stay_with_their_operator() {
        for (pattern, op) in [
            (br"[\p{Greek}&&\p{Lu}]", ECL_AND),
            (br"[\p{Greek}~~\p{Lu}]", ECL_XOR),
        ] {
            let code = item(pattern, UTF_SETS);
            assert_eq!(code[0], OP_ECLASS);
            let length = usize::from(code[1]) << 8 | usize::from(code[2]);
            assert_eq!(code[4], ECL_XCLASS);
            assert_eq!(code[length - 1], op);
            assert_eq!(code[length], OP_KET);
        }
    }

    #[test]
    fn one_operand_from_256_on_is_an_extended_class() {
        // Without a-z the class keeps every character from 256 on, so
        // the operand folds away. Its map stays, empty.
        let code = item(br"[\x{100}-\x{200}--[a-z]]", UTF_SETS);
        assert_eq!(code[0], OP_XCLASS);
        assert_eq!(code[3] & XCL_MAP, XCL_MAP);
        assert!(code[4..36].iter().all(|&bits| bits == 0));
        assert_eq!(item(br"[\x{100}-\x{200}--\x{150}]", UTF_SETS)[0], OP_ECLASS);
    }

    #[test]
    fn classes_reserve_the_room_of_the_original() {
        // The least limits on the compiled length are the ones of the
        // original. The first run reserves more than some classes take.
        for (pattern, options, least) in [
            (&b"[a-z--[aeiou]]"[..], SETS, 77),
            (br"[\w||\W]", UTF_SETS, 77),
            (br"[\p{Greek}&&\p{Lu}]", UTF_SETS, 28),
            (br"[\p{Greek}~~\p{Lu}]", UTF_SETS, 28),
            (br"[\x{100}-\x{200}--\x{150}]", UTF_SETS, 30),
            (br"[[a-z]--[\x{100}]]", UTF_SETS, 52),
        ] {
            let mut context = CompileContext::new();
            context.set_max_pattern_compiled_length(least);
            assert!(crate::compile(pattern, options, Some(&context)).is_ok());
            context.set_max_pattern_compiled_length(least - 1);
            assert!(crate::compile(pattern, options, Some(&context)).is_err());
        }
    }
}
