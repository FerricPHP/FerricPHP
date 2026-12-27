//! The groups with names and the lists of groups after a call. After
//! pcre2_compile_cgroup.c and the definitions in pcre2_compile.h and
//! pcre2_intmodedep.h.

use super::errors::{ERR15, ERR20, ERR21, ERR53};
use super::generate::{Branch, Generator};
use super::meta::{
    meta_code, meta_data, META_CAPTURE_NAME, META_CAPTURE_NUMBER, META_OFFSET, SIZEOFFSET,
};
use super::CompileBlock;
use crate::code_unit::CodeUnit;
use crate::memory::{Block, Chain, Memory};
use crate::name_table::NameTable;
use crate::opcodes::OP_CREF;

/// The size in bytes of `recurse_arguments` of the original, which the
/// numbers of the groups of a list after a call follow in its block.
const RECURSE_ARGUMENTS_SIZE: usize = 24;

/// The number of a group of a list after a call in the values of its
/// block. The first value is the count of the numbers, and each value after
/// it has two of them.
fn capture(values: &[u32], index: usize) -> u16 {
    let pair = values.get(1 + index / 2).copied().unwrap_or(0);
    (pair >> (16 * (index % 2))) as u16
}

/// Sets the number of a group in the values of a block.
fn set_capture(values: &mut [u32], index: usize, number: u16) {
    if let Some(pair) = values.get_mut(1 + index / 2) {
        let shift = 16 * (index % 2);
        *pair = (*pair & !(0xffff << shift)) | (u32::from(number) << shift);
    }
}

/// Moves a number down a heap of the first `size` numbers until the ones
/// below it are no greater. `do_heapify_u16()` of the original.
fn heapify_captures(values: &mut [u32], size: usize, mut i: usize) {
    loop {
        let mut max = i;
        let left = 2 * i + 1;
        let right = left + 1;
        if left < size && capture(values, left) > capture(values, max) {
            max = left;
        }
        if right < size && capture(values, right) > capture(values, max) {
            max = right;
        }
        if i == max {
            return;
        }
        let moved = capture(values, i);
        set_capture(values, i, capture(values, max));
        set_capture(values, max, moved);
        i = max;
    }
}

/// Puts the first `size` numbers of a block in ascending order and leaves
/// each of them once. Gives their count then. The end of
/// `_pcre2_compile_parse_recurse_args()` of the original, a heap sort in
/// place.
fn sort_captures(values: &mut [u32], size: usize) -> usize {
    if size < 2 {
        return size;
    }
    for i in (0..size / 2).rev() {
        heapify_captures(values, size, i);
    }
    for i in (1..size).rev() {
        let first = capture(values, 0);
        set_capture(values, 0, capture(values, i));
        set_capture(values, i, first);
        heapify_captures(values, i, 0);
    }

    let mut last = capture(values, 0);
    let mut count = 1;
    for current in 1..size {
        let number = capture(values, current);
        if number != last {
            last = number;
            set_capture(values, count, number);
            count += 1;
        }
    }
    count
}

/// The part of `NamedGroup::hash_dup` with the hash of the name.
pub(crate) const NAMED_GROUP_HASH_MASK: u16 = 0x7fff;
/// The bit of `NamedGroup::hash_dup` for a name that more than one group
/// has.
pub(crate) const NAMED_GROUP_IS_DUPNAME: u16 = 0x8000;

/// A group with a name, `named_group` of the original.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NamedGroup {
    /// The offset of the name in the pattern. A later entry for a name that
    /// is there already has the offset of the first entry.
    pub name: usize,
    /// The number of the group.
    pub number: u32,
    /// The length of the name. It is zero in a later entry for a name that
    /// is there already.
    pub length: u16,
    /// The hash of the name, and the bit for a name with duplicates.
    pub hash_dup: u16,
}

/// The hash of a name, which must not be empty. It is made of the first and
/// the last code unit and has 15 bits. `_pcre2_compile_get_hash_from_name()`
/// of the original.
pub(crate) fn get_hash_from_name<U: CodeUnit>(name: &[U]) -> u16 {
    let first = name.first().map_or(0, |unit| unit.to_u32());
    let last = name.last().map_or(0, |unit| unit.to_u32());
    ((first & 0x7f) | ((last & 0xff) << 7)) as u16
}

