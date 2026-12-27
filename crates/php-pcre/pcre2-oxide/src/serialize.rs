//! Serialization of compiled patterns. After pcre2_serialize.c.
//!
//! The serialized form is the one of the original on a 64-bit little-endian
//! machine on every target, so that the port and the original there can read
//! each other's data. It starts with a header of the magic number, the version,
//! the configuration and the count of patterns. The character tables
//! follow, which all patterns share. Then each pattern follows as its
//! block, which is `pcre2_real_code` with its pointers set to zero, its
//! table of names, its lists of characters and its code. The sizes and
//! offsets in a block are in bytes, and what follows `pcre2_real_code` has
//! code units of the width of the library. A pattern is written from its
//! block and read into a block of the same size.
//!
//! The original checks a serialized pattern only for its magic number and
//! for limits on its names, and trusts its code. The port checks also that
//! the parts of a block fit into it and that the header, the names and the
//! code are ones that a compiler could have written, so that bad data
//! cannot make a matcher read or jump anywhere. Data that fails a check is
//! refused as bad serialized data.

use crate::code_check::{self, CodeError};
use crate::code_unit::CodeUnit;
use crate::compile::{
    unit_bytes, Code, Header, PatternTables, RealCode, PADDING_BYTES, REAL_CODE_SIZE,
};
use crate::config::{MAX_NAME_COUNT, MAX_NAME_SIZE};
use crate::consts::*;
use crate::internal::{MAGIC_NUMBER, PCRE2_DEREF_TABLES, TABLES_LENGTH};
use crate::memory::{Block, Heap, Memory};

use crate::{PCRE2_MAJOR, PCRE2_MINOR};

/// A small check against data that is no serialized patterns.
const SERIALIZED_DATA_MAGIC: u32 = 0x5052_3253;
/// Only data of the same version is read.
const SERIALIZED_DATA_VERSION: u32 = PCRE2_MAJOR | (PCRE2_MINOR << 16);
/// The size of a code unit, of a pointer and of `PCRE2_SIZE` in the
/// original. The port takes a pointer and `PCRE2_SIZE` as 8 bytes.
const fn serialized_data_config<U: CodeUnit>() -> u32 {
    (U::WIDTH / 8) | (8 << 8) | (8 << 16)
}

/// Appends code units in little-endian byte order.
fn put_units<U: CodeUnit>(data: &mut Vec<u8>, units: &[U]) {
    for unit in units {
        data.extend_from_slice(&unit.to_u32().to_le_bytes()[..unit_bytes::<U>()]);
    }
}

/// Reads little-endian code units into their place in a block.
fn get_units<U: CodeUnit>(bytes: &[u8], units: &mut [U]) {
    for (unit, bytes) in units.iter_mut().zip(bytes.chunks_exact(unit_bytes::<U>())) {
        let mut word = [0; 4];
        word[..bytes.len()].copy_from_slice(bytes);
        *unit = U::from_u32(u32::from_le_bytes(word));
    }
}

/// The size of `pcre2_serialized_data`.
const DATA_HEADER_SIZE: usize = 16;

/// The size of `pcre2_real_code` and the offsets of its fields. The
/// memory control, the tables and the JIT code, which are pointers, come
/// first and are written as zeros.
const CODE_HEADER_SIZE: usize = REAL_CODE_SIZE;
const START_BITMAP: usize = 40;
const BLOCKSIZE: usize = 72;
const CODE_START: usize = 80;
const MAGIC: usize = 88;
const OPTIONS: usize = 92;
const LIMITS: usize = 108;
const CODEUNITS: usize = 120;
const CONVENTIONS: usize = 128;
const OPTIMIZATION_FLAGS: usize = 144;

/// The header of serialized data with a count of patterns,
/// `pcre2_serialized_data`.
#[doc(hidden)]
pub fn serialized_data_header<U: CodeUnit>(number_of_codes: i32) -> [u8; DATA_HEADER_SIZE] {
    let mut header = [0; DATA_HEADER_SIZE];
    let words = [
        SERIALIZED_DATA_MAGIC,
        SERIALIZED_DATA_VERSION,
        serialized_data_config::<U>(),
        number_of_codes as u32,
    ];
    for (place, word) in header.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *place = word.to_le_bytes();
    }
    header
}

