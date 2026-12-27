//! The memory of the first pass over a pattern. After the arrays on the
//! stack of `pcre2_compile()` in pcre2_compile.c and the requests to the
//! memory of the caller that replace them for a large pattern.

use super::cgroup::NamedGroup;
use super::meta::META_END;
use crate::code_unit::CodeUnit;
use crate::consts::{PCRE2_AUTO_CALLOUT, PCRE2_EXTRA_MATCH_LINE, PCRE2_EXTRA_MATCH_WORD};
use crate::levels::NoMemory;
use crate::memory::{Block, Memory};
use std::ops::{Index, IndexMut};

/// The count of elements of the parsed pattern on the stack,
/// `PARSED_PATTERN_DEFAULT_SIZE`.
pub(crate) const PARSED_PATTERN_DEFAULT_SIZE: usize = 1024;
/// The count of elements of the array on the stack for the parsed pattern
/// of a short pattern. The original has the one array for all.
pub(crate) const SHORT_PARSED_PATTERN_SIZE: usize = 128;
/// The count of groups with names on the stack, `NAMED_GROUP_LIST_SIZE`.
pub(crate) const NAMED_GROUP_LIST_SIZE: usize = 20;
/// The count of values on the stack for the lengths of the groups, two for
/// each group, `GROUPINFO_DEFAULT_SIZE`.
pub(crate) const GROUPINFO_DEFAULT_SIZE: usize = 256;

// The requests for the list of names have the sizes of the original, where
// `named_group` is a pointer and eight bytes.
const _: () = assert!(size_of::<NamedGroup>() == size_of::<usize>() + 8);

/// The count of elements that the parsed pattern gets room for,
/// `parsed_size_needed` of `pcre2_compile()` with `max_parsed_pattern()`.
/// `pattern` starts after the items at the start of the pattern. Gives
/// nothing for a count that no memory has room for.
pub(crate) fn parsed_size_needed<U: CodeUnit>(
    pattern: &[U],
    utf: bool,
    options: u32,
    extra_options: u32,
) -> Option<usize> {
    let length = pattern.len();
    // Most items take no more elements than code units. In 32 bits
    // without UTF a character from `META_END` on takes two elements.
    let big32count = if U::WIDTH == 32 && !utf {
        let big = |unit: &&U| unit.to_u32() >= META_END;
        pattern.iter().filter(big).count()
    } else {
        0
    };
    let mut needed = length.checked_add(big32count)?;
    // A callout of four elements for each character and one at the end.
    if options & PCRE2_AUTO_CALLOUT != 0 {
        needed = needed.checked_add(length.checked_mul(4)?)?.checked_add(4)?;
    }
    // Two elements at each end for the matching of words and lines.
    if extra_options & (PCRE2_EXTRA_MATCH_WORD | PCRE2_EXTRA_MATCH_LINE) != 0 {
        needed = needed.checked_add(4)?;
    }
    // The element that ends the parsed pattern.
    needed.checked_add(1)
}

/// The parsed pattern while the first pass writes it, in the array on the
/// stack of `pcre2_compile()` or in a block of the caller.
///
/// The original writes without a check and tests at the start of each item
/// that the end of its room is not reached. Here the length goes on past
/// the room as the pointer of the original does, and an element without
/// room is dropped, so the same test ends the pass.
pub(crate) struct Parsed<'a> {
    room: &'a mut [u32],
    /// The count of elements that were written, with the ones without
    /// room.
    len: usize,
    /// The count of elements that the pattern was reckoned to need,
    /// `parsed_pattern_end` of the original.
    limit: usize,
    /// Stands for an element without room.
    spare: u32,
}

impl<'a> Parsed<'a> {
    /// A parsed pattern in the room for it, `stack_parsed_pattern` of the
    /// original or a block of the caller for a pattern that needs more.
    /// `limit` is the count of elements that the pattern was reckoned to
    /// need.
    pub(crate) fn new(room: &'a mut [u32], limit: usize) -> Self {
        Parsed {
            room,
            len: 0,
            limit,
            spare: 0,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The test of the original for a parsed pattern that reached the end
    /// of its room.
    #[inline]
    pub(crate) fn is_full(&self) -> bool {
        self.len >= self.limit
    }

    #[inline]
    pub(crate) fn push(&mut self, value: u32) {
        if let Some(element) = self.room.get_mut(self.len) {
            *element = value;
        }
        self.len += 1;
    }

    #[inline]
    pub(crate) fn extend<const N: usize>(&mut self, values: [u32; N]) {
        for value in values {
            self.push(value);
        }
    }

    /// The element at an index below the length.
    pub(crate) fn get(&self, index: usize) -> Option<&u32> {
        if index < self.len {
            self.room.get(index)
        } else {
            None
        }
    }

    pub(crate) fn last_mut(&mut self) -> Option<&mut u32> {
        let last = self.len.checked_sub(1)?;
        Some(&mut self[last])
    }

    /// Takes the last element off.
    pub(crate) fn pop(&mut self) {
        self.len = self.len.saturating_sub(1);
    }

    /// Takes the elements from an index on off.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    /// Puts an element at an index and moves the ones from there on up.
    pub(crate) fn insert(&mut self, index: usize, value: u32) {
        let end = (self.len + 1).min(self.room.len());
        if let Some(moved) = self.room.get_mut(index..end) {
            moved.rotate_right(1);
            if let Some(first) = moved.first_mut() {
                *first = value;
            }
        }
        self.len += 1;
    }

    /// The elements that were written. Nothing when one had no room.
    pub(crate) fn into_written(self) -> Option<&'a mut [u32]> {
        self.room.get_mut(..self.len)
    }

    /// The elements that were written and had room.
    #[cfg(test)]
    pub(crate) fn written(&self) -> &[u32] {
        &self.room[..self.len.min(self.room.len())]
    }
}

impl Index<usize> for Parsed<'_> {
    type Output = u32;

