//! Native code for the patterns of `pcre2-oxide`, made with Cranelift.
//!
//! `jit()` turns a compiled pattern into machine code, as
//! `pcre2_jit_compile()` does in the original. The matches of the pattern
//! then run each try in that code, and return what the interpreter
//! returns. A pattern that the code generator does not cover stays on the
//! interpreter. So does a partial match, a match with a budget of work,
//! a function that stops it or a memory of failures, and most matches with
//! an offset limit.
//!
//! `jit_when_hot()` makes the code later, once the searches of the pattern
//! have looked at 64 KiB of text, and more for a large pattern. A pattern
//! used for a few searches then saves the time of compiling it.
//! Substitutions do not count.
//!
//! After a match in native code, `MatchData::leftchar()` and
//! `MatchData::rightchar()` can tell fewer characters than the interpreter
//! looked at. They always cover the match. The original has no such text
//! after a match in its JIT.
//!
//! ```
//! use pcre2_oxide::Regex;
//! use pcre2_oxide_jit::{JitError, JitExt};
//!
//! let re = Regex::new(r"(\w+) \1+").unwrap();
//! // Back references that repeat are left to the interpreter.
//! assert!(matches!(re.jit(), Err(JitError::Unsupported)));
//! assert!(!re.is_jit());
//! assert!(re.is_match(b"hey hey").unwrap());
//! ```

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::undocumented_unsafe_blocks)]

use std::fmt;

use pcre2_oxide::raw::config::LINK_SIZE;
use pcre2_oxide::raw::internal::{
    NativeCode, Program, RealCode, HOT_TEXT, OP_BRA, OP_CHAR, OP_CHARI, OP_END, OP_KET, PCRE2_NOJIT,
};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide::raw::Code;
use pcre2_oxide::Regex;

// The targets with native code. The list repeats the one in Cargo.toml.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
#[allow(unsafe_code)]
mod call;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
mod codegen;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
mod emit;
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
#[allow(unsafe_code)]
mod exec;

#[cfg(all(
    any(test, feature = "fuzzing"),
    any(
        all(
            target_arch = "x86_64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    )
))]
#[allow(unsafe_code)]
mod guard;
/// Other targets have no pages to guard, and their subjects stay in place.
#[cfg(all(
    feature = "fuzzing",
    not(any(
        all(
            target_arch = "x86_64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    ))
))]
mod guard {
    pub(crate) struct Guard;

    impl Guard {
        pub(crate) fn new(_len: usize) -> Option<Guard> {
            None
        }

        pub(crate) fn room(&self) -> usize {
            0
        }

        pub(crate) fn fill(&mut self, _bytes: &[u8], _at_end: bool) -> Option<&[u8]> {
            None
        }
    }
}

/// The comparison of native code with the interpreter for the fuzzers.
/// It is outside semver.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

/// Why a pattern got no native code. The pattern still matches through
/// the interpreter.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JitError {
    /// The pattern has a part that the code generator does not cover, such
    /// as UTF or a back reference, or the target has no native code.
    Unsupported,
    /// The system gave no executable memory.
    Memory,
    /// Cranelift failed on the code. That is a bug of this crate.
    Codegen(String),
}

impl fmt::Display for JitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JitError::Unsupported => f.write_str("the pattern has no native code"),
            JitError::Memory => f.write_str("no executable memory for native code"),
            JitError::Codegen(why) => write!(f, "native code failed to compile: {why}"),
        }
    }
}

impl std::error::Error for JitError {}

/// Native code for a compiled pattern.
pub trait JitExt {
    /// Compiles the pattern into native code, once. The clones of a
    /// `Regex` share it. A pattern with `(*NO_JIT)` gets no code and no
    /// error, as in the original.
    fn jit(&self) -> Result<(), JitError>;

    /// Gives the pattern native code once its searches have looked at
    /// 64 KiB of text, and more for a large pattern. A search looks at the
    /// text up to the end of its match, or at all of it when it fails.
    /// Below that the interpreter is faster than compiling. The search
    /// that makes the pattern hot also makes its code, for the searches
    /// after it. A pattern that is one string of characters never gets
    /// it, as the interpreter finds such a string about as fast. Returns
    /// `Unsupported` where `jit()` would. A later failure of the code
    /// leaves the pattern on the interpreter without an error.
    fn jit_when_hot(&self) -> Result<(), JitError>;

