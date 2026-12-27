//! The build-time settings of the library, with the default values of
//! config.h.generic. The original chooses them when it is configured. The
//! port fixes them.

use crate::consts::{PCRE2_BSR_UNICODE, PCRE2_NEWLINE_LF};

/// The number of code units in an offset inside a compiled pattern. Compiled
/// patterns are printed by the tests of the original, and their layout
/// depends on this value.
pub const LINK_SIZE: usize = 2;

/// The default limit on the heap memory of a match, in kibibytes.
pub const HEAP_LIMIT: u32 = 20_000_000;

/// The default limit on the number of calls of the internal match function.
pub const MATCH_LIMIT: u32 = 10_000_000;

/// The default limit on the depth of nested backtracking.
pub const MATCH_LIMIT_DEPTH: u32 = MATCH_LIMIT;

/// The greatest number of named groups in a pattern.
pub const MAX_NAME_COUNT: usize = 10_000;

/// The greatest length of a group name, in code units.
pub const MAX_NAME_SIZE: usize = 128;

/// The default limit on the length of a variable-length lookbehind.
pub const MAX_VARLOOKBEHIND: u32 = 255;

/// The default newline convention.
pub const NEWLINE_DEFAULT: u32 = PCRE2_NEWLINE_LF;

/// The default limit on the nesting of parentheses.
pub const PARENS_NEST_LIMIT: u32 = 250;

/// What `\R` matches by default.
pub const BSR_DEFAULT: u32 = PCRE2_BSR_UNICODE;

/// The version of Unicode that the property tables follow.
pub use crate::ucd::UNICODE_VERSION;