    #[inline]
    fn index(&self, index: usize) -> &u32 {
        self.room.get(index).unwrap_or(&self.spare)
    }
}

impl IndexMut<usize> for Parsed<'_> {
    #[inline]
    fn index_mut(&mut self, index: usize) -> &mut u32 {
        match self.room.get_mut(index) {
            Some(element) => element,
            None => &mut self.spare,
        }
    }
}

/// The list of the groups with names while the first pass makes it. It
/// starts in the array on the stack of `pcre2_compile()`. A list that
/// outgrows its room moves to a block of the caller with twice the room,
/// and the block before goes back, pcre2_compile.c, "Increase the list
/// size if necessary".
pub(crate) struct NameList<'a, M: Memory> {
    first: &'a mut [NamedGroup; NAMED_GROUP_LIST_SIZE],
    /// The block of the list when it has outgrown the array. The call of
    /// `pcre2_compile()` owns it and gives it back when it ends.
    block: &'a mut Option<M::Block<NamedGroup>>,
    len: usize,
    /// The count of groups that the list has room for,
    /// `named_group_list_size` of the original.
    size: usize,
    memory: &'a M,
}

impl<'a, M: Memory> NameList<'a, M> {
    pub(crate) fn new(
        first: &'a mut [NamedGroup; NAMED_GROUP_LIST_SIZE],
        block: &'a mut Option<M::Block<NamedGroup>>,
        memory: &'a M,
    ) -> Self {
        NameList {
            first,
            block,
            len: 0,
            size: NAMED_GROUP_LIST_SIZE,
            memory,
        }
    }

    pub(crate) fn memory(&self) -> &'a M {
        self.memory
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn groups(&self) -> &[NamedGroup] {
        let all = match &*self.block {
            Some(block) => block.ready(),
            None => &self.first[..],
        };
        all.get(..self.len).unwrap_or(&[])
    }

    pub(crate) fn groups_mut(&mut self) -> &mut [NamedGroup] {
        let all = match &mut *self.block {
            Some(block) => block.ready_mut(),
            None => &mut self.first[..],
        };
        all.get_mut(..self.len).unwrap_or(&mut [])
    }

    /// Adds a group at the end of the list.
    pub(crate) fn push(&mut self, group: NamedGroup) -> Result<(), NoMemory> {
        if self.len >= self.size {
            let size = self.size.checked_mul(2).ok_or(NoMemory)?;
            let bytes = size.checked_mul(size_of::<NamedGroup>()).ok_or(NoMemory)?;
            let mut block = self.memory.block::<NamedGroup>(bytes).ok_or(NoMemory)?;
            let copied = block.extend(self.len).get_mut(..self.len).ok_or(NoMemory)?;
            copied.copy_from_slice(self.groups());
            // The block before goes back after the new one came.
            *self.block = Some(block);
            self.size = size;
        }
        let place = match &mut *self.block {
            Some(block) => block.extend(self.len + 1).get_mut(self.len),
            None => self.first.get_mut(self.len),
        };
        *place.ok_or(NoMemory)? = group;
        self.len += 1;
        Ok(())
    }

    /// The list when the pass is over.
    pub(crate) fn into_groups(self) -> &'a [NamedGroup] {
        let all = match self.block {
            Some(block) => block.ready(),
            None => &self.first[..],
        };
        all.get(..self.len).unwrap_or(&[])
    }
}

