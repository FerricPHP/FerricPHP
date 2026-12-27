//! The plan of a replacement. A global substitution scans its replacement
//! for each match, `pcre2_substitute()`. For a replacement of
//! plain text and references to groups by number the scan finds the same
//! items each time, so the first scan is kept as a short list of them and
//! the later matches run the list.
//!
//! A plan gives what the scan gives, with the same output, errors and
//! offsets, as its items run in the order of the replacement through the
//! code of the scan. It reports no error of its own. A replacement that
//! could fail in the scan itself, or that the list has no room for, gets
//! no plan and is scanned as before.

use super::{Failure, Substitution};
use crate::code_unit::CodeUnit;
use crate::compile::byte_view::ByteView;
use crate::consts::*;
use crate::match_data::Results;

/// The most items of a plan. A longer replacement is scanned each time.
const MAX_ITEMS: usize = 8;

/// Whether a substitution runs a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Planning {
    /// The replacement is scanned for each match.
    Off,
    /// A plan is made when a second match comes.
    Wanted,
    /// The plan is there and each match runs it.
    Ready,
}

impl Planning {
    /// The state at the start of a substitution with these options. Only
    /// a global one has a use for a plan. An extended replacement has
    /// escapes, forced cases and nested texts, and a literal one is a
    /// single copy. `sound` says that no code unit of a character can be
    /// taken for another character, which is so without UTF and for a
    /// replacement that was checked.
    pub(super) fn of(suboptions: u32, sound: bool) -> Planning {
        let relevant =
            PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED | PCRE2_SUBSTITUTE_LITERAL;
        if sound && suboptions & relevant == PCRE2_SUBSTITUTE_GLOBAL {
            Planning::Wanted
        } else {
            Planning::Off
        }
    }
}

/// One item of a replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    /// The code units of the replacement from a start to an end, which
    /// stand for themselves.
    Text { start: usize, end: usize },
    /// The string of a group, with the position after the reference, which
    /// an error of the group passes back.
    Group { number: u32, after: usize },
}

/// The items of a replacement in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    items: [Item; MAX_ITEMS],
    count: usize,
}

impl Plan {
    /// A plan without items, which an empty replacement has.
    pub(super) const EMPTY: Plan = Plan {
        items: [Item::Text { start: 0, end: 0 }; MAX_ITEMS],
        count: 0,
    };

    /// The plan of a replacement, or nothing for one that needs the scan.
    /// The replacement has no extended syntax and is not literal, and in
    /// UTF mode it is valid, so that no character has a code unit of
    /// another one within it. `top_bracket` is the highest group of the
    /// pattern.
    ///
    /// The items are literal text, `$$`, `$n`, `${n}` and `$&`, read as
    /// the scan reads them, `pcre2_substitute()`. Everything else
    /// after a dollar sign, and a number above the highest group, which
    /// the scan treats by the options, gives no plan.
    pub(super) fn of<U: CodeUnit>(replacement: ByteView<'_, U>, top_bracket: u32) -> Option<Plan> {
        let mut plan = Plan::EMPTY;
        let end = replacement.len();
        let mut text = 0;
        let mut ptr = 0;
        while ptr < end {
            if replacement[ptr] != b'$' {
                ptr += 1;
                continue;
            }
            plan.push_text(text, ptr)?;
            let next = *replacement.get(ptr + 1)?;
            ptr += 2;
            match next {
                // The second sign is a literal one, with which the next
                // text starts.
                b'$' => {
                    text = ptr - 1;
                    continue;
                }
                b'&' => plan.push(Item::Group {
                    number: 0,
                    after: ptr,
                })?,
                _ => {
                    let braced = next == b'{';
                    if !braced {
                        ptr -= 1;
                    }
                    let number = read_number(replacement, &mut ptr, top_bracket)?;
                    if braced {
                        if replacement.get(ptr) != Some(&b'}') {
                            return None;
                        }
                        ptr += 1;
                    }
                    plan.push(Item::Group { number, after: ptr })?;
                }
            }
            text = ptr;
        }
        plan.push_text(text, end)?;
        Some(plan)
    }

    fn push(&mut self, item: Item) -> Option<()> {
        *self.items.get_mut(self.count)? = item;
        self.count += 1;
        Some(())
    }

    fn push_text(&mut self, start: usize, end: usize) -> Option<()> {
        if start < end {
            self.push(Item::Text { start, end })?;
        }
        Some(())
    }
}

/// Reads the number of a group at a position, which moves after it. The
/// scan stops at a number above the highest group with an error or, by
/// `PCRE2_SUBSTITUTE_UNKNOWN_UNSET`, skips the digits that follow, and a
/// name stands where no digit does. All of these give nothing here. A
/// number cannot overflow, as it is at most the highest group before each
/// digit.
fn read_number<U: CodeUnit>(
    replacement: ByteView<'_, U>,
    ptr: &mut usize,
    top_bracket: u32,
) -> Option<u32> {
    let start = *ptr;
    let mut number = 0;
    while let Some(digit) = replacement.get(*ptr).filter(|c| c.is_ascii_digit()) {
        number = number * 10 + u32::from(digit - b'0');
        if number > top_bracket {
            return None;
        }
        *ptr += 1;
    }
    (*ptr > start).then_some(number)
}

