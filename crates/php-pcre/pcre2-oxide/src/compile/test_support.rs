//! Helpers that the tests of the parser share.

use super::byte_view::ByteView;
use super::cgroup::NamedGroup;
use super::meta::{META_END, META_ESCAPE};
use super::parse::{new_parser, Nests, Parser};
use super::parse_memory::{
    parsed_size_needed, NameList, ParseMemory, Parsed, NAMED_GROUP_LIST_SIZE,
    PARSED_PATTERN_DEFAULT_SIZE,
};
use super::CompileBlock;
use crate::consts::PCRE2_UNSET;
use crate::internal::{CBITS_OFFSET, CTYPES_OFFSET, DEFAULT_TABLES, FCC_OFFSET};
use crate::levels::with_levels;
use crate::memory::Heap;
use crate::newline::{Newline, NLTYPE_FIXED};

/// The newline convention LF.
pub(super) const LF: Newline = Newline {
    nltype: NLTYPE_FIXED,
    nllen: 1,
    nl: [b'\n', 0],
};

pub(super) const A: u32 = b'a' as u32;
pub(super) const B: u32 = b'b' as u32;
pub(super) const C: u32 = b'c' as u32;

/// A compile block for a pattern with the default settings.
pub(super) fn block(pattern: &[u8], newline: Newline) -> CompileBlock<'_> {
    CompileBlock {
        pattern: ByteView::new(pattern),
        upattern: pattern,
        tables: &DEFAULT_TABLES,
        ctypes: &DEFAULT_TABLES[CTYPES_OFFSET..],
        fcc: &DEFAULT_TABLES[FCC_OFFSET..],
        cbits: &DEFAULT_TABLES[CBITS_OFFSET..],
        newline,
        bracount: 0,
        external_flags: 0,
        erroroffset: 0,
        small_ref_offset: [PCRE2_UNSET; 10],
        parens_nest_limit: 250,
        external_options: 0,
        has_lookbehind: false,
        max_lookbehind: 0,
        max_varlookbehind: 255,
        top_backref: 0,
        backref_map: 0,
        req_varyopt: 0,
        assert_depth: 0,
        parens_depth: 0,
        nest_max: 0,
        stack_guard: None,
        had_accept: false,
        had_pruneorskip: false,
        had_recurse: false,
        had_whole_pattern_recurse: false,
        named_groups: &[],
        name_entry_size: 0,
        dupnames: false,
        parsed_pattern: &mut [],
        char_lists_size: 0,
    }
}

/// The memory of a first pass over a pattern, with the sizes that
/// `pcre2_compile()` gives it. A test never gives it back, because the
/// compile block of a test keeps what the pass leaves there.
fn parse_memory<'a>(pattern: &[u8], options: u32, xoptions: u32) -> ParseMemory<'a, Heap> {
    let parsed_size = parsed_size_needed(pattern, false, options, xoptions).expect("a size");
    let room = parsed_size.max(PARSED_PATTERN_DEFAULT_SIZE);
    let first = Box::new([NamedGroup::default(); NAMED_GROUP_LIST_SIZE]);
    ParseMemory {
        parsed: Parsed::new(Box::leak(vec![0; room].into_boxed_slice()), parsed_size),
        names: NameList::new(Box::leak(first), Box::leak(Box::new(None)), &Heap),
    }
}

/// Parses the pattern of a compile block from a position, in memory of
/// the test.
pub(super) fn parse_regex(
    ptr: usize,
    options: u32,
    xoptions: u32,
    cb: &mut CompileBlock<'_>,
) -> Result<(), i32> {
    let memory = parse_memory(&cb.upattern[ptr..], options, xoptions);
    super::parse::parse_regex(ptr, options, xoptions, cb, memory)
}

/// Runs a test with the state of a pass at the start of the pattern of a
/// compile block.
pub(super) fn with_parser<'a, R>(
    options: u32,
    xoptions: u32,
    cb: &mut CompileBlock<'a>,
    run: impl FnOnce(&mut Parser<'a, '_, '_>) -> R,
) -> R {
    let memory = parse_memory(cb.upattern, options, xoptions);
    with_levels(1, &Heap, |nests: &mut Nests<'_, Heap>| {
        run(&mut new_parser(0, options, xoptions, cb, memory, nests))
    })
}

/// Parses a pattern with options, which are also the options of the caller.
/// Returns the parsed pattern without the final `META_END`, or the error
/// with its offset.
pub(super) fn parse_with(
    pattern: &[u8],
    options: u32,
    xoptions: u32,
) -> Result<Vec<u32>, (i32, usize)> {
    let mut cb = block(pattern, LF);
    cb.external_options = options;
    match parse_regex(0, options, xoptions, &mut cb) {
        Ok(()) => {
            let mut parsed = cb.parsed_pattern.to_vec();
            assert_eq!(parsed.pop(), Some(META_END));
            Ok(parsed)
        }
        Err(code) => Err((code, cb.erroroffset)),
    }
}

/// Parses a pattern without options.
pub(super) fn parse(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
    parse_with(pattern, 0, 0)
}

/// The literal items for a text.
pub(super) fn chars(text: &[u8]) -> Vec<u32> {
    text.iter().map(|&c| u32::from(c)).collect()
}

/// The item for an escape.
pub(super) fn esc(escape: i32) -> u32 {
    META_ESCAPE + escape as u32
}

/// Runs a test in a thread with a stack of 512 KiB. The compiler has the
/// arrays of the original on its stack, and the lists of its passes for the
/// first levels of a pattern. The stack is too small for a part of the
/// compiler that calls itself for each nested group, so the tests of deep
/// patterns show that no part does. Wasm has no threads, and the test runs
/// on its stack of 1 MiB.
pub(crate) fn with_small_stack<R: Send>(run: impl FnOnce() -> R + Send) -> R {
    if cfg!(target_family = "wasm") {
        return run();
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(512 << 10)
            .spawn_scoped(scope, run)
            .expect("a thread")
            .join()
            .expect("no panic")
    })
}
