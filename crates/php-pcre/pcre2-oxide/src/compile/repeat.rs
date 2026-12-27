//! Quantifiers in the code generator. After the part of `compile_branch()`
//! in pcre2_compile.c that handles repetition.

use super::errors::*;
use super::escape::{MAX_REPEAT_COUNT, REPEAT_UNLIMITED};
use super::generate::{Branch, Generator, OFLOW_MAX, REQ_CASELESS, REQ_NONE, REQ_VARY};
use super::meta::*;
use crate::code_unit::CodeUnit;
use crate::consts::PCRE2_UNGREEDY;
use crate::internal::*;
use crate::memory::Memory;

/// What to add to a repeat opcode of a character for the caseless one, the
/// negated one and the negated caseless one. `chartypeoffset` of the
/// original, by the opcodes from `OP_CHAR` to `OP_NOTI`.
const CHARTYPEOFFSET: [u8; 4] = [
    0,
    OP_STARI - OP_STAR,
    OP_NOTSTAR - OP_STAR,
    OP_NOTSTARI - OP_STAR,
];

/// The possessive form of each repeat opcode, or zero when it has none.
/// An item without one is wrapped in an atomic group instead.
/// `opcode_possessify` of the original.
const OPCODE_POSSESSIFY: [u8; OP_CALLOUT as usize + 1] = {
    let mut table = [0; OP_CALLOUT as usize + 1];
    let pairs = [
        (OP_STAR, OP_POSSTAR),
        (OP_PLUS, OP_POSPLUS),
        (OP_QUERY, OP_POSQUERY),
        (OP_UPTO, OP_POSUPTO),
        (OP_STARI, OP_POSSTARI),
        (OP_PLUSI, OP_POSPLUSI),
        (OP_QUERYI, OP_POSQUERYI),
        (OP_UPTOI, OP_POSUPTOI),
        (OP_NOTSTAR, OP_NOTPOSSTAR),
        (OP_NOTPLUS, OP_NOTPOSPLUS),
        (OP_NOTQUERY, OP_NOTPOSQUERY),
        (OP_NOTUPTO, OP_NOTPOSUPTO),
        (OP_NOTSTARI, OP_NOTPOSSTARI),
        (OP_NOTPLUSI, OP_NOTPOSPLUSI),
        (OP_NOTQUERYI, OP_NOTPOSQUERYI),
        (OP_NOTUPTOI, OP_NOTPOSUPTOI),
        (OP_TYPESTAR, OP_TYPEPOSSTAR),
        (OP_TYPEPLUS, OP_TYPEPOSPLUS),
        (OP_TYPEQUERY, OP_TYPEPOSQUERY),
        (OP_TYPEUPTO, OP_TYPEPOSUPTO),
        (OP_CRSTAR, OP_CRPOSSTAR),
        (OP_CRPLUS, OP_CRPOSPLUS),
        (OP_CRQUERY, OP_CRPOSQUERY),
        (OP_CRRANGE, OP_CRPOSRANGE),
    ];
    let mut i = 0;
    while i < pairs.len() {
        table[pairs[i].0 as usize] = pairs[i].1;
        i += 1;
    }
    table
};

/// The length that copies of a group add to the code, for the first run.
/// The original multiplies as signed numbers and refuses an overflow.
fn copies_length(count: u32, length: usize) -> Result<usize, i32> {
    let product = i64::from(count) * i64::try_from(length).unwrap_or(i64::MAX);
    if product > i64::from(i32::MAX) {
        return Err(ERR20);
    }
    Ok(product as usize)
}