/// The memory of `pcre2_compile()` that the first pass writes to.
pub(crate) struct ParseMemory<'a, M: Memory> {
    pub parsed: Parsed<'a>,
    pub names: NameList<'a, M>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::tests::Recorder;
    use crate::memory::Heap;

    fn group(number: u32) -> NamedGroup {
        NamedGroup {
            name: number as usize * 3,
            number,
            length: 2,
            hash_dup: 7,
        }
    }

    #[test]
    fn the_room_for_a_parsed_pattern_follows_the_original() {
        let needed =
            |pattern: &[u8], options, extra| parsed_size_needed(pattern, false, options, extra);
        assert_eq!(needed(b"", 0, 0), Some(1));
        assert_eq!(needed(b"abc", 0, 0), Some(4));
        assert_eq!(needed(b"abc", PCRE2_AUTO_CALLOUT, 0), Some(3 + 12 + 4 + 1));
        assert_eq!(needed(b"abc", 0, PCRE2_EXTRA_MATCH_LINE), Some(8));
        assert_eq!(needed(b"abc", 0, PCRE2_EXTRA_MATCH_WORD), Some(8));
        // Only in 32 bits without UTF a code unit can take two elements.
        let wide = [0x61, META_END, 0xffff_ffff];
        assert_eq!(parsed_size_needed(&wide, false, 0, 0), Some(6));
        assert_eq!(parsed_size_needed(&wide, true, 0, 0), Some(4));
    }

    #[test]
    fn elements_without_room_are_dropped_and_counted() {
        let mut room = [0; 4];
        let mut parsed = Parsed::new(&mut room, 3);
        parsed.extend([1, 2]);
        assert!(!parsed.is_full());
        parsed.push(3);
        assert!(parsed.is_full());
        parsed.extend([4, 5, 6]);
        assert_eq!(parsed.len(), 6);
        assert_eq!(
            (parsed[3], parsed[5], parsed.get(3), parsed.get(4)),
            (4, 0, Some(&4), None)
        );
        // A write without room changes nothing.
        parsed[5] = 9;
        *parsed.last_mut().expect("an element") = 8;
        parsed.insert(1, 7);
        assert_eq!(parsed.len(), 7);
        assert!(parsed.into_written().is_none());
        assert_eq!(room, [1, 7, 2, 3]);
    }

    #[test]
    fn a_parsed_pattern_gives_what_was_written() {
        let mut room = [0; 8];
        let mut parsed = Parsed::new(&mut room, 8);
        parsed.extend([1, 2, 3, 4, 5]);
        parsed.pop();
        parsed.insert(0, 9);
        parsed.insert(5, 6);
        parsed[2] |= 0x10;
        assert_eq!(
            parsed.into_written().map(|w| w.to_vec()),
            Some(vec![9, 1, 0x12, 3, 4, 6])
        );
        let mut parsed = Parsed::new(&mut room, 8);
        parsed.extend([1, 2, 3]);
        parsed.truncate(1);
        parsed.truncate(5);
        parsed.pop();
        parsed.pop();
        assert!(parsed.last_mut().is_none());
        assert_eq!(parsed.into_written().map(|w| w.len()), Some(0));
    }

    #[test]
    #[cfg_attr(
        not(target_pointer_width = "64"),
        ignore = "sizes of the 64-bit original"
    )]
    fn a_list_of_names_moves_to_blocks_that_double() {
        let memory = Recorder::default();
        let mut first = [NamedGroup::default(); NAMED_GROUP_LIST_SIZE];
        let mut block = None;
        let mut names = NameList::new(&mut first, &mut block, &memory);
        for number in 0..20 {
            names.push(group(number)).expect("room");
        }
        assert_eq!(memory.take(), "");
        for number in 20..81 {
            names.push(group(number)).expect("room");
        }
        names.groups_mut()[80].length = 5;
        assert_eq!(names.len(), 81);
        assert_eq!(names.groups()[40], group(40));
        let groups = names.into_groups();
        assert_eq!(groups.len(), 81);
        assert!((0..80).all(|number| groups[number] == group(number as u32)));
        assert_eq!(groups[80].length, 5);
        drop(block);
        assert_eq!(memory.take(), "+640 +1280 -640 +2560 -1280 -2560");
    }

    #[test]
    #[cfg_attr(
        not(target_pointer_width = "64"),
        ignore = "sizes of the 64-bit original"
    )]
    fn a_list_of_names_without_memory_keeps_what_it_has() {
        let memory = Recorder {
            budget: Some(1),
            ..Recorder::default()
        };
        let mut first = [NamedGroup::default(); NAMED_GROUP_LIST_SIZE];
        let mut block = None;
        let mut names = NameList::new(&mut first, &mut block, &memory);
        let pushed = (0..50).take_while(|&number| names.push(group(number)).is_ok());
        assert_eq!(pushed.count(), 40);
        assert_eq!(names.push(group(50)), Err(NoMemory));
        assert_eq!(names.into_groups().len(), 40);
        assert_eq!(memory.take(), "+640 +1280! +1280!");
        // A list in the array asks for nothing.
        let mut block = None;
        let mut names = NameList::new(&mut first, &mut block, &Heap);
        names.push(group(1)).expect("room");
        assert_eq!(names.into_groups(), [group(1)]);
    }
}