impl<U: CodeUnit> Substitution<'_, U> {
    /// Makes the plan of the replacement, if it can have one. This is done
    /// once, after a scan of the whole replacement that gave no error.
    #[cold]
    pub(super) fn make_plan(&mut self) {
        self.planning = Planning::Off;
        #[cfg(test)]
        if SCAN_ALWAYS.get() {
            return;
        }
        let top_bracket = u32::from(self.code.top_bracket);
        if let Some(plan) = Plan::of(self.rview, top_bracket) {
            self.plan = plan;
            self.planning = Planning::Ready;
        }
    }

    /// Appends the replacement for the match in the match data by the
    /// plan, as `expand()` does by a scan. No case is forced without the
    /// extended syntax, so a text is copied as it is.
    pub(super) fn replay<D: Results<U> + ?Sized>(&mut self, match_data: &D) -> Result<(), Failure> {
        #[cfg(test)]
        REPLAYS.set(REPLAYS.get() + 1);
        let replacement = self.replacement;
        for index in 0..self.plan.count.min(MAX_ITEMS) {
            match self.plan.items[index] {
                Item::Text { start, end } => {
                    let Some(text) = replacement.get(start..end) else {
                        continue;
                    };
                    if self.out.has_room(text.len()) {
                        self.out.copy(text)?;
                    } else {
                        // The scan fills the buffer character by character
                        // and then counts the rest or fails, so the same
                        // is done at the end of the room.
                        let mut ptr = start;
                        while ptr < end {
                            ptr = self.load_literal(ptr, replacement.len())?;
                        }
                    }
                }
                Item::Group { number, after } => {
                    self.number_substitute(match_data, number, None, after)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::missing_const_for_thread_local)]
mod switches {
    use std::cell::Cell;

    thread_local! {
        /// Set by a test to scan each replacement, for the comparison of
        /// the scan with the plan.
        pub(in super::super) static SCAN_ALWAYS: Cell<bool> = const { Cell::new(false) };
        /// The number of replacements that a plan made.
        pub(in super::super) static REPLAYS: Cell<usize> = const { Cell::new(0) };
    }
}
#[cfg(test)]
pub(super) use switches::{REPLAYS, SCAN_ALWAYS};

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(replacement: &[u8], top_bracket: u32) -> Option<Vec<Item>> {
        let plan = Plan::of(ByteView::new(replacement), top_bracket)?;
        Some(plan.items[..plan.count].to_vec())
    }

    fn text(start: usize, end: usize) -> Item {
        Item::Text { start, end }
    }

    fn group(number: u32, after: usize) -> Item {
        Item::Group { number, after }
    }

    #[test]
    fn a_plan_has_the_items_of_the_scan() {
        assert_eq!(plan(b"", 0), Some(vec![]));
        assert_eq!(plan(b"cat", 0), Some(vec![text(0, 3)]));
        assert_eq!(plan(b"$2$1", 2), Some(vec![group(2, 2), group(1, 4)]));
        assert_eq!(
            plan(b"<$1|${12}>$&", 12),
            Some(vec![
                text(0, 1),
                group(1, 3),
                text(3, 4),
                group(12, 9),
                text(9, 10),
                group(0, 12)
            ])
        );
        // The second dollar sign of a pair goes with the text after it.
        assert_eq!(
            plan(b"a$$b$$", 0),
            Some(vec![text(0, 1), text(2, 4), text(5, 6)])
        );
        assert_eq!(plan(b"$007x", 7), Some(vec![group(7, 4), text(4, 5)]));
        assert_eq!(plan(b"$0", 0), Some(vec![group(0, 2)]));
    }

    #[test]
    fn a_replacement_that_needs_the_scan_has_no_plan() {
        for replacement in [
            &b"$"[..],
            b"a$",
            b"${",
            b"${1",
            b"${1x}",
            b"${}",
            b"$x",
            b"${x}",
            b"$<x>",
            b"$+",
            b"$`",
            b"$'",
            b"$_",
            b"$*MARK",
            b"${*MARK}",
            b"${1:+a:b}",
            // A group above the highest one.
            b"$3",
            b"$12",
            b"${3}",
            b"$99999999999999999999",
        ] {
            assert_eq!(plan(replacement, 2), None, "{replacement:?}");
        }
        // Eight items fit, a ninth does not.
        assert_eq!(
            plan(b"$1$1$1$1$1$1$1$1", 1).map(|items| items.len()),
            Some(8)
        );
        assert_eq!(plan(b"$1$1$1$1$1$1$1$1.", 1), None);
        assert_eq!(plan(b".$1.$1.$1.$1.", 1), None);
    }
}