/// Finds a name in the list of groups with names. The entry is the first
/// one for the name. `_pcre2_compile_find_named_group()` of the original.
pub(crate) fn find_named_group<'g, U: CodeUnit>(
    pattern: &[U],
    groups: &'g [NamedGroup],
    name: &[U],
) -> Option<&'g NamedGroup> {
    if name.is_empty() {
        return None;
    }
    let hash = get_hash_from_name(name);
    groups.iter().find(|group| {
        usize::from(group.length) == name.len()
            && group.hash_dup & NAMED_GROUP_HASH_MASK == hash
            && pattern.get(group.name..group.name + name.len()) == Some(name)
    })
}

/// Finds the entries of a name with duplicates in the table of names and
/// notes their groups as back references. Returns the index of the first
/// entry and the count of entries. `_pcre2_compile_find_dupname_details()`
/// of the original.
pub(crate) fn find_dupname_details<U: CodeUnit>(
    cb: &mut CompileBlock<'_, U>,
    name_table: &[U],
    name: &[U],
) -> Option<(usize, usize)> {
    let table = NameTable::new(name_table, usize::from(cb.name_entry_size));
    let index = (0..table.len()).find(|&index| table.name(index) == name)?;
    let mut count = 0;
    for entry in index..table.len() {
        if table.name(entry) != name {
            break;
        }
        let number = table.number(entry);
        cb.backref_map |= if number < 32 { 1 << number } else { 1 };
        cb.top_backref = cb.top_backref.max(number);
        count += 1;
    }
    Some((index, count))
}

/// Adds a name to the table of names, which is kept in the order of the
/// names. `_pcre2_compile_add_name_to_table()` of the original.
///
/// `index` is the first entry of the name in the list of groups. The later
/// entries of a name with duplicates are added with it, so that they stand
/// in the order of the pattern. An entry of the table has the number of
/// the group in two code units and the name with zeros up to its size.
/// `tablecount` is the count of entries in the table so far. Returns the
/// new count.
pub(crate) fn add_name_to_table<U: CodeUnit>(
    pattern: &[U],
    groups: &[NamedGroup],
    index: usize,
    table: &mut [U],
    entry_size: usize,
    tablecount: usize,
) -> usize {
    let first = groups[index];
    let length = usize::from(first.length);
    let name = &pattern[first.name..first.name + length];
    let later = &groups[index + 1..];
    let duplicates = if first.hash_dup & NAMED_GROUP_IS_DUPNAME != 0 {
        later
            .iter()
            .filter(|group| group.name == first.name)
            .count()
    } else {
        0
    };

    // Find the place of the name and make room there. A name that is the
    // start of a longer one stands before it.
    let mut slot = 0;
    for i in 0..tablecount {
        let entry = &table[slot + U::IMM2_SIZE..slot + entry_size];
        let mut order = name.cmp(&entry[..length]);
        if order.is_eq() && entry[length] != U::default() {
            order = std::cmp::Ordering::Less;
        }
        if order.is_lt() {
            let moved = (tablecount - i) * entry_size;
            table.copy_within(slot..slot + moved, slot + entry_size * (duplicates + 1));
            break;
        }
        slot += entry_size;
    }

    let numbers = std::iter::once(first.number).chain(
        later
            .iter()
            .filter(|group| group.name == first.name)
            .take(duplicates)
            .map(|group| group.number),
    );
    for number in numbers {
        let entry = &mut table[slot..slot + entry_size];
        if U::IMM2_SIZE == 2 {
            entry[0] = U::from_u32(number >> 8);
            entry[1] = U::from_u32(number & 0xff);
        } else {
            entry[0] = U::from_u32(number);
        }
        entry[U::IMM2_SIZE..U::IMM2_SIZE + length].copy_from_slice(name);
        entry[U::IMM2_SIZE + length..].fill(U::default());
        slot += entry_size;
    }
    tablecount + duplicates + 1
}