/// `pcre2_serialize_encode()`. Writes the patterns, which must share their
/// character tables, into one block of data.
pub fn serialize_encode<U: CodeUnit, M: Memory>(codes: &[&Code<U, M>]) -> Result<Vec<u8>, i32> {
    let Some(first) = codes.first() else {
        return Err(PCRE2_ERROR_BADDATA);
    };
    let tables = first.real_code().tables;
    if codes
        .iter()
        .any(|code| !std::ptr::eq(tables, code.real_code().tables))
    {
        return Err(PCRE2_ERROR_MIXEDTABLES);
    }
    let count = i32::try_from(codes.len()).map_err(|_| PCRE2_ERROR_BADDATA)?;

    let mut data = serialized_data_header::<U>(count).to_vec();
    data.extend_from_slice(&tables[..]);
    for code in codes {
        encode_code(code.real_code(), &mut data);
    }
    Ok(data)
}

/// Writes the block of one pattern.
fn encode_code<U: CodeUnit>(re: RealCode<'_, U>, data: &mut Vec<u8>) {
    let start = data.len();
    data.resize(start + CODE_HEADER_SIZE, 0);
    let header = &mut data[start..];

    header[START_BITMAP..START_BITMAP + 32].copy_from_slice(&re.start_bitmap);
    header[BLOCKSIZE..BLOCKSIZE + 8].copy_from_slice(&re.blocksize.to_le_bytes());
    header[CODE_START..CODE_START + 8].copy_from_slice(&re.code_start.to_le_bytes());
    let words = [
        re.magic_number,
        re.compile_options,
        re.overall_options,
        re.extra_options,
        re.flags,
        re.limit_heap,
        re.limit_match,
        re.limit_depth,
        re.first_codeunit,
        re.last_codeunit,
    ];
    for (i, word) in words.iter().enumerate() {
        header[MAGIC + 4 * i..MAGIC + 4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
    let halves = [
        re.bsr_convention,
        re.newline_convention,
        re.max_lookbehind,
        re.minlength,
        re.top_bracket,
        re.top_backref,
        re.name_entry_size,
        re.name_count,
    ];
    for (i, half) in halves.iter().enumerate() {
        header[CONVENTIONS + 2 * i..CONVENTIONS + 2 * i + 2].copy_from_slice(&half.to_le_bytes());
    }
    header[OPTIMIZATION_FLAGS..OPTIMIZATION_FLAGS + 4]
        .copy_from_slice(&re.optimization_flags.to_le_bytes());
    // The padding at the end of `pcre2_real_code` has the bytes of the
    // original, pcre2_compile.c, `re_padding_offset`.
    header[OPTIMIZATION_FLAGS + 4..].fill(PADDING_BYTES as u8);

    // The rest of the block.
    put_units(data, re.name_table);
    put_units(data, re.char_lists);
    put_units(data, re.code);
}

/// Reads the header of serialized data. Returns the count of patterns.
fn data_header<U: CodeUnit>(bytes: &[u8]) -> Result<i32, i32> {
    let word = |i: usize| {
        bytes
            .get(4 * i..4 * i + 4)
            .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
    };
    let (Some(magic), Some(version), Some(config), Some(count)) =
        (word(0), word(1), word(2), word(3))
    else {
        return Err(PCRE2_ERROR_BADSERIALIZEDDATA);
    };
    if magic != SERIALIZED_DATA_MAGIC {
        return Err(PCRE2_ERROR_BADMAGIC);
    }
    if version != SERIALIZED_DATA_VERSION || config != serialized_data_config::<U>() {
        return Err(PCRE2_ERROR_BADMODE);
    }
    Ok(count as i32)
}

/// `pcre2_serialize_get_number_of_codes()`. The count of patterns in
/// serialized data, or a negative error code. Data of another width of
/// code units gives `PCRE2_ERROR_BADMODE`, and a count that is not
/// positive gives `PCRE2_ERROR_BADSERIALIZEDDATA`.
pub fn serialize_get_number_of_codes<U: CodeUnit>(bytes: &[u8]) -> i32 {
    serialized_data_count::<U>(bytes).unwrap_or_else(|error| error)
}

/// The count of patterns in the header of serialized data, with the checks
/// of `pcre2_serialize_decode()` and
/// `pcre2_serialize_get_number_of_codes()` in the order of the original.
#[doc(hidden)]
pub fn serialized_data_count<U: CodeUnit>(bytes: &[u8]) -> Result<i32, i32> {
    match bytes.get(12..16) {
        Some(count) if i32::from_le_bytes(count.try_into().expect("four bytes")) <= 0 => {
            Err(PCRE2_ERROR_BADSERIALIZEDDATA)
        }
        _ => data_header::<U>(bytes),
    }
}

/// Whether the header of a serialized pattern is one that the original
/// accepts and describes parts that a block of its size has. The table of
/// names must fit before the code, which must have room for its end. The
/// block and what stands before the code have whole code units.
#[doc(hidden)]
pub fn decoded_header_fits<U: CodeUnit>(header: &Header) -> bool {
    let unit = unit_bytes::<U>() as u64;
    let names = u64::from(header.name_entry_size) * u64::from(header.name_count) * unit;
    header.magic_number == MAGIC_NUMBER
        && usize::from(header.name_entry_size) <= MAX_NAME_SIZE + U::IMM2_SIZE + 1
        && usize::from(header.name_count) <= MAX_NAME_COUNT
        && header.code_start >= CODE_HEADER_SIZE as u64 + names
        && header.code_start < header.blocksize
        && header.code_start.is_multiple_of(unit)
        && header.blocksize.is_multiple_of(unit)
}

/// `pcre2_serialize_decode()`. Reads up to `number_of_codes` patterns
/// from serialized data. The patterns share one copy of the character
/// tables.
pub fn serialize_decode<U: CodeUnit>(
    bytes: &[u8],
    number_of_codes: usize,
) -> Result<Vec<Code<U>>, i32> {
    serialize_decode_in(bytes, number_of_codes, &Heap)
}

/// `pcre2_serialize_decode()` with the memory functions of a caller, which
/// give each pattern a block of the size that it has in the data. A failed
/// request ends the call with `PCRE2_ERROR_NOMEMORY`.
pub fn serialize_decode_in<U: CodeUnit, M: Memory>(
    bytes: &[u8],
    number_of_codes: usize,
    memory: &M,
) -> Result<Vec<Code<U, M>>, i32> {
    if number_of_codes == 0 {
        return Err(PCRE2_ERROR_BADDATA);
    }
    let count = number_of_codes.min(serialized_data_count::<U>(bytes)? as usize);

    // The blocks of the patterns wait in a list without the tables, which
    // comes before them, so that after a failure the tables go back first
    // and then the blocks in their order, as in the original. The count of
    // the data is not trusted for the room of the list.
    let mut blocks = Vec::with_capacity(count.min(bytes.len() / CODE_HEADER_SIZE));
    let tables_end = DATA_HEADER_SIZE + TABLES_LENGTH;
    let Some(tables) = bytes.get(DATA_HEADER_SIZE..tables_end) else {
        return Err(PCRE2_ERROR_BADSERIALIZEDDATA);
    };
    // The tables go to a block of the memory functions before the patterns,
    // as in the original.
    let tables = tables
        .try_into()
        .map_err(|_| PCRE2_ERROR_BADSERIALIZEDDATA)?;
    let tables = PatternTables::own(tables, memory).ok_or(PCRE2_ERROR_NOMEMORY)?;

    let mut src = tables_end;
    for _ in 0..count {
        let block = bytes.get(src..).unwrap_or_default();
        let (code, blocksize) = decode_code(block, tables.clone(), memory)?;
        blocks.push(code.into_parts());
        src += blocksize;
    }
    blocks
        .into_iter()
        .map(|(header, block)| {
            Code::in_block(header, tables.clone(), block, memory)
                .ok_or(PCRE2_ERROR_BADSERIALIZEDDATA)
        })
        .collect()
}

/// Reads the block of one pattern at the start of `block`. Returns the
/// pattern and the size of its block.
fn decode_code<U: CodeUnit, M: Memory>(
    block: &[u8],
    tables: PatternTables<M>,
    memory: &M,
) -> Result<(Code<U, M>, usize), i32> {
    const BAD: i32 = PCRE2_ERROR_BADSERIALIZEDDATA;
    let size = |at: usize| {
        block
            .get(at..at + 8)
            .map(|size| u64::from_le_bytes(size.try_into().expect("eight bytes")))
            .and_then(|size| usize::try_from(size).ok())
    };
    let blocksize = size(BLOCKSIZE).ok_or(BAD)?;
    if blocksize <= CODE_HEADER_SIZE || blocksize > block.len() {
        return Err(BAD);
    }
    let block = &block[..blocksize];
    let word = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().expect("four bytes"));
    let half = |at: usize| u16::from_le_bytes(block[at..at + 2].try_into().expect("two bytes"));

    let unit = unit_bytes::<U>();
    let code_start = size(CODE_START).ok_or(BAD)?;
    let header = Header {
        start_bitmap: block[START_BITMAP..START_BITMAP + 32]
            .try_into()
            .expect("a bitmap of 32 bytes"),
        compile_options: word(OPTIONS),
        overall_options: word(OPTIONS + 4),
        extra_options: word(OPTIONS + 8),
        flags: word(OPTIONS + 12) | PCRE2_DEREF_TABLES,
        limit_heap: word(LIMITS),
        limit_match: word(LIMITS + 4),
        limit_depth: word(LIMITS + 8),
        first_codeunit: word(CODEUNITS),
        last_codeunit: word(CODEUNITS + 4),
        bsr_convention: half(CONVENTIONS),
        newline_convention: half(CONVENTIONS + 2),
        max_lookbehind: half(CONVENTIONS + 4),
        minlength: half(CONVENTIONS + 6),
        top_bracket: half(CONVENTIONS + 8),
        top_backref: half(CONVENTIONS + 10),
        name_entry_size: half(CONVENTIONS + 12),
        name_count: half(CONVENTIONS + 14),
        optimization_flags: word(OPTIMIZATION_FLAGS),
        blocksize: blocksize as u64,
        code_start: code_start as u64,
        magic_number: word(MAGIC),
    };
    // The pattern gets a block of the size that it has in the data, and
    // what follows `pcre2_real_code` there goes to the same place here. The
    // original asks for the block before it checks the header.
    let mut copy = memory.block::<U>(blocksize).ok_or(PCRE2_ERROR_NOMEMORY)?;
    if !decoded_header_fits::<U>(&header) {
        return Err(BAD);
    }
    let units = copy.extend(blocksize / unit);
    let after_header = units.get_mut(CODE_HEADER_SIZE / unit..).ok_or(BAD)?;
    get_units(&block[CODE_HEADER_SIZE..], after_header);
    let code = Code::in_block(header, tables, copy, memory).ok_or(BAD)?;
    match code_check::check(code.real_code()) {
        Ok(()) => Ok((code, blocksize)),
        Err(CodeError::Damaged(..)) => Err(BAD),
        Err(CodeError::NoMemory) => Err(PCRE2_ERROR_NOMEMORY),
    }
}

/// Proofs for the Kani model checker, which CI runs. Reading the header of
/// serialized data returns, without a panic or an overflow, for every input
/// of a bounded size.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// Any start of the data, up to the end of the header and beyond.
    #[kani::proof]
    fn any_data_header_is_read() {
        let bytes: [u8; DATA_HEADER_SIZE + 4] = kani::any();
        let len: usize = kani::any_where(|&n| n <= bytes.len());
        let _ = serialized_data_count::<u8>(&bytes[..len]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::CompileContext;
    use crate::opcodes::OP_END;
    use crate::{match_pattern, MatchData};

    fn pattern(text: &[u8]) -> Code {
        crate::compile(text, 0, None).expect("a valid pattern")
    }

    #[test]
    fn patterns_come_back_from_their_data() {
        let first = pattern(b"(?<word>[a-z]+)\\s+(\\d+)");
        let second = pattern(b"(*MARK:A)x|y");
        let data = serialize_encode(&[&first, &second]).expect("data");
        assert_eq!(serialize_get_number_of_codes::<u8>(&data), 2);

        let codes = serialize_decode::<u8>(&data, 5).expect("patterns");
        assert_eq!(codes.len(), 2);
        let re = codes[0].real_code();
        assert_eq!(re.code, first.real_code().code);
        assert_eq!(re.name_table, first.real_code().name_table);
        assert_eq!(re.blocksize, first.real_code().blocksize);
        assert_eq!(re.code_start, first.real_code().code_start);
        assert_eq!(re.name_count, 1);
        assert_ne!(re.flags & PCRE2_DEREF_TABLES, 0);

        let mut data_block = MatchData::from_pattern(&codes[0]);
        let rc = match_pattern(&codes[0], b"metcalfe 33", 0, 0, &mut data_block, None);
        assert_eq!(rc, 3);
        assert_eq!(data_block.ovector()[..6], [0, 11, 0, 8, 9, 11]);

        // A smaller count reads only the first patterns.
        assert_eq!(
            serialize_decode::<u8>(&data, 1).expect("a pattern").len(),
            1
        );
    }

    #[test]
    fn data_has_the_layout_of_the_original() {
        let data = serialize_encode(&[&pattern(b"abc")]).expect("data");
        assert_eq!(data[..4], 0x5052_3253u32.to_le_bytes());
        // php-pcre: the version is 10.44.
        assert_eq!(data[4..8], (10u32 | (44 << 16)).to_le_bytes());
        assert_eq!(data[8..12], 0x0008_0801u32.to_le_bytes());
        assert_eq!(data[12..16], 1u32.to_le_bytes());
        assert_eq!(data[16..16 + TABLES_LENGTH], crate::tables::DEFAULT_TABLES);
        let block = &data[16 + TABLES_LENGTH..];
        // The pointers are zero.
        assert!(block[..START_BITMAP].iter().all(|&byte| byte == 0));
        assert_eq!(block[MAGIC..MAGIC + 4], MAGIC_NUMBER.to_le_bytes());
        assert_eq!(
            block.len(),
            u64::from_le_bytes(block[72..80].try_into().unwrap()) as usize
        );
    }

    /// The maps and the lists of classes have the same bytes in every width
    /// and on every machine.
    #[test]
    fn classes_in_the_data_are_little_endian() {
        fn data<U: CodeUnit>(text: &str, options: u32) -> Vec<u8> {
            let text: Vec<U> = text.bytes().map(|b| U::from_u32(b.into())).collect();
            let code: Code<U> = crate::compile(&text, options, None).expect("a valid pattern");
            let data = serialize_encode(&[&code]).expect("data");
            data[DATA_HEADER_SIZE + TABLES_LENGTH + CODE_HEADER_SIZE..].to_vec()
        }
        let mut map = [0; 32];
        map[12] = 0x0e;
        map[15] = 0x01;
        // Each item has the lowest bit for the last character of a range.
        let list = [0x100, 0x200, 0x300, 0x400, 0x500, 0x600];
        let list: Vec<u8> = list
            .into_iter()
            .flat_map(|c: u16| ((c << 1) | 1).to_le_bytes())
            .collect();
        for (text, options, expected) in [
            ("[a-cx]", 0, &map[..]),
            (
                r"[\x{100}\x{200}\x{300}\x{400}\x{500}\x{600}]",
                PCRE2_UTF,
                &list[..],
            ),
        ] {
            for found in [
                data::<u8>(text, options),
                data::<u16>(text, options),
                data::<u32>(text, options),
            ] {
                let has = found.windows(expected.len()).any(|part| part == expected);
                assert!(has, "{text} in {found:x?}");
            }
        }
    }

    #[test]
    fn padding_in_the_data_has_the_bytes_of_the_original() {
        // Names of one to four characters leave no to three bytes between
        // the table of names and the lists of characters.
        for (name, padding) in [("A", 0), ("AB", 3), ("ABC", 2), ("ABCD", 1)] {
            let text =
                format!(r"(?<{name}>[\x{{100}}\x{{200}}\x{{300}}\x{{400}}\x{{500}}\x{{600}}])");
            let code = crate::compile(text.as_bytes(), PCRE2_UTF, None).expect("a valid pattern");
            let data = serialize_encode(&[&code]).expect("data");
            let block = &data[data.len() - code.real_code().blocksize as usize..];
            assert_eq!(block[OPTIMIZATION_FLAGS + 4..REAL_CODE_SIZE], [0xcd; 4]);
            // The entry is the number of the group, the name and a zero.
            let names_end = REAL_CODE_SIZE + name.len() + 3;
            assert_eq!(block[names_end - 1], 0);
            assert_eq!(block[names_end..names_end + padding], vec![0xcd; padding]);
        }
    }

    #[test]
    fn patterns_with_other_tables_are_refused() {
        let mut context = CompileContext::new();
        context.set_character_tables(Some(crate::Tables::Shared(std::sync::Arc::new(
            crate::maketables(),
        ))));
        let other = crate::compile(b"abc", 0, Some(&context)).expect("a valid pattern");
        assert_eq!(
            serialize_encode(&[&pattern(b"x"), &other]).err(),
            Some(PCRE2_ERROR_MIXEDTABLES)
        );
        assert_eq!(
            serialize_encode::<u8, Heap>(&[]).err(),
            Some(PCRE2_ERROR_BADDATA)
        );
    }

    #[test]
    fn bad_data_is_refused() {
        let data = serialize_encode(&[&pattern(b"abc")]).expect("data");
        assert_eq!(
            serialize_decode::<u8>(&data, 0).err(),
            Some(PCRE2_ERROR_BADDATA)
        );
        assert_eq!(
            serialize_get_number_of_codes::<u8>(&data[..3]),
            PCRE2_ERROR_BADSERIALIZEDDATA
        );
        // A count that is not positive is checked before the magic number.
        for count in [0, -1, i32::MIN] {
            let mut bad = data.clone();
            bad[12..16].copy_from_slice(&count.to_le_bytes());
            bad[0] ^= 1;
            assert_eq!(
                serialize_get_number_of_codes::<u8>(&bad),
                PCRE2_ERROR_BADSERIALIZEDDATA
            );
            assert_eq!(
                serialize_decode::<u8>(&bad, 1).err(),
                Some(PCRE2_ERROR_BADSERIALIZEDDATA)
            );
        }

        let mut bad = data.clone();
        bad[0] ^= 1;
        assert_eq!(
            serialize_decode::<u8>(&bad, 1).err(),
            Some(PCRE2_ERROR_BADMAGIC)
        );
        let mut bad = data.clone();
        bad[4] ^= 1;
        assert_eq!(
            serialize_decode::<u8>(&bad, 1).err(),
            Some(PCRE2_ERROR_BADMODE)
        );
        let mut bad = data.clone();
        bad[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            serialize_decode::<u8>(&bad, 1).err(),
            Some(PCRE2_ERROR_BADSERIALIZEDDATA)
        );

        // Every cut and every changed byte of a block is refused or read
        // without a panic.
        let block = 16 + TABLES_LENGTH;
        for end in 0..data.len() {
            let _ = serialize_decode::<u8>(&data[..end], 1);
        }
        for at in block..data.len() {
            let mut bad = data.clone();
            bad[at] = 0xff;
            let _ = serialize_decode::<u8>(&bad, 1);
        }
        // A block that claims more than the data has is refused.
        let mut bad = data.clone();
        bad[block + BLOCKSIZE] += 1;
        assert_eq!(
            serialize_decode::<u8>(&bad, 1).err(),
            Some(PCRE2_ERROR_BADSERIALIZEDDATA)
        );
    }

    /// A changed code unit is refused, or it leaves code that the check
    /// passes. Whatever that code does, a match ends with a result or an
    /// error.
    #[test]
    fn damaged_code_is_refused_or_ends_a_match_without_a_panic() {
        let patterns: [(&[u8], u32); 6] = [
            (b"^(a|bc)+(?<n>x)\\k<n>$", 0),
            (b"\\((?>[^()]+|(?R))*\\)", 0),
            (
                b"(?C\"s\")\\p{L}+(?=\\d)(*MARK:m)[\\x{100}-\\x{200}]z",
                PCRE2_UTF,
            ),
            (b"(?<=ab|c)d{2,5}?e++(?C7)", 0),
            (b"(a)?(?(1)b|c)(*THEN)d|\\bx*+", PCRE2_CASELESS),
            (b"(?i)\xc4\x80+[^a-c]{2}\\X", PCRE2_UTF | PCRE2_UCP),
        ];
        let subjects: [&[u8]; 3] = [b"abcxx (a(b)c) cdde", b"A1\xc4\x80z bd x", b""];
        let mut context = crate::MatchContext::new();
        context.set_match_limit(2000);
        context.set_depth_limit(200);
        let block = DATA_HEADER_SIZE + TABLES_LENGTH;
        let (mut refused, mut accepted) = (0, 0);
        for (text, options) in patterns {
            let code = crate::compile(text, options, None).expect("a valid pattern");
            let data = serialize_encode(&[&code]).expect("data");
            let start = u64::from_le_bytes(
                data[block + CODE_START..block + CODE_START + 8]
                    .try_into()
                    .unwrap(),
            ) as usize;
            for at in block + start..data.len() {
                let old = data[at];
                for value in [
                    0,
                    3,
                    0x71,
                    0x78,
                    0x79,
                    0x8b,
                    0xad,
                    0xff,
                    old ^ 1,
                    old ^ 0x80,
                ] {
                    let mut bad = data.clone();
                    bad[at] = value;
                    let codes = match serialize_decode::<u8>(&bad, 1) {
                        Ok(codes) => codes,
                        Err(error) => {
                            assert_eq!(error, PCRE2_ERROR_BADSERIALIZEDDATA);
                            refused += 1;
                            continue;
                        }
                    };
                    accepted += 1;
                    let _ = crate::callout_enumerate(&codes[0], |_| 0);
                    for subject in subjects {
                        let mut match_data = MatchData::from_pattern(&codes[0]);
                        let _ = match_pattern(
                            &codes[0],
                            subject,
                            0,
                            0,
                            &mut match_data,
                            Some(&context),
                        );
                        let mut workspace = [0; 100];
                        let _ = crate::dfa_match(
                            &codes[0],
                            subject,
                            0,
                            0,
                            &mut match_data,
                            Some(&context),
                            &mut workspace,
                        );
                    }
                }
            }
        }
        // A change of an opcode or of a link is refused. A change of a
        // character or of a count leaves code of another pattern.
        assert!(refused > accepted && accepted > 0, "{refused} {accepted}");
    }

    /// Damage in each part of a block is refused as bad data.
    #[test]
    fn damaged_parts_of_a_block_are_refused() {
        let code = pattern(b"(?<word>[a-z]+)\\s+(\\d+)\\k<word>");
        let data = serialize_encode(&[&code]).expect("data");
        let block = DATA_HEADER_SIZE + TABLES_LENGTH;
        let start = block + code.real_code().code_start as usize;
        let refused = |at: usize, value: u8| {
            let mut bad = data.clone();
            bad[at] = value;
            serialize_decode::<u8>(&bad, 1).err()
        };
        let bad_data = Some(PCRE2_ERROR_BADSERIALIZEDDATA);
        assert_eq!(
            serialize_decode::<u8>(&data, 1).map(|codes| codes.len()),
            Ok(1)
        );
        // The flag of the width, the newline convention, the highest group,
        // the number of a name, an opcode and the link of the first group.
        assert_eq!(refused(block + OPTIONS + 12, 2), bad_data);
        assert_eq!(refused(block + CONVENTIONS + 2, 9), bad_data);
        assert_eq!(refused(block + CONVENTIONS + 8, 0), bad_data);
        assert_eq!(refused(block + CODE_HEADER_SIZE + 1, 7), bad_data);
        assert_eq!(refused(start, OP_END), bad_data);
        assert_eq!(refused(start + 2, 1), bad_data);
        // A change of the least length leaves a pattern.
        assert_eq!(refused(block + CONVENTIONS + 6, 9), None);
    }

    /// A pattern of 16 or 32 bits with names and lists of characters comes
    /// back from its data and matches as before. Data of another width is
    /// refused.
    fn wide_round_trip<U: CodeUnit>() {
        let text: Vec<U> = "(?<word>[\u{100}-\u{17f}\u{2c00}-\u{2c5f}\u{1e00}]+)z"
            .chars()
            .map(|c| U::from_u32(c as u32))
            .collect();
        let options = PCRE2_UTF | PCRE2_CASELESS;
        let code = crate::compile(&text, options, None).expect("a valid pattern");
        let data = serialize_encode(&[&code]).expect("data");
        assert_eq!(serialize_get_number_of_codes::<U>(&data), 1);
        assert_eq!(
            serialize_get_number_of_codes::<u8>(&data),
            PCRE2_ERROR_BADMODE
        );
        let codes = serialize_decode::<U>(&data, 1).expect("a pattern");
        let (before, after) = (code.real_code(), codes[0].real_code());
        assert_eq!(before.name_table, after.name_table);
        assert_eq!(before.char_lists, after.char_lists);
        assert_eq!(before.code, after.code);
        // The header comes back whole, with its sizes and the magic number.
        // A pattern from data has tables of its own.
        let mut header = *before.header;
        header.flags |= PCRE2_DEREF_TABLES;
        assert_eq!(header, *after.header);

        let subject: Vec<U> = "-\u{101}\u{2c30}Z"
            .chars()
            .map(|c| U::from_u32(c as u32))
            .collect();
        let mut match_data = MatchData::from_pattern(&codes[0]);
        assert_eq!(
            match_pattern(&codes[0], &subject, 0, 0, &mut match_data, None),
            2
        );
        assert_eq!(match_data.ovector()[..2], [1, subject.len()]);
        // A cut in the middle of a code unit is refused.
        let mut bad = data.clone();
        let block = DATA_HEADER_SIZE + TABLES_LENGTH;
        bad[block + BLOCKSIZE] -= 1;
        bad.pop();
        assert_eq!(
            serialize_decode::<U>(&bad, 1).err(),
            Some(PCRE2_ERROR_BADSERIALIZEDDATA)
        );
    }

    /// A pattern from data is a block of its size from the memory functions
    /// of the caller. The sizes are the ones of the original in
    /// tests/original_memory.txt.
    #[test]
    fn decoded_pattern_is_one_block_of_its_size() {
        use crate::memory::tests::Recorder;
        let (first, second) = (pattern(b"(a)(b)c|d+"), pattern(b"(?:a|b)+c"));
        let data = serialize_encode(&[&first, &second]).expect("data");
        let memory = Recorder::default();
        let codes = serialize_decode_in::<u8, _>(&data, 2, &memory).expect("patterns");
        assert_eq!(memory.take(), "+1096 +186 +174");
        assert_eq!(codes[1].real_code().code, second.real_code().code);
        // The tables come first, as in the original. The patterns go back
        // into data. A pattern from data has tables of its own, which its
        // flags tell, so the data is written twice. The tables go back with
        // the last pattern, before its block.
        let again = serialize_encode(&[&codes[0], &codes[1]]).expect("data");
        drop(codes);
        let codes = serialize_decode_in::<u8, _>(&again, 2, &memory).expect("patterns");
        assert!(serialize_encode(&[&codes[0], &codes[1]]).as_ref() == Ok(&again));
        assert_eq!(memory.take(), "-186 -1096 -174 +1096 +186 +174");
        drop(codes);
        assert_eq!(memory.take(), "-186 -1096 -174");

        // Without memory for the second pattern the first one is given back.
        let memory = Recorder {
            budget: Some(2),
            ..Recorder::default()
        };
        assert_eq!(
            serialize_decode_in::<u8, _>(&data, 2, &memory).err(),
            Some(PCRE2_ERROR_NOMEMORY)
        );
        assert_eq!(memory.take(), "+1096 +186 +174! -1096 -186");
    }

    #[test]
    fn wide_patterns_come_back_from_their_data() {
        wide_round_trip::<u16>();
        wide_round_trip::<u32>();
    }
}
