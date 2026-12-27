//! The searches of the start of a match. One is for a code unit in either
//! of two cases, the first code unit of a match or the one that a match
//! requires, where the original calls `memchr()`. The other is for a code
//! unit in the map of the start, where the original looks at each unit.
//! Bytes are compared a block at a time, wider code units one by one.

use crate::code_unit::CodeUnit;

/// The first place of `a` or `b` in the units.
#[inline]
pub(crate) fn find_unit<U: CodeUnit>(units: &[U], a: u32, b: u32) -> Option<usize> {
    match (U::as_bytes(units), u8::try_from(a), u8::try_from(b)) {
        (Some(bytes), Ok(a), Ok(b)) => find_byte(bytes, a, b),
        _ => units.iter().position(|&unit| {
            let unit = unit.to_u32();
            unit == a || unit == b
        }),
    }
}

/// The first byte that passes a test in the whole blocks of `N` bytes at
/// the start of the bytes, or else the count of the bytes in those blocks.
/// A block gives a word with a bit for each of its bytes that passes, which
/// the compiler makes with vector compares.
#[inline(always)]
fn find_in_blocks<const N: usize>(bytes: &[u8], test: impl Fn(u8) -> bool) -> Result<usize, usize> {
    let mut offset = 0;
    for block in bytes.as_chunks::<N>().0 {
        let mut hits = 0u32;
        for (bit, &byte) in block.iter().enumerate() {
            hits |= u32::from(test(byte)) << bit;
        }
        if hits != 0 {
            return Ok(offset + hits.trailing_zeros() as usize);
        }
        offset += N;
    }
    Err(offset)
}

/// The first place of `a` or `b` in the bytes. Blocks of 32 bytes are
/// passed first, then what is left of them in smaller blocks and at last
/// byte by byte.
fn find_byte(bytes: &[u8], a: u8, b: u8) -> Option<usize> {
    let test = |byte| byte == a || byte == b;
    let mut offset = match find_in_blocks::<32>(bytes, test) {
        Ok(found) => return Some(found),
        Err(passed) => passed,
    };
    match find_in_blocks::<16>(&bytes[offset..], test) {
        Ok(found) => return Some(offset + found),
        Err(passed) => offset += passed,
    }
    match find_in_blocks::<8>(&bytes[offset..], test) {
        Ok(found) => return Some(offset + found),
        Err(passed) => offset += passed,
    }
    bytes[offset..]
        .iter()
        .position(|&byte| test(byte))
        .map(|found| offset + found)
}

/// The units that a search in a map looks at one by one before it goes on
/// by blocks, which takes the ranges of the map first.
const MAP_UNITS_FIRST: usize = 32;

/// Tells whether a code unit is in the map of the start. A code unit above
/// 255 looks at the bit of 255, which the study sets for them.
#[inline]
pub(crate) fn in_map(map: &[u8; 32], c: u32) -> bool {
    let c = c.min(255);
    map[(c / 8) as usize] & (1 << (c & 7)) != 0
}

/// The first code unit that is in the map of the start. The scan is a
/// function of its own, so that its loop has the registers for itself
/// where the caller is part of the loop over the starts.
#[inline(never)]
pub(crate) fn find_in_map<U: CodeUnit>(units: &[U], map: &[u8; 32]) -> Option<usize> {
    let first = &units[..units.len().min(MAP_UNITS_FIRST)];
    if let Some(found) = first.iter().position(|unit| in_map(map, unit.to_u32())) {
        return Some(found);
    }
    match units.len() > MAP_UNITS_FIRST {
        true => find_far_in_map(units, map),
        false => None,
    }
}

/// `find_in_map()` after the first units, which are not in the map.
#[inline(never)]
fn find_far_in_map<U: CodeUnit>(units: &[U], map: &[u8; 32]) -> Option<usize> {
    let mut offset = MAP_UNITS_FIRST;
    if let Some((bytes, (ranges, count))) = U::as_bytes(&units[offset..]).zip(ranges(map)) {
        let [a, b, ..] = ranges;
        let found = match count {
            1 => find_in_ranges(bytes, [a]),
            2 => find_in_ranges(bytes, [a, b]),
            _ => find_in_ranges(bytes, ranges),
        };
        match found {
            Ok(found) => return Some(offset + found),
            Err(passed) => offset += passed,
        }
    }
    units[offset..]
        .iter()
        .position(|unit| in_map(map, unit.to_u32()))
        .map(|found| offset + found)
}

/// `find_in_blocks()` for the bytes in one of `N` ranges.
#[inline(always)]
fn find_in_ranges<const N: usize>(bytes: &[u8], ranges: [Range; N]) -> Result<usize, usize> {
    find_in_blocks::<32>(bytes, |byte| {
        let mut hit = false;
        for (low, span) in ranges {
            hit |= byte.wrapping_sub(low) <= span;
        }
        hit
    })
}

/// The first byte of a range and the distance to its last one.
type Range = (u8, u8);

