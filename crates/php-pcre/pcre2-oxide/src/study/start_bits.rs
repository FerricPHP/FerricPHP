//! The map of the code units that can start a match. After
//! `set_table_bit()`, `set_type_bits()`, `set_nottype_bits()` and
//! `set_start_bits()` in pcre2_study.c.
//!
//! In UTF-8 mode the map has the first bytes of the characters. A class
//! maps characters, so its characters above 127 set the bits of their
//! first bytes.

use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::levels::{on_demand, Handover, Levels, NoBlocks};
use crate::reader;
use crate::utf::{not_first_cu, ord2utf};
use crate::xclass::{item as list_item, lists_size};

/// What the scan of a group finds, the `SSB_` values of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// No map: a match can start with any code unit.
    Fail,
    /// Every match starts with a code unit of the map.
    Done,
    /// The group may match nothing, so what follows it counts too.
    Continue,
    /// An opcode that the scan does not know.
    Unknown,
    /// Too many groups inside one another.
    TooDeep,
    /// No memory for the scans that wait for another one.
    NoMemory,
}

/// The scan of one group, with the local variables of `set_start_bits()`
/// of the original.
#[derive(Clone, Copy)]
struct Frame {
    /// The start of the branch that is scanned.
    code: usize,
    /// The place of the scan in the branch. It is the group inside while
    /// the scan waits for it.
    tcode: usize,
    yield_: Found,
    /// The group inside may be skipped, so the scan goes on after it even
    /// when every match of it starts with a code unit of the map.
    optional: bool,
}

/// The value of the free places of the list of scans.
impl Default for Frame {
    fn default() -> Self {
        Frame {
            code: 0,
            tcode: 0,
            yield_: Found::Done,
            optional: false,
        }
    }
}

/// The count of scans in one array of the list of scans. All 32 arrays
/// have room for more scans than the limit of 1000 lets wait.
const SCAN_ARRAY: usize = 32;

/// The scans that wait for the scan of a group inside, with the one that
/// runs on top.
type Scans<'s> = Levels<'s, Frame, NoBlocks, SCAN_ARRAY>;

/// How a scan goes on.
enum Step {
    /// The group at this index is scanned first.
    Call(usize),
    /// The scan is complete.
    Return(Found),
}

/// The scan of the code for the map.
pub(super) struct StartBits<'a, U: CodeUnit> {
    pub code: &'a [U],
    /// The data before the code, which ends with the lists of characters
    /// of the extended classes.
    pub char_lists: &'a [U],
    pub tables: &'a [u8],
    pub utf: bool,
    pub ucp: bool,
    /// The map, a bit for each code unit below 256.
    pub map: [u8; 32],
    /// The count of groups scanned. The original counts them, it does not
    /// measure the depth, and stops at 1000.
    pub calls: u32,
}