impl<U: CodeUnit, M: Memory> Generator<'_, '_, U, M> {
    /// Applies a quantifier to the item before it. `meta` is its code in
    /// the parsed pattern, which tells whether it is greedy, lazy or
    /// possessive.
    pub(super) fn repeat(
        &mut self,
        b: &mut Branch,
        meta: u32,
        mut repeat_min: u32,
        mut repeat_max: u32,
        utf: bool,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        if b.previous_matched_char && repeat_min > 0 {
            b.matched_char = true;
        }

        // A repeat of variable length is remembered for the flags of a
        // required code unit that follows.
        let reqvary = if repeat_min == repeat_max {
            0
        } else {
            REQ_VARY
        };

        // With a minimum of zero the item gives no code units.
        if repeat_min == 0 {
            b.cu = b.zero;
        }

        let greedy_default = u8::from(b.options & PCRE2_UNGREEDY != 0);
        let (repeat_type, mut possessive_quantifier) = match meta {
            META_MINMAX_PLUS | META_ASTERISK_PLUS | META_PLUS_PLUS | META_QUERY_PLUS => (0, true),
            META_MINMAX_QUERY | META_ASTERISK_QUERY | META_PLUS_QUERY | META_QUERY_QUERY => {
                (greedy_default ^ 1, false)
            }
            _ => (greedy_default, false),
        };

        // The parser lets a quantifier stand after an item only.
        let Some(mut previous) = b.previous else {
            return Err(ERR10);
        };
        let mut tempcode = previous;
        let op_previous = self.get(previous);

        // The block is left early where the original jumps to END_REPEAT.
        'end_repeat: {
            match op_previous {
                // A character or a negated character. The item is replaced
                // by a repeat item.
                OP_CHAR | OP_CHARI | OP_NOT | OP_NOTI => {
                    if repeat_max == 1 && repeat_min == 1 {
                        break 'end_repeat;
                    }
                    let op_type = CHARTYPEOFFSET[usize::from(op_previous - OP_CHAR)];
                    let last = self.unit(b.code.saturating_sub(1));

                    // A character has at most four code units, and the
                    // buffer keeps it off the heap.
                    let mut character = [U::default(); 8];
                    let mut length = 1;
                    if utf && U::not_first_cu(last) {
                        // A character of more than one code unit.
                        let mut lastchar = b.code - 1;
                        while lastchar > previous && U::not_first_cu(self.unit(lastchar)) {
                            lastchar -= 1;
                        }
                        let units = self.code.get(lastchar..b.code).unwrap_or_default();
                        length = units.len().min(character.len());
                        character[..length].copy_from_slice(&units[..length]);
                    } else {
                        // With a minimum above one the character is a
                        // required code unit. It may not be one yet when it
                        // is the first item of the branch. The caseless
                        // flag comes from the opcode, because a class like
                        // [Aa] is caseless for one character only.
                        if op_previous <= OP_CHARI && repeat_min > 1 {
                            b.cu.reqcu = last.to_u32();
                            b.cu.reqcuflags = self.cb.req_varyopt;
                            if op_previous == OP_CHARI {
                                b.cu.reqcuflags |= REQ_CASELESS;
                            }
                        }
                        character[0] = last;
                    }
                    if self.single_repeat(
                        b,
                        previous,
                        op_previous,
                        op_type,
                        &character[..length],
                        repeat_min,
                        repeat_max,
                        repeat_type,
                    ) {
                        break 'end_repeat;
                    }
                }

                // A class or a back reference. The repeat goes after the
                // item, and a repeat of zero takes the item away.
                OP_XCLASS | OP_ECLASS | OP_CLASS | OP_NCLASS | OP_REF | OP_REFI | OP_DNREF
                | OP_DNREFI => {
                    if repeat_max == 0 {
                        b.code = previous;
                        break 'end_repeat;
                    }
                    if repeat_max == 1 && repeat_min == 1 {
                        break 'end_repeat;
                    }
                    if repeat_min == 0 && repeat_max == REPEAT_UNLIMITED {
                        self.emit(b, OP_CRSTAR + repeat_type);
                    } else if repeat_min == 1 && repeat_max == REPEAT_UNLIMITED {
                        self.emit(b, OP_CRPLUS + repeat_type);
                    } else if repeat_min == 0 && repeat_max == 1 {
                        self.emit(b, OP_CRQUERY + repeat_type);
                    } else {
                        self.emit(b, OP_CRRANGE + repeat_type);
                        self.emit_imm2(b, repeat_min);
                        // No maximum is written as zero.
                        if repeat_max == REPEAT_UNLIMITED {
                            repeat_max = 0;
                        }
                        self.emit_imm2(b, repeat_max);
                    }
                }

                // A call of a group, or a group of any kind.
                OP_RECURSE | OP_ASSERT | OP_ASSERT_NOT | OP_ASSERT_NA | OP_ASSERTBACK
                | OP_ASSERTBACK_NOT | OP_ASSERTBACK_NA | OP_ASSERT_SCS | OP_ONCE
                | OP_SCRIPT_RUN | OP_BRA | OP_CBRA | OP_COND => {
                    let mut op_previous = op_previous;
                    let mut fixed_calls = false;
                    if op_previous == OP_RECURSE {
                        if repeat_max == 1 && repeat_min == 1 && !possessive_quantifier {
                            break 'end_repeat;
                        }

                        // The calls up to the minimum are copies, so that
                        // each has a backtracking point of its own. A plus
                        // needs none, because a repeated group does that.
                        // When the maximum is above the minimum, one more
                        // copy stands for the optional part.
                        if repeat_min > 0 && (repeat_min != 1 || repeat_max != REPEAT_UNLIMITED) {
                            let mut replicate = repeat_min;
                            if repeat_min == repeat_max {
                                replicate -= 1;
                            }
                            if self.lengthrun {
                                let delta = copies_length(replicate, b.length_prevgroup)?;
                                if OFLOW_MAX.saturating_sub(*lengthptr) < delta {
                                    return Err(ERR20);
                                }
                                *lengthptr += delta;
                            } else {
                                for _ in 0..replicate {
                                    self.copy_code(previous, b.code, b.length_prevgroup);
                                    previous = b.code;
                                    b.code += b.length_prevgroup;
                                }
                            }
                            if repeat_min == repeat_max {
                                fixed_calls = true;
                            } else {
                                if repeat_max != REPEAT_UNLIMITED {
                                    repeat_max -= repeat_min;
                                }
                                repeat_min = 0;
                            }
                        }

                        // The call is wrapped in a group, which is repeated
                        // like any other. Such a group may match nothing.
                        if !fixed_calls {
                            let length = if self.lengthrun {
                                1 + U::LINK_SIZE
                            } else {
                                b.length_prevgroup
                            };
                            self.copy_code(previous, previous + 1 + U::LINK_SIZE, length);
                            op_previous = OP_BRA;
                            self.put(previous, OP_BRA);
                            self.put_link(previous + 1, (1 + U::LINK_SIZE + length) as u32);
                            self.put(previous + 1 + U::LINK_SIZE + length, OP_KET);
                            self.put_link(
                                previous + 2 + U::LINK_SIZE + length,
                                (1 + U::LINK_SIZE + length) as u32,
                            );
                            b.code += 2 + 2 * U::LINK_SIZE;
                            b.length_prevgroup += 2 + 2 * U::LINK_SIZE;
                            b.group_return = -1;
                        }
                    }

                    if !fixed_calls
                        && self.repeat_group(
                            b,
                            previous,
                            op_previous,
                            repeat_min,
                            repeat_max,
                            repeat_type,
                            &mut possessive_quantifier,
                            lengthptr,
                        )?
                    {
                        break 'end_repeat;
                    }
                }

                // A character type such as \d or a property. The item is
                // replaced by a repeat item, like a character.
                _ => {
                    if op_previous >= OP_EODN || op_previous <= OP_WORD_BOUNDARY {
                        return Err(ERR10);
                    }
                    if repeat_max == 1 && repeat_min == 1 {
                        break 'end_repeat;
                    }
                    if self.single_repeat(
                        b,
                        previous,
                        op_previous,
                        OP_TYPESTAR - OP_STAR,
                        &[],
                        repeat_min,
                        repeat_max,
                        repeat_type,
                    ) {
                        break 'end_repeat;
                    }
                }
            }

            // A possessive quantifier that the code above did not handle
            // itself. Some repeat opcodes have a possessive form, and
            // anything else is wrapped in an atomic group. The repeat
            // starts at `tempcode`.
            if possessive_quantifier {
                // An exact repeat is not changed. A repeat of the rest may
                // follow it, for a quantifier such as {5,6}.
                let first = self.get(tempcode);
                match first {
                    OP_TYPEEXACT => {
                        let item = self.get(tempcode + 1 + U::IMM2_SIZE);
                        tempcode += U::OP_LENGTHS[usize::from(first)];
                        if item == OP_PROP || item == OP_NOTPROP {
                            tempcode += 2;
                        }
                    }

                    // A character alone is an exact repeat of one.
                    OP_CHAR | OP_CHARI | OP_NOT | OP_NOTI | OP_EXACT | OP_EXACTI | OP_NOTEXACT
                    | OP_NOTEXACTI => {
                        tempcode += U::OP_LENGTHS[usize::from(first)];
                        if utf {
                            tempcode += U::extra_units(self.unit(tempcode - 1));
                        }
                    }

                    // The repeat of a class stands at its end.
                    OP_CLASS | OP_NCLASS => tempcode += 1 + U::CLASS_MAP_SIZE,
                    OP_XCLASS | OP_ECLASS => tempcode += self.get_link(tempcode + 1) as usize,
                    OP_REF | OP_REFI | OP_DNREF | OP_DNREFI => {
                        tempcode += U::OP_LENGTHS[usize::from(first)];
                    }
                    _ => {}
                }

                // Nothing is left to do when an exact repeat stands alone.
                if b.code > tempcode {
                    let mut len = b.code - tempcode;
                    let repcode = self.get(tempcode);
                    let possessive = OPCODE_POSSESSIFY
                        .get(usize::from(repcode))
                        .copied()
                        .unwrap_or(0);
                    if possessive > 0 {
                        self.put(tempcode, possessive);
                    } else {
                        self.copy_code(tempcode, tempcode + 1 + U::LINK_SIZE, len);
                        b.code += 1 + U::LINK_SIZE;
                        len += 1 + U::LINK_SIZE;
                        self.put(tempcode, OP_ONCE);
                        self.emit(b, OP_KET);
                        self.emit_link(b, len as u32);
                        self.put_link(tempcode + 1, len as u32);
                    }
                }
            }
        }