    /// Whether the matches of the pattern run in native code.
    fn is_jit(&self) -> bool;
}

impl<M: Memory> JitExt for Code<u8, M> {
    fn jit(&self) -> Result<(), JitError> {
        if self.has_native() || self.real_code().header.flags & PCRE2_NOJIT != 0 {
            return Ok(());
        }
        let program = Program::build(&self.real_code()).ok_or(JitError::Unsupported)?;
        // Another thread may have given the pattern its code first, which
        // is as good as this one.
        self.set_native(native(self.real_code(), &program)?);
        Ok(())
    }

    fn jit_when_hot(&self) -> Result<(), JitError> {
        let re = self.real_code();
        if self.has_native() || re.header.flags & PCRE2_NOJIT != 0 || literal(re.code) {
            return Ok(());
        }
        let program = Program::build(&re).ok_or(JitError::Unsupported)?;
        // The time to make the code grows with the program, faster than
        // the time of the interpreter on it.
        let limit = HOT_TEXT.saturating_mul((program.insts().len() / 8).max(1));
        self.set_hot(hot, limit);
        Ok(())
    }

    fn is_jit(&self) -> bool {
        self.has_native()
    }
}

/// php-pcre: frees the compiler's buffers, which the calling thread keeps from
/// one pattern to the next: for a time when no more patterns are expected.
/// They have the size of the largest pattern's, up to some megabytes. Whether
/// there were any.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
pub fn release_buffers() -> bool {
    let any = codegen::release_context();
    if any {
        emit::release_parts();
    }
    any
}

/// php-pcre: there are no buffers without native code.
#[cfg(not(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
)))]
pub fn release_buffers() -> bool {
    false
}

/// The native code of a pattern that became hot. It is made in a search,
/// so a panic of the emitter leaves the pattern on the interpreter there.
fn hot(re: RealCode<'_, u8>) -> Option<NativeCode> {
    let make = || native(re, &Program::build(&re)?).ok();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
        .ok()
        .flatten()
}

/// Whether `code` is one branch of at most one character and nothing else.
/// The interpreter finds such a match with one search for the character,
/// which native code does not beat.
///
/// php-pcre: the original leaves out a branch of any number of characters,
/// as the interpreter looks for the first one and checks the rest. That
/// wins only where the first character is rare: on 4 KiB of English words,
/// `needle` took the interpreter 80,000 instructions a search and native
/// code 4,300 (`needle` caseless 102,000 and 5,600; C's JIT 4,000), and
/// `NEEDLE`, whose first character comes once, 3,500 and 7,100.
fn literal(code: &[u8]) -> bool {
    let mut rest = match code {
        [OP_BRA, rest @ ..] => rest.get(LINK_SIZE..).unwrap_or_default(),
        _ => return false,
    };
    let mut characters = 0;
    while let [OP_CHAR | OP_CHARI, _, tail @ ..] = rest {
        rest = tail;
        characters += 1;
    }
    characters <= 1 && rest.first() == Some(&OP_KET) && rest.get(1 + LINK_SIZE) == Some(&OP_END)
}

impl JitExt for Regex {
    fn jit(&self) -> Result<(), JitError> {
        self.code().jit()
    }

    fn jit_when_hot(&self) -> Result<(), JitError> {
        self.code().jit_when_hot()
    }

    fn is_jit(&self) -> bool {
        self.code().is_jit()
    }
}

/// Gives `code` the native code of `program`.
#[cfg(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
))]
fn native(re: RealCode<'_, u8>, program: &Program) -> Result<NativeCode, JitError> {
    codegen::compile(re, program)
}

#[cfg(not(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
)))]
fn native(_re: RealCode<'_, u8>, _program: &Program) -> Result<NativeCode, JitError> {
    Err(JitError::Unsupported)
}

/// Whether this target has native code. Elsewhere a pattern that is
/// promised native code stays on the interpreter.
#[cfg(test)]
const NATIVE: bool = cfg!(any(
    all(
        target_arch = "x86_64",
        any(windows, target_os = "linux", target_os = "macos")
    ),
    all(
        target_arch = "aarch64",
        any(target_os = "linux", target_os = "macos")
    )
));

