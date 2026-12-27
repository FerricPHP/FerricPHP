//! A port of the PCRE2 regular expression library to pure Rust.
//!
//! The port follows PCRE2 10.50. It compiles a pattern into the same code as
//! the original, gives the same matches and reports the same error numbers
//! and offsets. The test files of the original pass in full.
//!
//! # Example
//!
//! ```
//! use pcre2_oxide::Regex;
//!
//! let date = Regex::new(r"(?<year>\d{4})-(?<month>\d\d)").unwrap();
//!
//! let found = date.captures(b"Released on 2026-11.").unwrap().unwrap();
//! assert_eq!(found.name("year").unwrap().as_bytes(), b"2026");
//!
//! let all: Vec<&[u8]> = date
//!     .find_iter(b"2025-01, 2026-11")
//!     .map(|m| m.unwrap().as_bytes())
//!     .collect();
//! assert_eq!(all, [b"2025-01", b"2026-11"]);
//!
//! let swapped = date.replace_all(b"2026-11", b"${month}/${year}").unwrap();
//! assert_eq!(&*swapped, b"11/2026");
//! ```
//!
//! # Two interfaces
//!
//! [`Regex`] searches subjects of bytes. [`RegexBuilder`] sets the options
//! and the limits of a pattern, and [`Error`] gives the number, the offset
//! and the message of the original.
//!
//! [`raw`] has the functions of `pcre2.h` in safe Rust, for code units of 8,
//! 16 and 32 bits. Callouts, the DFA matcher, serialization, pattern
//! conversion and the contexts of the original are there.
//!
//! # Differences from the `regex` crate
//!
//! - The engine backtracks, as Perl does. Patterns may have back references,
//!   lookarounds, recursion and atomic groups. The time of a search
//!   may grow exponentially with the subject.
//! - A search returns a `Result`, as it can fail on a limit or on a subject
//!   that is no valid UTF-8 in UTF mode.
//! - Without UTF mode a character is one byte. [`RegexBuilder::utf`] or
//!   `(*UTF)` at the start of the pattern makes it read UTF-8.
//! - A compiled pattern has at most 65535 bytes of code, as in the default
//!   build of the original. A larger one fails to compile with error 120.
//! - After an empty match the next search starts at the same place and must
//!   find some bytes there, as Perl does. So `a*` on `baaab` finds four
//!   matches, one of them the empty match at 4 after `aaa`.
//! - A replacement has the syntax of `pcre2_substitute()`. `$1a` is group 1
//!   followed by `a`, and `${name}` is a group by name.
//!
//! # Patterns from outside
//!
//! A pattern that a user types can make a search run for a very long time.
//! [`RegexBuilder::match_limit`], [`RegexBuilder::depth_limit`] and
//! [`RegexBuilder::heap_limit`] bound the work of one search, which then
//! fails with an error. The match and depth limits count at each start
//! position, so the work of a search also grows with the length of the
//! subject. The defaults of the original are high, with a match
//! limit of ten million and a heap limit of 20 GB. A pattern may also lower
//! them with `(*LIMIT_MATCH=n)` and the like, and never raise them.
//!
//! Three things bound the whole search, and the original has none of them.
//! [`RegexBuilder::timeout`] is a time for each search,
//! [`RegexBuilder::work_limit`] a count of steps that gives the same result
//! on any machine, and [`Regex::until`] lets another thread end a search.
//! A long search looks at them again and again while it runs.
//!
//! [`RegexBuilder::failure_memory`] makes many of the slow patterns fast.
//! A search then remembers the places where the rest of the pattern failed
//! and does not try them again.
//!
//! # Speed
//!
//! The engine is spread over many functions, and the compiler inlines them
//! across the crates with link-time optimization. A program that needs the
//! speed of the matcher can set this in its `Cargo.toml`.
//!
//! ```toml
//! [profile.release]
//! codegen-units = 1
//! lto = true
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod auto_possess;
mod code_check;
mod code_unit;
mod compile;
mod config;
// The constants of `pcre2.h`, whose meaning the documentation of PCRE2
// gives.
#[allow(missing_docs)]
mod consts;
mod context;
mod convert;
mod dfa_match;
mod error;
mod extuni;
mod find;
mod find_bracket;
// The internals that pcre2test and the C interface read, as pcre2test of
// the original reads pcre2_internal.h.
mod internal;
mod levels;
mod r#match;
mod match_data;
mod match_next;
mod memory;
mod name_table;
mod newline;
// The opcodes, described in the HACKING file of the original.
#[allow(missing_docs)]
mod opcodes;
mod pattern_info;
mod posix;
pub mod raw;
mod reader;
mod regex;
mod script_run;
mod serialize;
mod study;
mod substitute;
mod substring;
mod tables;
#[cfg(test)]
mod tests_workspace;
mod ucd;
mod utf;
mod xclass;

pub use regex::{
    escape, version, CaptureLocations, CaptureMatches, CaptureNames, Captures, Error, ErrorKind,
    Match, Matches, Regex, RegexBuilder, Searcher, Split, SplitN, Stop, Stream, StreamMatch,
    StreamReader, Until,
};

// For the iterators of `pcre2-oxide-compat`. Not part of the API.
#[doc(hidden)]
pub use r#match::GlobalSearch;

// The modules of the crate name the items of `raw` from the root, as they did
// before the C interface moved there.
#[allow(unused_imports)]
use raw::*;