        // What follows an item of variable length is marked as such.
        self.cb.req_varyopt |= reqvary;
        Ok(())
    }

    /// Writes the repeat of a single character or of a character type,
    /// `OUTPUT_SINGLE_REPEAT` of the original. `character` has the code
    /// units of the character, or nothing for a character type, whose
    /// opcode is `op_previous`. Returns whether the quantifier is done,
    /// without the handling of a possessive one.
    #[allow(clippy::too_many_arguments)]
    fn single_repeat(
        &mut self,
        b: &mut Branch,
        previous: usize,
        op_previous: u8,
        op_type: u8,
        character: &[U],
        repeat_min: u32,
        mut repeat_max: u32,
        repeat_type: u8,
    ) -> bool {
        // A property has its type and value after the opcode.
        let property = (character.is_empty()
            && (op_previous == OP_PROP || op_previous == OP_NOTPROP))
            .then(|| (self.get(previous + 1), self.get(previous + 2)));

        // The repeat usually takes the place of the item.
        let oldcode = b.code;
        b.code = previous;

        // A maximum of zero leaves the item out. Perl allows that.
        if repeat_max == 0 {
            return true;
        }
        let repeat_type = repeat_type + op_type;

        if repeat_min == 0 {
            // A minimum of zero is *, ? or a repeat up to the maximum.
            if repeat_max == REPEAT_UNLIMITED {
                self.emit(b, OP_STAR + repeat_type);
            } else if repeat_max == 1 {
                self.emit(b, OP_QUERY + repeat_type);
            } else {
                self.emit(b, OP_UPTO + repeat_type);
                self.emit_imm2(b, repeat_max);
            }
        } else if repeat_min == 1 {
            // A minimum of one is +, or the item stays and a repeat up to
            // one less than the maximum follows it.
            if repeat_max == REPEAT_UNLIMITED {
                self.emit(b, OP_PLUS + repeat_type);
            } else {
                b.code = oldcode;
                if repeat_max == 1 {
                    return true;
                }
                self.emit(b, OP_UPTO + repeat_type);
                self.emit_imm2(b, repeat_max - 1);
            }
        } else {
            // An exact repeat, which has no lazy form. For {n,m} a repeat
            // of the rest follows it.
            self.emit(b, OP_EXACT + op_type);
            self.emit_imm2(b, repeat_min);
            if repeat_max != repeat_min {
                self.emit_repeated_item(b, op_previous, character, property);
                if repeat_max == REPEAT_UNLIMITED {
                    self.emit(b, OP_STAR + repeat_type);
                } else {
                    repeat_max -= repeat_min;
                    if repeat_max == 1 {
                        self.emit(b, OP_QUERY + repeat_type);
                    } else {
                        self.emit(b, OP_UPTO + repeat_type);
                        self.emit_imm2(b, repeat_max);
                    }
                }
            }
        }

        self.emit_repeated_item(b, op_previous, character, property);
        false
    }

    /// Writes what a repeat opcode repeats, a character or a character
    /// type with the data of its property.
    fn emit_repeated_item(
        &mut self,
        b: &mut Branch,
        op_previous: u8,
        character: &[U],
        property: Option<(u8, u8)>,
    ) {
        if character.is_empty() {
            self.emit(b, op_previous);
            if let Some((ptype, pvalue)) = property {
                self.emit(b, ptype);
                self.emit(b, pvalue);
            }
        } else {
            for &unit in character {
                self.emit(b, unit.to_u32());
            }
        }
    }

    /// Repeats a group. `previous` is its start and `op_previous` its
    /// opcode, which is one of the plain ones. The special forms such as
    /// `OP_SBRA` and `OP_BRAPOS` are made here. Returns whether the
    /// quantifier is done, without the handling of a possessive one.
    ///
    /// The group stands in the code as often as the minimum says. For a
    /// limited maximum the optional copies follow, each nested in the one
    /// before. For no maximum the closing of the last copy loops back.
    #[allow(clippy::too_many_arguments)]
    fn repeat_group(
        &mut self,
        b: &mut Branch,
        mut previous: usize,
        op_previous: u8,
        repeat_min: u32,
        mut repeat_max: u32,
        repeat_type: u8,
        possessive_quantifier: &mut bool,
        lengthptr: &mut usize,
    ) -> Result<bool, i32> {
        let len = b.code - previous;
        // The start of the last nested group that waits for its end.
        let mut bralink: Option<usize> = None;
        let mut brazeroptr = None;

        if repeat_max == 1 && repeat_min == 1 && !*possessive_quantifier {
            return Ok(true);
        }

        // A repeat of a DEFINE group, or of a group with a false condition
        // and one branch, is pointless. Perl allows it, so it is ignored.
        if op_previous == OP_COND
            && self.get(previous + U::LINK_SIZE + 1) == OP_FALSE
            && self.get(previous + self.get_link(previous + 1) as usize) != OP_ALT
        {
            return Ok(true);
        }

        // An assertion can be repeated, as in Perl. Without a maximum it
        // gets one more than the minimum. One more than the greatest count
        // stands for no maximum, and the code of such repeats would change
        // the opcode of the assertion into another kind of group.
        if op_previous < OP_ONCE && repeat_max == REPEAT_UNLIMITED {
            repeat_max = (repeat_min + 1).min(MAX_REPEAT_COUNT);
        }

        if repeat_min == 0 {
            // The group stands once and gets an opcode in front that makes
            // it optional. A group that is repeated zero times stays, with
            // an opcode that skips it, because it may be called from
            // elsewhere.
            if repeat_max <= 1 || repeat_max == REPEAT_UNLIMITED {
                self.copy_code(previous, previous + 1, len);
                b.code += 1;
                if repeat_max == 0 {
                    self.put(previous, OP_SKIPZERO);
                    return Ok(true);
                }
                brazeroptr = Some(previous);
                self.put(previous, OP_BRAZERO + repeat_type);
                previous += 1;
            } else {
                // With a limited maximum above one the copies are nested,
                // and this is the first of them. The link of the new group
                // is filled in at its end.
                self.copy_code(previous, previous + 2 + U::LINK_SIZE, len);
                b.code += 2 + U::LINK_SIZE;
                self.put(previous, OP_BRAZERO + repeat_type);
                self.put(previous + 1, OP_BRA);
                previous += 2;
                bralink = Some(previous);
                self.put_link(previous, 0);
                previous += U::LINK_SIZE;
            }
            if repeat_max != REPEAT_UNLIMITED {
                repeat_max -= 1;
            }
        } else {
            // The group stands as often as the minimum says.
            if repeat_min > 1 {
                if self.lengthrun {
                    let delta = copies_length(repeat_min - 1, b.length_prevgroup)?;
                    if OFLOW_MAX.saturating_sub(*lengthptr) < delta {
                        return Err(ERR20);
                    }
                    *lengthptr += delta;
                } else {
                    // The first code unit of the group is a required one
                    // as well when there is none yet.
                    if b.groupsetfirstcu && b.cu.reqcuflags >= REQ_NONE {
                        b.cu.reqcu = b.cu.firstcu;
                        b.cu.reqcuflags = b.cu.firstcuflags;
                    }
                    for _ in 1..repeat_min {
                        self.copy_code(previous, b.code, len);
                        b.code += len;
                    }
                }
            }
            if repeat_max != REPEAT_UNLIMITED {
                repeat_max -= repeat_min;
            }
        }

        if repeat_max != REPEAT_UNLIMITED {
            // The optional copies. Each has an opcode in front, and all but
            // the last one start a nested group.
            if self.lengthrun && repeat_max > 0 {
                let nesting = 2 + 2 * U::LINK_SIZE;
                let delta = copies_length(repeat_max, b.length_prevgroup + 1 + nesting)?;
                if (OFLOW_MAX + nesting).saturating_sub(*lengthptr) < delta {
                    return Err(ERR20);
                }
                // The last copy is not nested.
                *lengthptr += delta - nesting;
            } else {
                for i in (1..=repeat_max).rev() {
                    self.emit(b, OP_BRAZERO + repeat_type);
                    if i != 1 {
                        self.emit(b, OP_BRA);
                        let linkoffset = bralink.map_or(0, |link| b.code - link);
                        bralink = Some(b.code);
                        self.emit_link(b, linkoffset as u32);
                    }
                    self.copy_code(previous, b.code, len);
                    b.code += len;
                }
            }

            // The nested groups end here. Their links held the chain of
            // the groups that wait.
            while let Some(link) = bralink {
                let linkoffset = b.code - link + 1;
                let bra = b.code - linkoffset;
                let oldlinkoffset = self.get_link(bra + 1) as usize;
                bralink = (oldlinkoffset != 0).then(|| link.saturating_sub(oldlinkoffset));
                self.emit(b, OP_KET);
                self.emit_link(b, linkoffset as u32);
                self.put_link(bra + 1, linkoffset as u32);
            }
            return Ok(false);
        }

        // Without a maximum the closing of the last copy loops back.
        let ketcode = b.code - 1 - U::LINK_SIZE;
        let bracode = ketcode.saturating_sub(self.get_link(ketcode + 1) as usize);
        if self.get(bracode) < OP_ONCE {
            return Err(ERR10);
        }

        // A possessive repeat of an atomic group is the same as one of a
        // plain group.
        if self.get(bracode) == OP_ONCE && *possessive_quantifier {
            self.put(bracode, OP_BRA);
        }

        if self.get(bracode) == OP_ONCE || self.get(bracode) == OP_SCRIPT_RUN {
            self.put(ketcode, OP_KETRMAX + repeat_type);
            return Ok(false);
        }

        // A group that can match an empty string gets the form that is
        // checked for it when it runs. A conditional group with one branch
        // can do so without showing it in what the group gave back.
        if !self.lengthrun {
            if b.group_return < 0 {
                self.put(bracode, self.get(bracode).wrapping_add(OP_SBRA - OP_BRA));
            }
            if self.get(bracode) == OP_COND
                && self.get(bracode + self.get_link(bracode + 1) as usize) != OP_ALT
            {
                self.put(bracode, OP_SCOND);
            }
        }

        if !*possessive_quantifier {
            self.put(ketcode, OP_KETRMAX + repeat_type);
            return Ok(false);
        }

        let opcode = self.get(bracode);
        if opcode == OP_COND || opcode == OP_SCOND {
            // The conditions have no possessive form. The whole group is
            // wrapped in a possessive group without capture.
            let mut nlen = b.code - bracode;
            self.copy_code(bracode, bracode + 1 + U::LINK_SIZE, nlen);
            b.code += 1 + U::LINK_SIZE;
            nlen += 1 + U::LINK_SIZE;
            self.put(
                bracode,
                if opcode == OP_COND {
                    OP_BRAPOS
                } else {
                    OP_SBRAPOS
                },
            );
            self.emit(b, OP_KETRPOS);
            self.emit_link(b, nlen as u32);
            self.put_link(bracode + 1, nlen as u32);
        } else {
            // The possessive form of the opcode is the next one.
            self.put(bracode, opcode.wrapping_add(1));
            self.put(ketcode, OP_KETRPOS);
        }

        // With a minimum of zero or one that is all. With a higher one the
        // copies before need the atomic group that the caller adds.
        if let Some(brazero) = brazeroptr {
            self.put(brazero, OP_BRAPOSZERO);
        }
        if repeat_min < 2 {
            *possessive_quantifier = false;
        }
        Ok(false)
    }
}