/// Whether the text that native code says a match looked at lies inside
/// the text that the interpreter looked at.
#[cfg(any(test, feature = "fuzzing"))]
fn within(native: (usize, usize), interpreter: (usize, usize)) -> bool {
    interpreter.0 <= native.0 && native.1 <= interpreter.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcre2_oxide::RegexBuilder;

    #[test]
    fn a_pattern_without_a_program_stays_on_the_interpreter() {
        // php-pcre: an assertion has native code unless it is a condition
        // with a capture inside; the original had `(?=a)b` here.
        // php-pcre: properties and UTF mode have native code; the original
        // had `\p{L}` here, and UTF mode alone. `\C` of UTF mode has none.
        for pattern in [r"(a)\1+", r"(?(?=(a))a|b)c", r"\X", r"a(*THEN)b"] {
            let re = Regex::new(pattern).unwrap();
            assert_eq!(re.jit(), Err(JitError::Unsupported), "{pattern}");
            assert!(!re.is_jit());
        }
        let utf = RegexBuilder::new().utf(true).build(r"a\C").unwrap();
        assert_eq!(utf.jit(), Err(JitError::Unsupported));
    }

    #[test]
    fn a_pattern_with_too_many_items_stays_on_the_interpreter() {
        let pattern = vec!["a"; 2000].join("|");
        let re = Regex::new(&pattern).unwrap();
        assert_eq!(re.jit(), Err(JitError::Unsupported));
        assert!(re.is_match(b"xa").unwrap());
    }

    #[test]
    fn no_jit_in_the_pattern_gives_no_code_and_no_error() {
        let re = Regex::new("(*NO_JIT)abc").unwrap();
        assert_eq!(re.jit(), Ok(()));
        assert!(!re.is_jit());
        assert!(re.is_match(b"xabc").unwrap());
    }

    const HOT: usize = 64 * 1024;
    // php-pcre: each search also counts for this much (`CALL_TEXT`).
    const CALL: usize = 64;

    #[test]
    fn the_counts_of_the_tests_are_the_crates() {
        assert_eq!(
            (HOT, CALL),
            (HOT_TEXT, pcre2_oxide::raw::internal::CALL_TEXT)
        );
    }

    fn found(re: &Regex, subject: &[u8], start: usize) -> Option<std::ops::Range<usize>> {
        re.find_at(subject, start).unwrap().map(|m| m.range())
    }

    #[test]
    fn a_pattern_gets_native_code_once_its_searches_saw_enough_text() {
        let plain = Regex::new(r"\w+\d").unwrap();
        let re = Regex::new(r"\w+\d").unwrap();
        assert_eq!(re.jit_when_hot(), Ok(()));
        // The clones of a `Regex` share the count and the code.
        let clone = re.clone();
        let subject = [b"word ".repeat(200), b"x1".to_vec()].concat();
        // A search counts the text from its start offset.
        let start = 2;
        let len = subject.len() - start;
        for k in 0..HOT / len + 3 {
            assert_eq!(re.is_jit(), NATIVE && k * (len + CALL) >= HOT, "search {k}");
            assert_eq!(found(&re, &subject, start), found(&plain, &subject, start));
        }
        assert_eq!(clone.is_jit(), NATIVE);
        assert!(!plain.is_jit());
    }

    #[test]
    fn a_search_counts_the_text_up_to_the_end_of_its_match() {
        let re = Regex::new(r"\w+").unwrap();
        re.jit_when_hot().unwrap();
        let subject = [b"ab ".to_vec(), vec![b' '; 2 * HOT]].concat();
        for k in 0..HOT / 2 + 2 {
            assert_eq!(re.is_jit(), NATIVE && k * (2 + CALL) >= HOT, "search {k}");
            assert_eq!(found(&re, &subject, 0), Some(0..2));
        }
    }

    #[test]
    fn a_large_pattern_waits_for_more_text() {
        let words: Vec<String> = (0..40).map(|n| format!("w{n}x\\d+")).collect();
        let re = Regex::new(&words.join("|")).unwrap();
        let insts = Program::build(&re.code().real_code())
            .unwrap()
            .insts()
            .len();
        let limit = HOT * (insts / 8);
        assert!(limit > 2 * HOT, "{insts} instructions");
        re.jit_when_hot().unwrap();
        let subject = vec![b'w'; 4096];
        for k in 0..limit / subject.len() + 2 {
            assert_eq!(
                re.is_jit(),
                NATIVE && k * (subject.len() + CALL) >= limit,
                "search {k}"
            );
            assert_eq!(found(&re, &subject, 0), None);
        }
    }

    #[test]
    fn short_searches_also_make_a_pattern_hot() {
        let re = Regex::new(r"(a)(b)").unwrap();
        re.jit_when_hot().unwrap();
        for k in 0..HOT / 3 + 2 {
            assert_eq!(re.is_jit(), NATIVE && k * (3 + CALL) >= HOT, "search {k}");
            assert_eq!(found(&re, b"xab", 0), Some(1..3));
        }
    }

    #[test]
    fn searches_in_threads_make_a_pattern_hot_once() {
        let re = Regex::new(r"zebra|giraffe").unwrap();
        re.jit_when_hot().unwrap();
        let subject = [vec![b'x'; 999], b"giraffe".to_vec()].concat();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..HOT / subject.len() {
                        assert_eq!(found(&re, &subject, 0), Some(999..1006));
                    }
                });
            }
        });
        assert_eq!(re.is_jit(), NATIVE);
    }

    // php-pcre: a string of two or more characters gets native code (see
    // `literal()`); the original's test expected none for them.
    #[test]
    fn one_character_never_gets_native_code() {
        let mut patterns: Vec<Regex> = ["", "a"]
            .iter()
            .map(|pattern| Regex::new(pattern).unwrap())
            .collect();
        patterns.push(RegexBuilder::new().caseless(true).build("Z").unwrap());
        let subject = [vec![b'x'; 4096], b"zebra".to_vec()].concat();
        for re in &patterns {
            re.jit_when_hot().unwrap();
            for _ in 0..2 * HOT / subject.len() {
                re.find(&subject).unwrap();
            }
            assert!(!re.is_jit(), "{}", re.as_str());
        }
        // A second character, or any other item, makes a pattern worth
        // native code.
        let caseless = RegexBuilder::new().caseless(true).build("ZEBRA").unwrap();
        for re in [&caseless] {
            re.jit_when_hot().unwrap();
            for _ in 0..2 * HOT / subject.len() {
                re.find(&subject).unwrap();
            }
            assert_eq!(re.is_jit(), NATIVE, "{}", re.as_str());
        }
        for pattern in [
            "zebra",
            r"labore\. The",
            "ab",
            "zebr[ab]",
            "^zebra",
            "zebra$",
            "(zebra)",
        ] {
            let re = Regex::new(pattern).unwrap();
            re.jit_when_hot().unwrap();
            for _ in 0..2 * HOT / subject.len() {
                re.find(&subject).unwrap();
            }
            assert_eq!(re.is_jit(), NATIVE, "{pattern}");
        }
    }

    #[test]
    fn a_promise_of_native_code_fails_where_jit_fails() {
        // php-pcre: a back reference without a repeat has native code; the
        // original had `(a)\1` here.
        let re = Regex::new(r"(a)\1+").unwrap();
        assert_eq!(re.jit_when_hot(), Err(JitError::Unsupported));
        let re = Regex::new("(*NO_JIT)a+b").unwrap();
        assert_eq!(re.jit_when_hot(), Ok(()));
        for _ in 0..HOT {
            assert!(re.is_match(b"aab").unwrap());
        }
        assert!(!re.is_jit());
    }

    /// php-pcre: `match_direct_in()` gives what `match_in()` gives, or
    /// leaves the match to it.
    #[test]
    fn the_direct_way_alone_answers_as_the_whole_match() {
        use pcre2_oxide::raw::{
            self, MatchData, MatchSettings, PCRE2_ANCHORED, PCRE2_NOTBOL, PCRE2_NOTEMPTY_ATSTART,
            PCRE2_PARTIAL_SOFT, PCRE2_UCP, PCRE2_UTF,
        };
        let settings = MatchSettings::default();
        // php-pcre: patterns of UTF mode take the direct way too, at the
        // start of a character of a valid subject.
        let (utf, ucp) = (PCRE2_UTF, PCRE2_UTF | PCRE2_UCP);
        let cases: [(&str, u32, &[u8]); 14] = [
            (r"\G\w", 0, b"ab c"),
            (r"(?<=.)/+", 0, b"a//b///c"),
            (r"(a)|(b)", 0, b"xxbxa"),
            (r"\d+$", 0, b"12 345"),
            (r"^x|y", 0, b"yx\nx"),
            (r"(\w+)\s*=\s*(\w*)", 0, b"a = b; cc=; =d"),
            (r"\p{L}+", utf, "héllo wörld".as_bytes()),
            (r"(?m)^\w+", ucp, "ab\ncé\n日本".as_bytes()),
            (r"[^a]é", utf, "aéxé日é".as_bytes()),
            (r"(?<=é)x", utf, "éxax😀x".as_bytes()),
            (r"\bé\w*", ucp, "a éb éé".as_bytes()),
            (r"\w", utf, b"a\xffb"),
            // A search skips the run of a property after a failed try.
            (r"\p{Ll}+\d", 0, b"abc1 de f2 ghij"),
            (r"\p{L}+\d", utf, "aéiou bçdéfghijklmnop9 x".as_bytes()),
        ];
        for (pattern, compile_options, subject) in cases {
            let native = raw::compile(pattern.as_bytes(), compile_options, None).unwrap();
            let plain = raw::compile(pattern.as_bytes(), compile_options, None).unwrap();
            native.jit().unwrap();
            assert_eq!(native.has_native(), NATIVE, "{pattern}");
            let (mut data, mut whole) = (MatchData::new(32), MatchData::new(32));
            // php-pcre: the matches of one search, which works out what is
            // the same for them once.
            let search = raw::DirectSearch::new(&native, subject, &settings);
            assert_eq!(search.is_some(), NATIVE, "{pattern}");
            let mut searched = MatchData::new(32);
            let (mut direct, mut direct_searched) = (0, 0);
            for start in 0..=subject.len() {
                for options in [0, PCRE2_NOTBOL, PCRE2_ANCHORED, PCRE2_NOTEMPTY_ATSTART] {
                    let at = |code: &Code, data: &mut MatchData| {
                        raw::match_in(code, subject, start, options, &settings, data)
                    };
                    let rc = at(&plain, &mut whole);
                    let alone = raw::match_direct_in(
                        &native, subject, start, options, &settings, &mut data,
                    );
                    direct += usize::from(alone.is_some());
                    let got = alone.unwrap_or_else(|| at(&native, &mut data));
                    let case = format!("{pattern} at {start} with {options:#x}");
                    assert_eq!(got, rc, "{case}");
                    assert_eq!(data.ovector(), whole.ovector(), "{case}");
                    assert_eq!(data.startchar(), whole.startchar(), "{case}");
                    let alone = search.and_then(|s| s.run(start, options, &mut searched));
                    direct_searched += usize::from(alone.is_some());
                    let got = alone.unwrap_or_else(|| at(&native, &mut searched));
                    assert_eq!(got, rc, "{case} in a search");
                    assert_eq!(searched.ovector(), whole.ovector(), "{case} in a search");
                    assert_eq!(
                        searched.startchar(),
                        whole.startchar(),
                        "{case} in a search"
                    );
                }
            }
            assert_eq!(direct_searched, direct, "{pattern}");
            // Once the first match gave the block its buffer, the direct
            // way takes every match, but one at an offset inside a
            // character or before text that is not valid UTF, which the
            // check from the offset finds (the lookbehinds here are in valid
            // subjects).
            let starts = (0..=subject.len())
                .filter(|&at| {
                    compile_options & PCRE2_UTF == 0
                        || subject.get(at).is_none_or(|&cu| cu & 0xc0 != 0x80)
                            && std::str::from_utf8(&subject[at..]).is_ok()
                })
                .count();
            let all = 4 * starts;
            assert!(!NATIVE || direct + 1 >= all, "{pattern}: {direct} of {all}");
            assert!(direct <= all, "{pattern}: {direct} of {all}");
            // A pattern without native code, or a match that the direct
            // way does not take, is left to the whole match.
            assert_eq!(
                raw::match_direct_in(&plain, subject, 0, 0, &settings, &mut whole),
                None
            );
            let partial = PCRE2_PARTIAL_SOFT;
            assert_eq!(
                raw::match_direct_in(&native, subject, 0, partial, &settings, &mut data),
                None,
                "{pattern}"
            );
        }
    }

    /// php-pcre: the matches that a search runs by the short way for plain
    /// ones (`run_plain()` of the direct way) give what the interpreter
    /// gives, at each offset, with the options of PHP's searches and with
    /// limits that stop them.
    #[test]
    fn plain_searches_answer_as_the_interpreter() {
        use pcre2_oxide::raw::{
            self, MatchData, MatchSettings, PCRE2_ANCHORED, PCRE2_DOLLAR_ENDONLY,
            PCRE2_NOTEMPTY_ATSTART, PCRE2_NO_UTF_CHECK,
        };
        let subjects: [&[u8]; 8] = [
            b"",
            b"a",
            b"\n",
            b"ab a1 b22\n",
            b"  key = value ; x",
            b"/a//b///c/",
            b"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxab",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ];
        let patterns: [(&str, u32); 23] = [
            ("^a", 0),
            ("^", 0),
            ("$", 0),
            ("b$", PCRE2_DOLLAR_ENDONLY),
            (r"^\s*(\w+)\s*=\s*(\w*)", 0),
            ("a*", 0),
            ("a*?", 0),
            ("x?$", 0),
            (r"(a)|(b)|(\d)", 0),
            (r"(?<=.)/+", 0),
            (r"\d+$", 0),
            (r"\s+|$", 0),
            (r"\Ga?b", 0),
            ("a+b", 0),
            ("^a+b", 0),
            ("(?:a|b)?1", 0),
            (r"[^a-z0-9_\-]", 0),
            ("ab(c)?", 0),
            (r"^(a)?(b)?", 0),
            (r"\b\w", 0),
            // As many captures as the short way has room for, and one more.
            (r"(a)?(b)?(\n)?(x)?(/)?( )?(1)?(2)?", 0),
            (r"(a)?(b)?(\n)?(x)?(/)?( )?(1)?(2)?(;)?", 0),
            (r"(?:(a)|b)+$", PCRE2_DOLLAR_ENDONLY),
        ];
        let again = PCRE2_NO_UTF_CHECK | PCRE2_NOTEMPTY_ATSTART | PCRE2_ANCHORED;
        let all = [
            0,
            PCRE2_NO_UTF_CHECK,
            PCRE2_ANCHORED,
            PCRE2_NOTEMPTY_ATSTART,
            again,
        ];
        for (pattern, options) in patterns {
            let native = raw::compile(pattern.as_bytes(), options, None).unwrap();
            let plain = raw::compile(pattern.as_bytes(), options, None).unwrap();
            native.jit().unwrap();
            for (pairs, limit) in [32, 2]
                .into_iter()
                .flat_map(|n| [u32::MAX, 0, 1, 2, 3, 5, 12, 40].map(|limit| (n, limit)))
            {
                let (mut data, mut whole) = (MatchData::new(pairs), MatchData::new(pairs));
                let settings = MatchSettings {
                    match_limit: limit,
                    ..MatchSettings::default()
                };
                for subject in subjects {
                    for start in 0..=subject.len() {
                        for options in all {
                            let rc = raw::match_in(
                                &plain, subject, start, options, &settings, &mut whole,
                            );
                            let search = raw::DirectSearch::new(&native, subject, &settings);
                            let got = search
                                .and_then(|s| s.run(start, options, &mut data))
                                .unwrap_or_else(|| {
                                    raw::match_in(
                                        &native, subject, start, options, &settings, &mut data,
                                    )
                                });
                            let case = format!(
                                "{pattern} at {start} of {subject:?}, {options:#x}, {limit}, {pairs} pairs"
                            );
                            assert_eq!(got, rc, "{case}");
                            if rc >= 0 {
                                assert_eq!(data.ovector(), whole.ovector(), "{case}");
                                assert_eq!(data.startchar(), whole.startchar(), "{case}");
                            }
                            assert_eq!(data.mark(&native), None, "{case}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn errors_read_as_text() {
        assert_eq!(
            JitError::Codegen("bad".into()).to_string(),
            "native code failed to compile: bad"
        );
        assert!(!JitError::Unsupported.to_string().is_empty());
        assert!(!JitError::Memory.to_string().is_empty());
    }
}