impl<U: CodeUnit, M: Memory> Generator<'_, '_, U, M> {
    /// Checks the list of groups after a call or in a scan of a substring,
    /// which starts after the element at `pptr`, and counts its groups. A
    /// name of one group becomes its number in the parsed pattern, a name
    /// with duplicates becomes the index of its first group in the list of
    /// names. `offset` is the offset of the item in the pattern, from which
    /// the elements of the list count theirs.
    /// `_pcre2_compile_process_capture_list()` of the original.
    pub(super) fn process_capture_list(
        &mut self,
        mut pptr: usize,
        mut offset: usize,
    ) -> Result<usize, i32> {
        let mut size = 0usize;
        loop {
            pptr += 1;
            let item = self.at(pptr);
            let mut count = 1;
            match meta_code(item) {
                META_OFFSET => {
                    offset = self.offset_after(pptr);
                    pptr += SIZEOFFSET;
                    continue;
                }
                META_CAPTURE_NAME => {
                    offset = offset.wrapping_add(meta_data(item) as usize);
                    pptr += 1;
                    let length = self.at(pptr) as usize;
                    let pattern = self.cb.upattern;
                    let groups = self.cb.named_groups;
                    let index = pattern
                        .get(offset..offset.saturating_add(length))
                        .and_then(|name| find_named_group(pattern, groups, name))
                        .and_then(|found| groups.iter().position(|ng| std::ptr::eq(ng, found)));
                    let Some(index) = index else {
                        self.cb.erroroffset = offset;
                        return Err(ERR15);
                    };
                    let ng = groups[index];
                    if ng.hash_dup & NAMED_GROUP_IS_DUPNAME == 0 {
                        self.set_parsed(pptr - 1, META_CAPTURE_NUMBER);
                        self.set_parsed(pptr, ng.number);
                    } else {
                        // The later entries of a name have the offset of
                        // the first one.
                        count += groups[index + 1..]
                            .iter()
                            .filter(|later| later.name == ng.name)
                            .count();
                        self.set_parsed(pptr - 1, META_CAPTURE_NAME);
                        self.set_parsed(pptr, index as u32);
                    }
                }
                META_CAPTURE_NUMBER => {
                    offset = offset.wrapping_add(meta_data(item) as usize);
                    pptr += 1;
                    let number = self.at(pptr);
                    if number > self.cb.bracount {
                        self.cb.erroroffset = offset;
                        return Err(ERR15);
                    }
                    self.cb.top_backref = self.cb.top_backref.max(number);
                }
                _ => return Ok(size),
            }
            // A short list of a name with many groups can count more than
            // 32 bits have room for.
            let Some(sum) = size.checked_add(count) else {
                self.cb.erroroffset = 0;
                return Err(ERR20);
            };
            size = sum;
        }
    }

    /// Checks the list of groups at the start of a scan of a substring in
    /// the first run, which starts at `pptr`, and counts the length of its
    /// code. A group that is in the list already gets the number zero, so
    /// that the second run leaves it out, and so does a name with
    /// duplicates whose groups are all in the list already. Returns the
    /// index of the last element of the list.
    /// `_pcre2_compile_parse_scan_substr_args()` of the original.
    ///
    /// The groups of the list so far have a bit each in a block of the
    /// caller, which goes back when the list ends. Without memory for it
    /// the error is at the offset zero.
    pub(super) fn parse_scan_substr_args(
        &mut self,
        mut pptr: usize,
        lengthptr: &mut usize,
    ) -> Result<usize, i32> {
        self.process_capture_list(pptr - 1, 0)?;
        // The highest group in the list can be the highest group.
        let size = (self.cb.bracount as usize + 8) >> 3;
        let Some(mut block) = self.memory.block::<u8>(size) else {
            self.cb.erroroffset = 0;
            return Err(ERR21);
        };
        let captures = block.extend(size);
        // Notes a group and tells whether it was in the list already.
        let mut note = |number: usize| -> Result<bool, i32> {
            let bits = captures.get_mut(number >> 3).ok_or(ERR53)?;
            let bit = 1 << (number & 7);
            let found = *bits & bit != 0;
            *bits |= bit;
            Ok(found)
        };
        loop {
            match meta_code(self.at(pptr)) {
                META_OFFSET => pptr += 1 + SIZEOFFSET,
                META_CAPTURE_NAME => {
                    let index = self.at(pptr + 1) as usize;
                    pptr += 2;
                    let groups = self.cb.named_groups;
                    let ng = *groups.get(index).ok_or(ERR53)?;
                    let mut all_found = true;
                    for group in groups[index..].iter().filter(|later| later.name == ng.name) {
                        if !note(group.number as usize)? {
                            all_found = false;
                        }
                    }
                    if !all_found {
                        *lengthptr += 1 + 2 * U::IMM2_SIZE;
                        continue;
                    }
                    self.set_parsed(pptr - 2, META_CAPTURE_NUMBER);
                    self.set_parsed(pptr - 1, 0);
                }
                META_CAPTURE_NUMBER => {
                    let number = self.at(pptr + 1) as usize;
                    pptr += 2;
                    if note(number)? {
                        self.set_parsed(pptr - 1, 0);
                        continue;
                    }
                    *lengthptr += 1 + U::IMM2_SIZE;
                }
                _ => break,
            }
        }
        Ok(pptr - 1)
    }