impl<U: CodeUnit> StartBits<'_, U> {
    fn op(&self, at: usize) -> u8 {
        reader::op(self.code, at)
    }

    fn link(&self, at: usize) -> usize {
        reader::link(self.code, at)
    }

    /// `SET_BIT`.
    fn set_bit(&mut self, c: u32) {
        self.map[(c / 8) as usize] |= 1 << (c & 7);
    }

    /// The position after the closing of the group at `at`.
    fn after_group(&self, at: usize) -> usize {
        // Damaged code goes to the end.
        reader::group_end(self.code, at).map_or(self.code.len(), |end| end + 1 + U::LINK_SIZE)
    }

    /// Sets the bit of a character in the code, and of its other case when
    /// caseless, `set_table_bit()`. Gives the position after the character.
    /// In 8 bits a UTF-8 character sets the bit of its first byte. In 16
    /// and 32 bits a code unit above 255 sets the bit of 255. In UTF-8 and
    /// UTF-16 the whole character is read, so that the scan goes on after
    /// it.
    fn set_table_bit(&mut self, at: usize, caseless: bool) -> usize {
        let first = reader::unit(self.code, at);
        self.set_bit(first.min(0xff));
        let mut after = at + 1;
        let mut c = first;
        let several = match U::WIDTH {
            8 => first >= 0xc0,
            16 => first & 0xfc00 == 0xd800,
            _ => false,
        };
        if self.utf && several {
            after = at;
            c = get_char_inc(self.code, &mut after, true);
        }
        if caseless {
            if self.utf || self.ucp {
                let other = ucd_othercase(c);
                if U::WIDTH != 8 {
                    self.set_bit(other.min(0xff));
                } else if self.utf {
                    let mut buffer = [0; 4];
                    ord2utf(other, &mut buffer);
                    self.set_bit(u32::from(buffer[0]));
                } else if other < 256 {
                    self.set_bit(other);
                }
            } else if c < 256 {
                self.set_bit(u32::from(self.tables[FCC_OFFSET + c as usize]));
            }
        }
        after
    }

    /// Sets the bits of a character type, `set_type_bits()`. In UTF-8 mode
    /// the map of the tables covers the bytes below 128, and the characters
    /// from 128 to 255 set the bits of their first bytes. The original looks
    /// them up in the first map of the tables whatever the type.
    fn set_type_bits(&mut self, cbit_type: usize, table_limit: usize) {
        for c in 0..table_limit {
            self.map[c] |= self.tables[c + CBITS_OFFSET + cbit_type];
        }
        if table_limit == 32 {
            return;
        }
        for c in 128..256u32 {
            if self.tables[CBITS_OFFSET + (c / 8) as usize] & (1 << (c & 7)) != 0 {
                let mut buffer = [0; 4];
                ord2utf(c, &mut buffer);
                self.set_bit(u32::from(buffer[0]));
            }
        }
    }

    /// Sets the bits of the characters that are not of a type,
    /// `set_nottype_bits()`. In UTF-8 mode every first byte of a character
    /// above 127 may start one.
    fn set_nottype_bits(&mut self, cbit_type: usize, table_limit: usize) {
        for c in 0..table_limit {
            self.map[c] |= !self.tables[c + CBITS_OFFSET + cbit_type];
        }
        if table_limit != 32 {
            self.map[24..32].fill(0xff);
        }
    }

    /// The bits of horizontal space, for `\h`.
    fn set_hspace_bits(&mut self) {
        self.set_bit(0x09);
        self.set_bit(0x20);
        if U::WIDTH != 8 {
            // NBSP and every code unit from 255 on, whatever the mode.
            self.set_bit(0xa0);
            self.set_bit(0xff);
        } else if self.utf {
            // The first bytes of U+00A0, U+1680, U+180E, U+2000 to U+205F
            // and U+3000.
            for c in [0xc2, 0xe1, 0xe2, 0xe3] {
                self.set_bit(c);
            }
        } else {
            self.set_bit(0xa0);
        }
    }

    /// The bits of vertical space, for `\v` and `\R`.
    fn set_vspace_bits(&mut self) {
        for c in [0x0a, 0x0b, 0x0c, 0x0d] {
            self.set_bit(c);
        }
        if U::WIDTH != 8 {
            // NEL and every code unit from 255 on, whatever the mode.
            self.set_bit(0x85);
            self.set_bit(0xff);
        } else if self.utf {
            // The first bytes of U+0085 and of U+2028 and U+2029.
            self.set_bit(0xc2);
            self.set_bit(0xe2);
        } else {
            self.set_bit(0x85);
        }
    }

    /// Sets the bits for a single character type. False for a type that
    /// any character may have.
    fn set_char_type_bits(&mut self, ctype: u8, table_limit: usize) -> bool {
        match ctype {
            OP_HSPACE => self.set_hspace_bits(),
            OP_ANYNL | OP_VSPACE => self.set_vspace_bits(),
            OP_NOT_DIGIT => self.set_nottype_bits(CBIT_DIGIT, table_limit),
            OP_DIGIT => self.set_type_bits(CBIT_DIGIT, table_limit),
            OP_NOT_WHITESPACE => self.set_nottype_bits(CBIT_SPACE, table_limit),
            OP_WHITESPACE => self.set_type_bits(CBIT_SPACE, table_limit),
            OP_NOT_WORDCHAR => self.set_nottype_bits(CBIT_WORD, table_limit),
            OP_WORDCHAR => self.set_type_bits(CBIT_WORD, table_limit),
            _ => return false,
        }
        true
    }

    /// Adds the bits of the map of a class. In UTF-8 mode a character from
    /// 128 to 255 sets the bit of its first byte, which covers 64
    /// characters.
    fn add_class_map(&mut self, classmap: usize) {
        let units = self.code.get(classmap..).unwrap_or_default();
        let byte = |k: usize| U::byte_of(units, k).unwrap_or(0);
        if U::WIDTH == 8 && self.utf {
            for (c, bits) in self.map.iter_mut().enumerate().take(16) {
                *bits |= byte(c);
            }
            let mut c = 128;
            while c < 256 {
                if byte(c / 8) & (1 << (c & 7)) != 0 {
                    self.set_bit(((c >> 6) | 0xc0) as u32);
                    c = (c & 0xc0) + 0x40;
                } else {
                    c += 1;
                }
            }
        } else {
            for (c, bits) in self.map.iter_mut().enumerate().take(32) {
                *bits |= byte(c);
            }
        }
    }

    /// The first bytes of the characters in the list of an XCLASS in UTF-8
    /// mode. Gives false for an item that does not exist.
    fn add_xclass_list(&mut self, mut p: usize) -> bool {
        loop {
            let item = self.op(p);
            p += 1;
            match item {
                XCL_SINGLE => {
                    let b = self.op(p);
                    p += 1;
                    while not_first_cu(self.op(p)) {
                        p += 1;
                    }
                    self.set_bit(u32::from(b));
                }
                XCL_RANGE => {
                    let b = self.op(p);
                    p += 1;
                    while not_first_cu(self.op(p)) {
                        p += 1;
                    }
                    let e = self.op(p);
                    p += 1;
                    while not_first_cu(self.op(p)) {
                        p += 1;
                    }
                    for c in b..=e {
                        self.set_bit(u32::from(c));
                    }
                }
                XCL_END => return true,
                _ => return false,
            }
        }
    }

    /// Sets the bits from the first byte of one character to the first
    /// byte of another.
    fn set_first_bytes(&mut self, start: u32, end: u32) {
        let mut buffer = [0; 4];
        ord2utf(start, &mut buffer);
        let first = buffer[0];
        ord2utf(end, &mut buffer);
        for b in first..=buffer[0] {
            self.set_bit(u32::from(b));
        }
    }

    /// The first bytes of the characters in the lists of characters of an
    /// XCLASS, `study_char_list()`. `p` is at the item that refers to the
    /// lists. Gives false for lists that end outside the data.
    ///
    /// A list has the ends of its ranges, each marked with `XCL_CHAR_END`,
    /// and the starts of the ranges of more than one character. A range
    /// can run from one list into the next.
    fn add_char_lists(&mut self, p: usize) -> bool {
        let mut kind = ((u32::from(self.op(p)) << 8) | u32::from(self.op(p + 1))) & XCL_TYPE_MASK;
        let offset = self.link(p + 2) << 1;
        let Some(mut next_char) = lists_size(self.char_lists).checked_sub(offset) else {
            return false;
        };
        let lists = self.char_lists;
        let mut list_ind = 0;
        let mut char_list_add = XCL_CHAR_LIST_LOW_16_ADD;
        let mut range_start = NOTACHAR;
        if kind & XCL_BEGIN_WITH_RANGE != 0 {
            range_start = XCL_CHAR_LIST_LOW_16_START;
        }

        while kind > 0 {
            let width = if list_ind <= 1 { 2 } else { 4 };
            let mut item_count = kind & XCL_ITEM_COUNT_MASK;
            if item_count == XCL_ITEM_COUNT_MASK {
                let Some(count) = list_item(lists, next_char, 0, width) else {
                    return false;
                };
                item_count = count;
                next_char += width;
            }

            for _ in 0..item_count {
                let Some(value) = list_item(lists, next_char, 0, width) else {
                    return false;
                };
                next_char += width;
                let c = char_list_add.wrapping_add(value >> XCL_CHAR_SHIFT);
                if value & XCL_CHAR_END != 0 {
                    self.set_first_bytes(range_start.min(c), c);
                    range_start = NOTACHAR;
                } else {
                    range_start = c;
                }
            }

            list_ind += 1;
            kind >>= XCL_TYPE_BIT_LEN;

            if range_start == NOTACHAR {
                if kind & XCL_BEGIN_WITH_RANGE != 0 {
                    range_start = if list_ind == 1 {
                        XCL_CHAR_LIST_HIGH_16_START
                    } else {
                        XCL_CHAR_LIST_LOW_32_START
                    };
                }
            } else if kind & XCL_BEGIN_WITH_RANGE == 0 {
                // A range that is open at the end of a list ends there.
                let range_end = if list_ind == 1 {
                    XCL_CHAR_LIST_LOW_16_END
                } else {
                    XCL_CHAR_LIST_HIGH_16_END
                };
                self.set_first_bytes(range_start, range_end);
                range_start = NOTACHAR;
            }

            char_list_add = if list_ind == 1 {
                XCL_CHAR_LIST_HIGH_16_ADD
            } else {
                XCL_CHAR_LIST_LOW_32_ADD
            };
        }
        true
    }

    /// Scans the branches of the group at `code` and sets the bits of the
    /// code units that can start them, `set_start_bits()`.
    ///
    /// The original calls itself for a group in a branch. Here the scan of
    /// a group runs until it reaches a group inside. The scan of that
    /// group goes on top of it on a stack then, and it goes on when that
    /// scan is complete. The order of the scans is the one of the calls in
    /// the original.
    ///
    /// The scans are on a list on the stack, which gets an array for more
    /// of them when a scan needs one, so the stack grows with the depth of
    /// the groups as it does in the original.
    pub fn set_start_bits(&mut self, code: usize) -> Found {
        let Some(whole) = self.open(code) else {
            return Found::TooDeep;
        };
        let mut calls = Handover::start(whole);
        on_demand(&NoBlocks, &Found::NoMemory, &mut |scans: &mut Scans<'_>| {
            self.start_bits_scans(&mut calls, scans)
        })
    }

    /// The scans of `set_start_bits()` on a list, from where `calls` is.
    /// A scan that the list has no room for ends them without memory, and
    /// they go on from it when the list has room. The function is not
    /// inlined, which keeps its variables out of the calls that set up the
    /// arrays of the list.
    #[inline(never)]
    fn start_bits_scans(&mut self, calls: &mut Handover<Frame>, scans: &mut Scans<'_>) -> Found {
        if calls.resume(scans).is_err() {
            return Found::NoMemory;
        }
        // What the scan that was complete last found. A scan that waits
        // for room on the list follows no such scan.
        let mut returned = None;
        while let Some(frame) = scans.last_mut() {
            match self.scan(frame, returned.take()) {
                Step::Call(group) => {
                    let Some(inside) = self.open(group) else {
                        return Found::TooDeep;
                    };
                    if calls.call(inside, scans).is_err() {
                        return Found::NoMemory;
                    }
                }
                Step::Return(found @ (Found::Done | Found::Continue)) => {
                    scans.pop();
                    returned = Some(found);
                }
                // Every scan that waits passes these on, so they end the
                // whole scan.
                Step::Return(found) => return found,
            }
        }
        // The scan of the whole code was complete last.
        returned.unwrap_or(Found::Fail)
    }

    /// The first item of the branch that starts at `code`.
    fn branch_start(&self, code: usize) -> usize {
        let mut tcode = code + 1 + U::LINK_SIZE;
        if matches!(self.op(code), OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS) {
            tcode += U::IMM2_SIZE;
        }
        tcode
    }

    /// Starts the scan of the group at `code`. Gives nothing when the
    /// groups scanned so far are too many. The original counts its calls,
    /// it does not measure their depth, and the count also limits the
    /// scans that wait for another one.
    fn open(&mut self, code: usize) -> Option<Frame> {
        self.calls += 1;
        if self.calls > 1000 {
            return None;
        }
        Some(Frame {
            code,
            tcode: self.branch_start(code),
            yield_: Found::Done,
            optional: false,
        })
    }

    /// Scans the group of `frame` until it is complete or reaches a group
    /// inside. `returned` is what the scan of the group that it waited for
    /// found, which is a map or a group that may match nothing. At the
    /// start it is nothing. The loops of `set_start_bits()` of the
    /// original.
    fn scan(&mut self, frame: &mut Frame, returned: Option<Found>) -> Step {
        // In UTF-8 the bytes from 128 on start characters of their own.
        let table_limit = if U::WIDTH == 8 && self.utf { 16 } else { 32 };
        let mut code = frame.code;
        let mut tcode = frame.tcode;
        let mut yield_ = frame.yield_;
        let mut try_next = true;

        // The scan goes on after the group for which it waited. A group
        // that must be there and has a map ends the branch.
        if let Some(found) = returned {
            if found == Found::Done && !frame.optional {
                try_next = false;
            } else {
                tcode = self.after_group(tcode);
            }
        }
        // Keeps the place of the scan and asks for the scan of the group
        // at it.
        let mut call = |code, tcode, yield_, optional| {
            *frame = Frame {
                code,
                tcode,
                yield_,
                optional,
            };
            Step::Call(tcode)
        };

        loop {
            while try_next {
                let op = self.op(tcode);
                match op {
                    OP_ACCEPT | OP_ASSERT_ACCEPT | OP_ALLANY | OP_ANY | OP_ANYBYTE | OP_CIRCM
                    | OP_CLOSE | OP_COMMIT | OP_COMMIT_ARG | OP_COND | OP_CREF | OP_FALSE
                    | OP_TRUE | OP_DNCREF | OP_DNREF | OP_DNREFI | OP_DNRREF | OP_DOLL
                    | OP_DOLLM | OP_END | OP_EOD | OP_EODN | OP_EXTUNI | OP_FAIL | OP_MARK
                    | OP_NOT | OP_NOTEXACT | OP_NOTEXACTI | OP_NOTI | OP_NOTMINPLUS
                    | OP_NOTMINPLUSI | OP_NOTMINQUERY | OP_NOTMINQUERYI | OP_NOTMINSTAR
                    | OP_NOTMINSTARI | OP_NOTMINUPTO | OP_NOTMINUPTOI | OP_NOTPLUS
                    | OP_NOTPLUSI | OP_NOTPOSPLUS | OP_NOTPOSPLUSI | OP_NOTPOSQUERY
                    | OP_NOTPOSQUERYI | OP_NOTPOSSTAR | OP_NOTPOSSTARI | OP_NOTPOSUPTO
                    | OP_NOTPOSUPTOI | OP_NOTPROP | OP_NOTQUERY | OP_NOTQUERYI | OP_NOTSTAR
                    | OP_NOTSTARI | OP_NOTUPTO | OP_NOTUPTOI | OP_NOT_HSPACE | OP_NOT_VSPACE
                    | OP_PRUNE | OP_PRUNE_ARG | OP_RECURSE | OP_REF | OP_REFI | OP_REVERSE
                    | OP_VREVERSE | OP_RREF | OP_SCOND | OP_SET_SOM | OP_SKIP | OP_SKIP_ARG
                    | OP_SOD | OP_SOM | OP_THEN | OP_THEN_ARG | OP_ECLASS => {
                        return Step::Return(Found::Fail);
                    }

                    // ^ without multiline stands only at the start of an
                    // anchored branch.
                    OP_CIRC => tcode += U::OP_LENGTHS[usize::from(OP_CIRC)],

                    // A real property gives no map. The list of the other
                    // cases of a character does.
                    OP_PROP => {
                        if self.op(tcode + 1) != PT_CLIST {
                            return Step::Return(Found::Fail);
                        }
                        let set = usize::from(self.op(tcode + 2));
                        for &c in UCD_CASELESS_SETS[set..]
                            .iter()
                            .take_while(|&&c| c < NOTACHAR)
                        {
                            let mut c = c;
                            if U::WIDTH == 8 && self.utf {
                                let mut buffer = [0; 4];
                                ord2utf(c, &mut buffer);
                                c = u32::from(buffer[0]);
                            }
                            self.set_bit(c.min(0xff));
                        }
                        try_next = false;
                    }

                    OP_WORD_BOUNDARY
                    | OP_NOT_WORD_BOUNDARY
                    | OP_UCP_WORD_BOUNDARY
                    | OP_NOT_UCP_WORD_BOUNDARY => tcode += 1,

                    // A lookahead before an item that sets the start counts
                    // as nothing. Otherwise it is scanned like a group.
                    OP_ASSERT | OP_ASSERT_NA => {
                        let ncode = self.next_significant(self.after_group(tcode));
                        let sets_start = match self.op(ncode) {
                            OP_PROP => self.op(ncode + 1) == PT_CLIST,
                            OP_ANYNL | OP_CHAR | OP_CHARI | OP_EXACT | OP_EXACTI | OP_HSPACE
                            | OP_MINPLUS | OP_MINPLUSI | OP_PLUS | OP_PLUSI | OP_POSPLUS
                            | OP_POSPLUSI | OP_VSPACE | OP_DIGIT | OP_NOT_DIGIT | OP_WORDCHAR
                            | OP_NOT_WORDCHAR | OP_WHITESPACE | OP_NOT_WHITESPACE => true,
                            _ => false,
                        };
                        if !sets_start {
                            return call(code, tcode, yield_, false);
                        }
                        tcode = ncode;
                    }

                    OP_BRA | OP_SBRA | OP_CBRA | OP_SCBRA | OP_BRAPOS | OP_SBRAPOS | OP_CBRAPOS
                    | OP_SCBRAPOS | OP_ONCE | OP_SCRIPT_RUN => {
                        return call(code, tcode, yield_, false);
                    }

                    // The end of a branch without a code unit that a match
                    // must start with.
                    OP_ALT => {
                        yield_ = Found::Continue;
                        try_next = false;
                    }
                    OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS => {
                        return Step::Return(Found::Continue);
                    }

                    OP_CALLOUT => tcode += U::OP_LENGTHS[usize::from(OP_CALLOUT)],
                    OP_CALLOUT_STR => tcode += self.link(tcode + 1 + 2 * U::LINK_SIZE),

                    // Lookbehinds, negative lookaheads and scans of
                    // substrings are skipped.
                    OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_ASSERTBACK_NA
                    | OP_ASSERT_SCS => tcode = self.after_group(tcode),

                    // A group that may be skipped adds its bits and the scan
                    // goes on after it.
                    OP_BRAZERO | OP_BRAMINZERO | OP_BRAPOSZERO => {
                        return call(code, tcode + 1, yield_, true);
                    }
                    OP_SKIPZERO => tcode = self.after_group(tcode + 1),

                    // A single character that may be absent sets its bit and
                    // the scan goes on.
                    OP_STAR | OP_MINSTAR | OP_POSSTAR | OP_QUERY | OP_MINQUERY | OP_POSQUERY => {
                        tcode = self.set_table_bit(tcode + 1, false);
                    }
                    OP_STARI | OP_MINSTARI | OP_POSSTARI | OP_QUERYI | OP_MINQUERYI
                    | OP_POSQUERYI => tcode = self.set_table_bit(tcode + 1, true),
                    OP_UPTO | OP_MINUPTO | OP_POSUPTO => {
                        tcode = self.set_table_bit(tcode + 1 + U::IMM2_SIZE, false);
                    }
                    OP_UPTOI | OP_MINUPTOI | OP_POSUPTOI => {
                        tcode = self.set_table_bit(tcode + 1 + U::IMM2_SIZE, true);
                    }

                    // A character that must be there sets its bit and ends
                    // the branch.
                    OP_EXACT | OP_CHAR | OP_PLUS | OP_MINPLUS | OP_POSPLUS => {
                        let at = if op == OP_EXACT {
                            tcode + U::IMM2_SIZE
                        } else {
                            tcode
                        };
                        self.set_table_bit(at + 1, false);
                        try_next = false;
                    }
                    OP_EXACTI | OP_CHARI | OP_PLUSI | OP_MINPLUSI | OP_POSPLUSI => {
                        let at = if op == OP_EXACTI {
                            tcode + U::IMM2_SIZE
                        } else {
                            tcode
                        };
                        self.set_table_bit(at + 1, true);
                        try_next = false;
                    }

                    OP_HSPACE | OP_ANYNL | OP_VSPACE | OP_NOT_DIGIT | OP_DIGIT
                    | OP_NOT_WHITESPACE | OP_WHITESPACE | OP_NOT_WORDCHAR | OP_WORDCHAR => {
                        self.set_char_type_bits(op, table_limit);
                        try_next = false;
                    }

                    // A repeat of a type that must be there once moves to the
                    // type itself.
                    OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEPOSPLUS => tcode += 1,
                    OP_TYPEEXACT => tcode += 1 + U::IMM2_SIZE,

                    // A repeat of a type that may be absent sets the bits of
                    // the type and the scan goes on.
                    OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEPOSUPTO | OP_TYPESTAR
                    | OP_TYPEMINSTAR | OP_TYPEPOSSTAR | OP_TYPEQUERY | OP_TYPEMINQUERY
                    | OP_TYPEPOSQUERY => {
                        if matches!(op, OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEPOSUPTO) {
                            tcode += U::IMM2_SIZE;
                        }
                        if !self.set_char_type_bits(self.op(tcode + 1), table_limit) {
                            return Step::Return(Found::Fail);
                        }
                        tcode += 2;
                    }

                    OP_XCLASS | OP_NCLASS | OP_CLASS => {
                        let mut classmap = None;
                        if op == OP_XCLASS {
                            let flags = self.op(tcode + 1 + U::LINK_SIZE);
                            if flags & XCL_HASPROP != 0 || flags & (XCL_MAP | XCL_NOT) == XCL_NOT {
                                return Step::Return(Found::Fail);
                            }
                            if flags & XCL_MAP != 0 {
                                classmap = Some(tcode + 1 + U::LINK_SIZE + 1);
                            }
                            // In UTF-8 the list sets the bits of the first
                            // bytes of its characters.
                            if U::WIDTH == 8 && self.utf && flags & XCL_NOT == 0 {
                                let list = tcode
                                    + 1
                                    + U::LINK_SIZE
                                    + 1
                                    + if classmap.is_some() { 32 } else { 0 };
                                tcode += self.link(tcode + 1);
                                let known = if self.op(list) >= XCL_LIST {
                                    self.add_char_lists(list)
                                } else {
                                    self.add_xclass_list(list)
                                };
                                if !known {
                                    return Step::Return(Found::Unknown);
                                }
                                if let Some(map) = classmap {
                                    self.add_class_map(map);
                                }
                                if !self.class_repeat(&mut tcode) {
                                    try_next = false;
                                }
                                continue;
                            }
                        }
                        // A negated class in UTF-8 mode can start with the
                        // first byte of any character above 255. In 16 and
                        // 32 bits the bit of 255 stands for those code units.
                        if op != OP_CLASS {
                            if U::WIDTH != 8 {
                                self.set_bit(0xff);
                            } else if self.utf {
                                self.map[24] |= 0xf0;
                                self.map[25..32].fill(0xff);
                            }
                        }
                        if op == OP_XCLASS {
                            tcode += self.link(tcode + 1);
                        } else {
                            tcode += 1;
                            classmap = Some(tcode);
                            tcode += U::CLASS_MAP_SIZE;
                        }
                        if let Some(map) = classmap {
                            self.add_class_map(map);
                        }
                        if !self.class_repeat(&mut tcode) {
                            try_next = false;
                        }
                    }

                    _ => return Step::Return(Found::Unknown),
                }
            }

            code += self.link(code + 1);
            if self.op(code) != OP_ALT {
                return Step::Return(yield_);
            }
            tcode = self.branch_start(code);
            try_next = true;
        }
    }

    /// Skips the assertions, word boundaries and callouts after a
    /// lookahead.
    fn next_significant(&self, mut ncode: usize) -> usize {
        loop {
            match self.op(ncode) {
                OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_ASSERT_NA
                | OP_ASSERTBACK_NA | OP_ASSERT_SCS => ncode = self.after_group(ncode),
                OP_WORD_BOUNDARY
                | OP_NOT_WORD_BOUNDARY
                | OP_UCP_WORD_BOUNDARY
                | OP_NOT_UCP_WORD_BOUNDARY => ncode += 1,
                OP_CALLOUT => ncode += U::OP_LENGTHS[usize::from(OP_CALLOUT)],
                OP_CALLOUT_STR => ncode += self.link(ncode + 1 + 2 * U::LINK_SIZE),
                _ => return ncode,
            }
        }
    }

    /// Moves past the repeat after a class. Gives true when the class may
    /// be absent, so that the scan goes on.
    fn class_repeat(&self, tcode: &mut usize) -> bool {
        match self.op(*tcode) {
            OP_CRSTAR | OP_CRMINSTAR | OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSSTAR
            | OP_CRPOSQUERY => {
                *tcode += 1;
                true
            }
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = reader::imm2(self.code, *tcode + 1);
                if min == 0 {
                    *tcode += 1 + 2 * U::IMM2_SIZE;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}