/// The ranges of a map and their count, when there are from one to four.
/// The places after the count repeat the first range.
fn ranges(map: &[u8; 32]) -> Option<([Range; 4], usize)> {
    let [low, high] = [0, 16].map(|at| {
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&map[at..at + 16]);
        u128::from_le_bytes(bytes)
    });
    // A bit differs from the one before it where a range starts and after
    // the place where it ends.
    let mut edges = [low ^ low << 1, high ^ (high << 1 | low >> 127)];
    let mut next_edge = || {
        let word = edges.iter().position(|&word| word != 0)?;
        let bit = edges[word].trailing_zeros();
        edges[word] &= edges[word] - 1;
        Some(word as u32 * 128 + bit)
    };
    let mut ranges = [(0, 0); 4];
    let mut count = 0;
    while let Some(start) = next_edge() {
        let last = next_edge().unwrap_or(256) - 1;
        *ranges.get_mut(count)? = (start as u8, (last - start) as u8);
        count += 1;
    }
    let first = ranges[0];
    ranges[count..].fill(first);
    (count != 0).then_some((ranges, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_of_two_units_anywhere() {
        let text: Vec<u8> = (0..100u8).map(|i| b'a' + i % 20).collect();
        for (a, b) in [
            (b'z', b'z'),
            (b'c', b'c'),
            (b'k', b'e'),
            (b'Q', b's'),
            (0, 0xff),
        ] {
            for start in 0..20 {
                let expected = text[start..].iter().position(|&c| c == a || c == b);
                assert_eq!(find_unit(&text[start..], a.into(), b.into()), expected);
            }
        }
        // One unit at each place of texts of each length, so that every
        // size of block and the bytes after the blocks find it, and a
        // second unit after it does not count.
        for length in 0..100 {
            for place in 0..length {
                let mut text = vec![b'.'; length];
                text[place] = b'x';
                if place + 1 < length {
                    text[place + 1] = b'y';
                }
                assert_eq!(find_unit(&text, u32::from(b'x'), 0), Some(place));
                assert_eq!(find_unit(&text, 0, u32::from(b'x')), Some(place));
                assert_eq!(
                    find_unit(&text, u32::from(b'y'), u32::from(b'x')),
                    Some(place)
                );
            }
            assert_eq!(find_unit(&vec![b'.'; length], u32::from(b'x'), 0), None);
        }
        let wide: Vec<u16> = vec![1, 2, 0x100, 3];
        assert_eq!(find_unit(&wide, 0x100, 0x100), Some(2));
        assert_eq!(find_unit(&wide, 7, 3), Some(3));
    }

    fn map_of(test: impl Fn(u8) -> bool) -> [u8; 32] {
        let mut map = [0; 32];
        for c in (0..=255u8).filter(|&c| test(c)) {
            map[usize::from(c / 8)] |= 1 << (c & 7);
        }
        map
    }

    #[test]
    fn reads_the_ranges_of_a_map() {
        let has = |list: &[(u8, u8)], c: u8| list.iter().any(|&(a, b)| (a..=b).contains(&c));
        for list in [
            &[(0, 255)][..],
            &[(0, 0)],
            &[(255, 255)],
            &[(127, 128)],
            &[(0, 127)],
            &[(128, 255)],
            &[(0, 1), (63, 64), (126, 127), (129, 255)],
            &[(b'0', b'9'), (b'A', b'Z'), (b'a', b'z')],
        ] {
            let (ranges, count) = ranges(&map_of(|c| has(list, c))).unwrap();
            let expected: Vec<_> = list.iter().map(|&(a, b)| (a, b - a)).collect();
            assert_eq!(&ranges[..count], &expected[..]);
            assert!(ranges[count..].iter().all(|&range| range == ranges[0]));
        }
        assert_eq!(ranges(&[0; 32]), None);
        let five = [(1, 1), (3, 3), (5, 5), (7, 7), (9, 9)];
        assert_eq!(ranges(&map_of(|c| has(&five, c))), None);
    }

    #[test]
    fn finds_the_first_unit_of_a_map_anywhere() {
        let list = [b'0'..=b'9', b'a'..=b'z', 0xff..=0xff, 0..=1, b'!'..=b'!'];
        for count in 1..=list.len() {
            let test = |c: u8| list[..count].iter().any(|range| range.contains(&c));
            let map = map_of(test);
            for length in [0, 1, 31, 32, 33, 63, 64, 65, 96, 130] {
                for place in 0..length {
                    for c in [b'0', b'9', b'a', b'z', 0xff, 0, 1, b'!', b'~'] {
                        let mut text = vec![b'.'; length];
                        text[place] = c;
                        assert_eq!(find_in_map(&text, &map), test(c).then_some(place));
                        let wide: Vec<u16> = text.iter().copied().map(u16::from).collect();
                        assert_eq!(find_in_map(&wide, &map), test(c).then_some(place));
                    }
                }
            }
        }
        let text = [0x100u16; 70];
        assert_eq!(find_in_map(&text, &map_of(|c| c == 255)), Some(0));
        assert_eq!(find_in_map(&text, &map_of(|c| c != 255)), None);
    }
}