    /// Works out the groups of the list after a call in the first run,
    /// which follows the element at `pptr_start`. Gives the count of the
    /// groups and the count of elements of the parsed pattern that the
    /// list takes. `_pcre2_compile_parse_recurse_args()` of the original.
    ///
    /// The numbers of the groups go into a block of the caller at the end
    /// of `data`, in ascending order and each once. The block has the size
    /// of the one of the original, which is `recurse_arguments` and two
    /// bytes for each group of the list as it stands in the pattern.
    /// Without memory for it the error is at the offset zero, and so is the
    /// one of a size that overflows.
    pub(super) fn parse_recurse_args(
        &mut self,
        pptr_start: usize,
        offset: usize,
        data: &mut M::Chain<u32>,
    ) -> Result<(usize, usize), i32> {
        let size = self.process_capture_list(pptr_start, offset)?;
        // The parser lets no list without a group through.
        if size == 0 {
            return Err(ERR53);
        }
        let bytes = size
            .checked_mul(size_of::<u16>())
            .and_then(|bytes| bytes.checked_add(RECURSE_ARGUMENTS_SIZE));
        if !bytes.is_some_and(|bytes| data.push(bytes)) {
            self.cb.erroroffset = 0;
            return Err(if bytes.is_some() { ERR21 } else { ERR20 });
        }
        let values = data.last();
        let mut filled = 0;
        let mut pptr = pptr_start;
        loop {
            pptr += 1;
            match meta_code(self.at(pptr)) {
                META_OFFSET => pptr += SIZEOFFSET,
                META_CAPTURE_NAME => {
                    pptr += 1;
                    let groups = self.cb.named_groups;
                    let index = self.at(pptr) as usize;
                    let ng = *groups.get(index).ok_or(ERR53)?;
                    let later = groups[index + 1..]
                        .iter()
                        .filter(|later| later.name == ng.name);
                    for group in std::iter::once(&ng).chain(later) {
                        set_capture(values, filled, group.number as u16);
                        filled += 1;
                    }
                }
                META_CAPTURE_NUMBER => {
                    pptr += 1;
                    set_capture(values, filled, self.at(pptr) as u16);
                    filled += 1;
                }
                _ => break,
            }
        }
        let count = sort_captures(values, filled.min(size));
        if let Some(first) = values.first_mut() {
            *first = count as u32;
        }
        Ok((count, pptr - pptr_start - 1))
    }

    /// Writes the list of groups after a call in the second run, a row of
    /// `OP_CREF`, from the block of the first run, which is the first one
    /// of `data` and goes back to the caller. Gives the count of the
    /// groups and the count of elements of the parsed pattern that the
    /// list takes. The second run of `HANDLE_NUMERICAL_RECURSION` in the
    /// original.
    pub(super) fn write_recurse_args(
        &mut self,
        b: &mut Branch,
        data: &mut M::Chain<u32>,
    ) -> Result<(usize, usize), i32> {
        if data.is_empty() {
            return Err(ERR53);
        }
        let values = data.get(0);
        let count = values.first().copied().unwrap_or(0) as usize;
        for index in 0..count {
            self.put(b.code, OP_CREF);
            self.put_imm2(b.code + 1, u32::from(capture(values, index)));
            b.code += 1 + U::IMM2_SIZE;
        }
        data.pop_first();

        // The original keeps the count of the elements in its block. Here
        // the block has no room for it, and the list is stepped over once
        // more.
        let mut pptr = b.pptr;
        loop {
            pptr += 1;
            match meta_code(self.at(pptr)) {
                META_OFFSET => pptr += SIZEOFFSET,
                META_CAPTURE_NAME | META_CAPTURE_NUMBER => pptr += 1,
                _ => break,
            }
        }
        Ok((count, pptr - b.pptr - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table of names of a pattern, as the numbers and names of its
    /// entries.
    fn table(pattern: &[u8], options: u32) -> Vec<(u32, String)> {
        use super::super::test_support::{block, parse_regex, LF};

        let mut cb = block(pattern, LF);
        parse_regex(0, options, 0, &mut cb).unwrap();
        let entry_size = usize::from(cb.name_entry_size);
        let mut table = vec![0xff; cb.named_groups.len() * entry_size];
        let mut count = 0;
        for index in 0..cb.named_groups.len() {
            if cb.named_groups[index].length > 0 {
                count = add_name_to_table(
                    pattern,
                    cb.named_groups,
                    index,
                    &mut table,
                    entry_size,
                    count,
                );
            }
        }
        assert_eq!(count, cb.named_groups.len());
        table
            .chunks(entry_size)
            .map(|entry| {
                let number = (u32::from(entry[0]) << 8) | u32::from(entry[1]);
                let name: Vec<u8> = entry[2..].iter().copied().take_while(|&c| c != 0).collect();
                // The rest of an entry is filled with zeros.
                assert!(entry[2 + name.len()..].iter().all(|&c| c == 0));
                (number, String::from_utf8(name).unwrap())
            })
            .collect()
    }

    fn entries(list: &[(u32, &str)]) -> Vec<(u32, String)> {
        list.iter()
            .map(|&(number, name)| (number, name.to_string()))
            .collect()
    }

    #[test]
    fn table_of_names_is_in_the_order_of_the_names() {
        assert_eq!(
            table(b"(?<b>)(?<a>)(?<ab>)(?<B>)", 0),
            entries(&[(4, "B"), (2, "a"), (3, "ab"), (1, "b")])
        );
        // A name stands before a longer one that starts with it.
        assert_eq!(
            table(b"(?<abc>)(?<ab>)(?<a>)", 0),
            entries(&[(3, "a"), (2, "ab"), (1, "abc")])
        );
        assert_eq!(table(b"(?<long_name>)(x)", 0), entries(&[(1, "long_name")]));
    }

    #[test]
    fn duplicates_of_a_name_stand_together_in_the_order_of_the_pattern() {
        use crate::consts::PCRE2_DUPNAMES;
        assert_eq!(
            table(b"(?<n>)(?<m>)(?<n>)(?<a>)(?<n>)", PCRE2_DUPNAMES),
            entries(&[(4, "a"), (2, "m"), (1, "n"), (3, "n"), (5, "n")])
        );
        // The same name for the same number is one entry.
        assert_eq!(
            table(b"(?|(?<n>a)|(?<n>b))(?<m>)", 0),
            entries(&[(2, "m"), (1, "n")])
        );
    }

    #[test]
    fn hash_is_made_of_the_first_and_the_last_code_unit() {
        assert_eq!(get_hash_from_name(b"n"), 0x376e);
        assert_eq!(get_hash_from_name(b"abc"), 0x61 | (0x63 << 7));
        assert_eq!(get_hash_from_name(b"a_c"), get_hash_from_name(b"abc"));
        // The top bit stays free for the mark of a duplicate.
        assert_eq!(get_hash_from_name(b"\xff\xff"), NAMED_GROUP_HASH_MASK);
    }
}
