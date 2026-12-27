//! The native code against the interpreter on the same pattern.

use std::cell::RefCell;
use std::sync::Arc;

use pcre2_oxide::raw::{
    compile, match_pattern, substitute, Code, CompileContext, MatchContext, MatchData,
    PCRE2_ANCHORED, PCRE2_CASELESS, PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_ERROR_BADOPTION,
    PCRE2_ERROR_INTERNAL, PCRE2_ERROR_TIMEOUT, PCRE2_FIRSTLINE, PCRE2_NOTBOL, PCRE2_NOTEMPTY,
    PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL, PCRE2_NO_AUTO_POSSESS, PCRE2_NO_JIT,
    PCRE2_NO_START_OPTIMIZE, PCRE2_SUBSTITUTE_GLOBAL, PCRE2_USE_OFFSET_LIMIT,
};

use crate::guard::Guard;
use crate::JitExt;

/// Newline conventions, from `PCRE2_NEWLINE_CR` to `PCRE2_NEWLINE_NUL`.
const NEWLINES: std::ops::RangeInclusive<u32> = 1..=6;

fn code(pattern: &[u8], options: u32, newline: u32) -> Code {
    let code = try_code(pattern, options, newline);
    code.unwrap_or_else(|| panic!("{} has no native code", String::from_utf8_lossy(pattern)))
}

/// The pattern with native code, or `None` when its program has an opcode
/// that only the interpreter runs.
fn try_code(pattern: &[u8], options: u32, newline: u32) -> Option<Code> {
    let mut cc = CompileContext::new();
    assert_eq!(cc.set_newline(newline), 0);
    let code = compile(pattern, options, Some(&cc)).unwrap();
    match code.jit() {
        Ok(()) => code.is_jit().then_some(code),
        Err(crate::JitError::Unsupported) => None,
        Err(e) => panic!("{}: {e}", String::from_utf8_lossy(pattern)),
    }
}

/// The return code and the ovector of a match, and the text that the
/// match looked at, as `allusedtext` of pcre2test shows it.
fn run(
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
) -> (i32, String, (usize, usize)) {
    let mut data = MatchData::from_pattern(code);
    let rc = match_pattern(code, subject, offset, options, &mut data, Some(mc));
    let ov = data.ovector();
    let used = (data.leftchar(), data.rightchar());
    let text = if rc > 0 {
        format!("{rc} {:?}", &ov[..2 * rc as usize])
    } else {
        format!("{rc}")
    };
    (rc, text, used)
}

/// Fails when `f` never calls native code, as a test of native code that
/// runs only the interpreter passes by itself.
fn ran<R>(what: &str, f: impl FnOnce() -> R) -> R {
    let calls = || crate::call::probe::ENTRIES.with(|n| n.get());
    let before = calls();
    let result = f();
    assert!(calls() > before, "{what} never ran native code");
    result
}

thread_local! {
    /// The pages without access around the subjects of a test.
    static GUARD: RefCell<Guard> = RefCell::new(Guard::new(1).unwrap());
}

/// Fails when the native code and the interpreter disagree on a subject.
fn same(code: &Code, subject: &[u8], offset: usize, options: u32, mc: &MatchContext, what: &str) {
    GUARD.with_borrow_mut(|guard| same_in(guard, code, subject, offset, options, mc, what));
}

/// `same()` with the pages of `guard`, which has room for the subject.
fn same_in(
    guard: &mut Guard,
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
    what: &str,
) {
    let guarded = guard.fill(subject, false).unwrap();
    let (_, at_start, start_used) = run(code, guarded, offset, options, mc);
    let guarded = guard.fill(subject, true).unwrap();
    let (rc, native, used) = run(code, guarded, offset, options, mc);
    let (_, interp, interp_used) = run(code, subject, offset, options | PCRE2_NO_JIT, mc);
    let case = format!(
        "{what} on {:?} at {offset} with {options:#x}",
        String::from_utf8_lossy(subject)
    );
    // A bad option would make every comparison pass.
    assert!(
        rc != PCRE2_ERROR_BADOPTION && rc != PCRE2_ERROR_INTERNAL,
        "{rc} for {case}"
    );
    assert_eq!(native, interp, "{case}");
    assert_eq!(at_start, interp, "{case}");
    if rc > 0 {
        assert_eq!(start_used, used, "{case}");
        assert!(
            crate::within(used, interp_used),
            "{case} used {used:?} of {interp_used:?}"
        );
    }
}

const SUBJECTS: &[&[u8]] = &[
    b"",
    b"abc",
    b"xabcx",
    b"ABC",
    b"a\nb",
    b"ab\n",
    b"ab\r\n",
    b"ab\r",
    b"\r\nab",
    b"foo bar",
    b"a1 b_2",
    b"cd",
    b"ax bx cx",
    b"a\x85b\x0b",
    b"ab\x00",
    b"\xff\xfeab",
    b"\t\x0c\x0e\x84\x86",
];

const PATTERNS: &[&str] = &[
    "abc",
    "^a.c$",
    r"\bfoo\b",
    "a|b|cd",
    "[a-c]x",
    r"\d\s\w",
    "(?i)ab",
    "[^x]",
    r"a\Bb",
    r"\Aab\z",
    r"\Gab",
    r"ab\Z",
    "ab$",
    "^",
    "$",
    "",
    "a|",
    ".",
    r"\D\S\W",
    "(?s).b",
    r"\Cb",
    "[^a]|^b",
    "(?i)[^b]c",
    r"\B",
    "a*",
    "a+b",
    "a*?b",
    "a{2,3}?c",
    "[ab]*c",
    "[^x]+?x",
    // php-pcre: `^` and `$` of multiline.
    "(?m)^",
    "(?m)$",
    "(?m)^$",
    "(?m)^ab",
    "(?m)b$",
    "(?m)^a.c$",
    "(?m)[^a]$|^b",
    "(?m)$\\s+^",
    "(?m)(?:^|x)b",
    "(?m)a$(?s).",
    "(?i)a{2}b",
    "(?i)a+?B",
    ".*b",
    "(?s).*b",
    ".+?$",
    r"\d+?\s",
    r"\w*\b",
    r"\W{1,2}\w",
    "a++b",
    "x?y",
    r"\C*b",
    r"\C{2}?b",
    "a{0,2}",
    "[a-c]{1,}+",
    "[^b]{2,}?b|c*",
    "(?i)[^a]*a",
    "(a)",
    "(a|b)c",
    "(?:ab|a)c",
    "(a)|(b)",
    "(a*)b",
    "(a|ab)(c|bcd)",
    "(?:a|b)*c",
    "(a|b)+?c",
    "(ab)?c",
    "(?:ab)??c",
    "(a){0}b",
    "((a)|b)+",
    "(a?)*b",
    "(?:x|)*y",
    r"(\w+)\s(\w+)",
    "(?i)(ab)+",
    "^(a|b)*$",
    r"(a)(?:b|c)\b",
    "(?:)+",
    "(a|)+?b",
    "((a)|(b))*?c",
    "(?:(a)|b){2,3}",
];

#[test]
fn characters_repeats_and_anchors_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for newline in NEWLINES {
        for options in [
            0,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_CASELESS,
            PCRE2_ENDANCHORED,
            PCRE2_NO_START_OPTIMIZE,
            PCRE2_NO_AUTO_POSSESS,
        ] {
            // Some patterns match none of the subjects, so the code of
            // each of them need not run.
            ran(&format!("nl {newline} opt {options:#x}"), || {
                for &pattern in PATTERNS {
                    let code = code(pattern.as_bytes(), options, newline);
                    let what = format!("{pattern} nl {newline} opt {options:#x}");
                    for subject in SUBJECTS {
                        for offset in 0..=subject.len() {
                            for moptions in [
                                0,
                                PCRE2_NOTBOL,
                                PCRE2_NOTEOL,
                                PCRE2_NOTEMPTY,
                                PCRE2_NOTEMPTY_ATSTART,
                                PCRE2_ANCHORED,
                            ] {
                                same(&code, subject, offset, moptions, &mc, &what);
                            }
                        }
                    }
                }
            });
        }
    }
}

/// php-pcre: runs of caseless characters compare as words with the case
/// bit of each letter set. Units that differ from a character of the run in
/// that bit alone are not its other case unless both are letters.
#[test]
fn caseless_runs_match_as_in_the_interpreter() {
    const RUNS: &[&str] = &[
        "(?i)ab",
        "(?i)abc:",
        "(?i)plugin name:",
        "(?i)a@b`c",
        "(?i)[x]a@b`c{2}d",
        "(?i)ab1:cd_ef9x",
        "(?i)ab1:cd_ef9xyz",
        "(?i)\\xc0a",
        "(?i)^a\\x7fz\\x1a",
        "(?i)x(ab)c|abd",
        "a(?i)bc(?-i)d",
    ];
    const TEXTS: &[&[u8]] = &[
        b"",
        b"ab",
        b"AB",
        b"abc:",
        b"ABC\x1a",
        b"Plugin Name: x",
        b"PLUGIN NAME:",
        b"plugin\x00name:",
        b"a@b`c",
        b"A`B@C",
        b"a@B`c",
        b"xa@b`ccd",
        b"zAB1:Cd_eF9X",
        b"ab\x111:cd_ef9x",
        b"ab1:cd\x7fef9x",
        b"AB1:CD_EF9XYZ!",
        b"ab1:cd_ef9xY",
        b"\xc0a",
        b"\xe0a",
        b"\xc0A",
        b"A\x7fz\x1a",
        b"a\x5fZ\x3a",
        b"xabc",
        b"xABd abd",
        b"aBCd",
        b"abcD",
    ];
    let mc = MatchContext::new();
    for &pattern in RUNS {
        let code = code(pattern.as_bytes(), 0, 2);
        for subject in TEXTS {
            for offset in 0..=subject.len() {
                for moptions in [0, PCRE2_ANCHORED, PCRE2_NOTEMPTY] {
                    same(&code, subject, offset, moptions, &mc, pattern);
                }
            }
        }
    }
}

#[test]
fn the_limits_stop_the_native_code_where_they_stop_the_interpreter() {
    // The core counts a try that fails at its first characters without
    // the native code, so the subjects let the tries reach later
    // branches.
    for subject in [&b"xxxxxxxxab"[..], b"aaaaaaaaab", b"abababac"] {
        for pattern in [
            "ab",
            "ax|ab",
            "ax|ay|ab",
            "a|b|cd",
            "ab|ac$",
            "a*b",
            "a*?b",
            "[ab]*c",
            "a+?c|a*b",
            ".*c",
            "x*a{2,5}?b",
            "[^c]*?c",
            "(a|b)*c",
            "(?:a|ab)+c",
            "(a)(b)?c",
            "(a*)+?c",
            "((a)|x)*b",
        ] {
            let options = PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS;
            let code = code(pattern.as_bytes(), options, 2);
            ran(pattern, || {
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    // With both, the order of the two checks shows.
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            });
        }
    }
}

// php-pcre: native code for assertions.
/// Assertions of each kind, alone, nested, repeated around and after
/// points that they drop.
const ASSERTIONS: &[&str] = &[
    "(?=a)",
    "(?!a)",
    "(?<=a)b",
    "(?<!a)b",
    r"(?<=.)/+",
    "a(?=b|c)",
    "a(?!b|c)",
    "(?<=ab|c)x",
    "(?<!ab|c)x",
    "(?=a*b)a",
    "(?=(?:a|ab)c)a+",
    "(?!a+b)a",
    "a(?=a*)a*b",
    "(?:a(?=b))+b",
    "(?:(?!b).)*b",
    "(?=a(?!b))..",
    "(?<=a(?=b))b",
    "(?<=(?<!c)a)b",
    "(a)(?=b)(b)",
    "(?=.*b)(?=.*c).*",
    r"\b(?=\w)",
    r"(?<=\d)(?=(?:\d{3})+$)",
    "x(?<=^x)",
    "(?<=^|a)b",
    "(?!)",
    "(?:(?=a)|b)c",
    "(?!(?:a|b)*c)[ab]+",
    "(?:(?!(?:ab)+$)[ab])+",
    "(?=(?:ab?)+$)a.*",
    "(?:(?<=a|b)b|(?=a+?b)a)+",
    "a+(?<!aa)|b(?!$|a)",
    "(?:(a)(?=b|$)|b(?!b))*c?",
    "a|(?!)|b",
];

#[test]
fn assertions_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    let subjects: &[&[u8]] = &[
        b"", b"a", b"ab", b"ba", b"aab", b"abc", b"cab", b"xab", b"/a//b/", b"aaab", b"a
b",
        b"1234567", b"b", b"x", b"abab", b"cb",
    ];
    for newline in [2, 3] {
        for options in [
            0,
            PCRE2_CASELESS,
            PCRE2_NO_START_OPTIMIZE,
            PCRE2_NO_AUTO_POSSESS,
        ] {
            ran(&format!("nl {newline} opt {options:#x}"), || {
                for &pattern in ASSERTIONS {
                    let code = code(pattern.as_bytes(), options, newline);
                    let what = format!("{pattern} nl {newline} opt {options:#x}");
                    for subject in subjects {
                        for offset in 0..=subject.len() {
                            for moptions in [0, PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_ANCHORED] {
                                same(&code, subject, offset, moptions, &mc, &what);
                            }
                        }
                    }
                }
            });
        }
    }
    // A capture inside a condition stays on the interpreter.
    assert!(try_code(b"(?(?=(a))a|b)", 0, 2).is_none());
}

#[test]
fn the_limits_stop_assertions_where_they_stop_the_interpreter() {
    for subject in [&b"aaaaaaaab"[..], b"abababac", b"xaxbxc"] {
        for pattern in [
            "(?=a*b)a",
            "(?!a*c)a",
            "(?:(?=a|b)[ab])*c",
            "(?<=a|b)(?:a|b)*c",
            "(?=(?:a|b)*)a*c",
            "(?!(?:x|a)b)(?:a|b)+c",
            "(?!(?:a|b)*c)[ab]+",
            "(?:(?!(?:ab)+c)[abx])+c",
            "(?:(?=ab|a)a|b)*c",
        ] {
            let options = PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS;
            let code = code(pattern.as_bytes(), options, 2);
            ran(pattern, || {
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_heap_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            });
        }
    }
}

// php-pcre: native code for atomic, possessive and conditional groups.
/// Groups that nothing goes back into, and conditional ones, alone, nested,
/// and in and around repeated groups, with captures to put back.
const CUTS: &[&str] = &[
    "(?>a|ab)c",
    "(?>a+)b",
    "(?>(?:a|b)*)c|ab",
    "(?=(a))ab|(?=(b))(?!(b)a).",
    "(?:(?=(a|b)(b)?)[ab])+c?",
    "(?:(?>(a)|b))+c",
    "(?:(?>(a)|(b))c?)+b",
    "(?>(a+)(b)?)c|(a)",
    "x?(?>a*b|a)?c",
    "(?:a|b)*+c",
    "(?:a|b)++$",
    "(?:a|b)++b|a",
    "(a|b)*+c?",
    "(a(b)?)++(?:c|$)|ab",
    "(?:(a)|(b)c)*+b",
    "(?:(?:ab?)*+c|a)+",
    "(?:a?)*+b",
    "(a?)++b",
    "(?:(?!c).)*+c",
    "(?:[^bc]+|b+(?=b)|(?!bc).)*+",
    "(?:(?:a|ab)*?b)*+c",
    "(?:a|b){2,}+c",
    "(?:ab)?+b",
    "(?(?=a)ab|b)",
    "(?(?!a)b|ab?)c",
    "(?:(?(?<=a)b|a))+",
    "(?(?<!a|b)[ab])c?",
    "(a)?(?(1)b|c)",
    "(?:(a)|b)*(?(1)c|b)",
    "(?:(a)?(?(1)b|c))+",
    "(?(1)a|b)(b)?",
    "(?(1)a|(b))++c?",
    "(?(?=(?:a|b)*c)a|b(?=a))(?:a|b)*",
    "(<(?(?=!--)!(?:-(?!->)[^-]*+)*+(?:-->)?|[^>]*>?))",
    "a(?(?=b)b|(?(?=c)c+|a))$",
    "(a)?(?(1)b)??c",
    r"(a|b)\1",
    r"(a+)b?\1(?:c|$)",
    r"(?:(a|b)(?:\1)?+c?)+",
    r"\1(a)|(b)\2",
    r"(?:(a)|b\1)+",
    r"(?:(ab?)(?!\1).)+",
    r"((a)|b)*?\2c?",
    r"(?>(a+))\1",
    r"(a*)\1b",
    "(?:a|ab)*?c",
    "(a|b)*?(?:c|$)",
    "(?:(a)|(b)c?)+?b",
    "(?:a?b?)*?c",
    "(?:(?:(a)|b)*?c)+",
    "(?:(?:ab)??a)+?b",
    "(a(b)??)+c",
    // The call of a group, which native code leaves to the interpreter.
    r"\b(?:ab|b|ca)(\[(?:[^\[\]]|(?1))*\])",
    r"(a(?:b|(?1))*c)|ab",
    r"(?:a|b)(?:c|(?R))?",
    r"(a|b(?1)?c)+b",
    r"(?:(?>a(b|c(?1))?)|b)++(?:c|$)",
    r"(\((?:[^()]|(?1))*+\))+",
    r"(?:b|(a(?:(?1)|b)?))c",
    r"\[(a|b)(?![\w-])[^\]\/]*(?:\/(?!\])[^\]\/]*)*?(?:\/\]|\](?:[^\[]*+(?:\[(?!\/\1\])[^\[]*+)*+\[\/\1\])?)",
];

#[test]
fn groups_without_a_way_back_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    let subjects: &[&[u8]] = &[
        b"",
        b"a",
        b"b",
        b"ab",
        b"ac",
        b"ba",
        b"aab",
        b"abc",
        b"abab",
        b"ababc",
        b"bbabc",
        b"aabb",
        b"acbcb",
        b"cab",
        b"abcabcab",
        b"aaaa",
        b"<!-- a - b --> <a b>",
        b"<!-",
        b"xabbbc",
        b"abAB",
        b"aaBbaA",
        b"[a b/c]b[x][/a]",
        b"[b /]",
        b"[a][b][/a",
        b"ab[a[b]]c[a",
        b"aabccb",
        b"((a)b)((c)b",
    ];
    for options in [
        0,
        PCRE2_CASELESS,
        PCRE2_NO_START_OPTIMIZE,
        PCRE2_NO_AUTO_POSSESS,
    ] {
        for &pattern in CUTS {
            // Without the optimizations of the start no search takes the
            // direct way, the only one of the code of these groups.
            let Some(code) = try_code(pattern.as_bytes(), options, 2) else {
                assert_eq!(options, PCRE2_NO_START_OPTIMIZE, "{pattern}");
                continue;
            };
            for subject in subjects {
                for offset in 0..=subject.len() {
                    for moptions in [0, PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_ANCHORED] {
                        same(&code, subject, offset, moptions, &mc, pattern);
                    }
                }
            }
        }
    }
}

#[test]
fn the_limits_stop_groups_without_a_way_back_where_they_stop_the_interpreter() {
    for &pattern in CUTS {
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        for subject in [&b"aaaaaaaab"[..], b"abababacb", b"abbacb<!--a-b"] {
            for limit in 0..40 {
                let mut limits = [(); 3].map(|()| MatchContext::new());
                limits[0].set_match_limit(limit);
                limits[1].set_depth_limit(limit);
                limits[2].set_heap_limit(limit);
                for mc in &limits {
                    same(&code, subject, 0, 0, mc, pattern);
                }
            }
        }
    }
}

/// Patterns whose tries fail at many starts in the native code, with each
/// kind of first code units, a minimum length and a required code unit.
const LATE: &[&str] = &[
    r"\w+\d",
    r"[a-c]+\d",
    r"(a|b)+\d",
    "a[a-c]*9",
    "(?i)a[a-c]*9",
    r"(?:a|bc)+\d|xyz",
    r"\b[a-c]+\b9",
    r"\w*?9",
    "(?s).+?9$",
    "(a)?(b)?[a-c]9",
    r"[a-c]{2}\d",
    r"\w*",
    r"[a-c]*$",
    r"\G[a-c]+9",
    "[^a]*9",
    r"\s*9",
    r"[a-c]+9|\d+z",
    "[ab]*c|z",
    r"[a-c]+\d|z+",
];

const LATE_SUBJECTS: &[&[u8]] = &[
    b"abcabc abcabc9",
    b"abc\nabc9",
    b"abc\r\nabc\r\n9",
    b"\r\n\r\n9 abc9",
    b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzabca zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzAbc9",
    b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    b"9 abcab",
    b"abca9bca",
    b"\xff\xffabc\xff9",
];

/// Whether the code of `code` runs by the short call, without a stack.
fn stackless(code: &Code) -> bool {
    use pcre2_oxide::raw::internal::Program;
    let program = Program::build(&code.real_code()).unwrap();
    let convention = u32::from(code.real_code().header.newline_convention);
    let newline = super::Newline::of_convention(convention).unwrap();
    let tables = &code.real_code().tables[..];
    let single = code.real_code().header.overall_options & PCRE2_ANCHORED != 0;
    super::second(
        crate::codegen::isa().unwrap(),
        &program,
        newline,
        tables,
        single,
    )
    .is_some_and(|two| two.needs.stackless)
}

#[test]
fn code_without_a_stack_matches_as_in_the_interpreter() {
    // The short call gives the code only the captures and the subject, and
    // the core finds the starts, the limits and the result around it.
    // Patterns that match the empty string show the options of an empty
    // match, and those with options of their own show that they reach the
    // code.
    const SHORT: &[(&str, u32)] = &[
        ("ab", 0),
        ("a|b|cd", 0),
        ("^ab", 0),
        ("ab$", 0),
        ("ab$", PCRE2_DOLLAR_ENDONLY),
        ("b", PCRE2_ENDANCHORED),
        (r"\bab\b", 0),
        ("a.c", 0),
        ("[ab]c", 0),
        ("a(b)c", 0),
        ("(a)|(b)", 0),
        ("(a)(b)(c)(d)(e)(f)(g)", 0),
        ("(a)(b)(c)(d)(e)(f)(g)(h)", 0),
        (r"\d+-\w", 0),
        ("x*ab", 0),
        (".*c", 0),
        ("a?", 0),
        ("x*", 0),
        ("(a)?$", 0),
        // php-pcre: assertions, which leave nothing on the stack.
        ("(?<=.)b+", 0),
        ("(?<!a|b)[ac]", 0),
        ("a(?=b)", 0),
        ("a(?!b|c)", 0),
        ("(a)(?=.*c)(b)?", 0),
        ("(?=.*?b)(?!b)[^d]*", 0),
        // php-pcre: groups that nothing goes back into.
        ("(?>a|b)c?", 0),
        ("(?:a|b)*+c", 0),
        ("(?:(a)|b)*+(?!d)", 0),
        ("(?(?=a)a|c)[bd]", 0),
    ];
    for &(pattern, compiled) in SHORT {
        let code = code(pattern.as_bytes(), compiled, 2);
        assert!(stackless(&code), "{pattern}");
        for subject in SUBJECTS.iter().chain([&&b"xab xcd ab-a1-b"[..]]) {
            for offset in 0..=subject.len().min(3) {
                for options in [
                    0,
                    PCRE2_NOTBOL,
                    PCRE2_NOTEOL,
                    PCRE2_NOTEMPTY,
                    PCRE2_NOTEMPTY_ATSTART,
                    PCRE2_ANCHORED,
                    PCRE2_ENDANCHORED,
                ] {
                    same(
                        &code,
                        subject,
                        offset,
                        options,
                        &MatchContext::new(),
                        pattern,
                    );
                }
            }
            for limit in 0..6 {
                let mut mc = MatchContext::new();
                mc.set_match_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
                let mut mc = MatchContext::new();
                mc.set_depth_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
            }
        }
        // The short call leaves the buffer of the frames alone, as the
        // interpreter does on a match that stays shallow, and a small
        // buffer sends the match the full way.
        for mut data in [MatchData::from_pattern(&code), MatchData::new(1)] {
            let mut interp = MatchData::new(data.ovector().len() as u32 / 2);
            for subject in [&b"xxab"[..], b"cd", b"zz"] {
                let a = match_pattern(&code, subject, 0, 0, &mut data, None);
                let b = match_pattern(&code, subject, 0, PCRE2_NO_JIT, &mut interp, None);
                assert_eq!(a, b, "{pattern}");
                assert_eq!(data.ovector(), interp.ovector(), "{pattern}");
                assert_eq!(
                    data.heapframes_size(),
                    interp.heapframes_size(),
                    "{pattern}"
                );
            }
        }
    }
    // Code that backtracks keeps the full call.
    for pattern in ["(?:a|ab)+c", "(a*)+?c"] {
        let code = code(pattern.as_bytes(), PCRE2_NO_AUTO_POSSESS, 2);
        assert!(!stackless(&code), "{pattern}");
    }
}

/// Fails when a match of `code` in `data` and one of the interpreter in
/// `interp` leave other results or buffers. The slots that a match leaves
/// alone show in the values from before it.
fn same_data(
    code: &Code,
    subject: &[u8],
    offset: usize,
    options: u32,
    mc: &MatchContext,
    [data, interp]: &mut [MatchData; 2],
    what: &str,
) {
    const STALE: usize = 7777;
    let mut results =
        [(&mut *data, options), (interp, options | PCRE2_NO_JIT)].map(|(data, options)| {
            data.fill_ovector(STALE);
            let rc = match_pattern(code, subject, offset, options, data, Some(mc));
            (
                rc,
                data.ovector().to_vec(),
                data.startchar(),
                data.heapframes_size(),
            )
        });
    if results[0].0 <= 0 {
        // Only a match tells its start.
        results[0].2 = results[1].2;
    }
    let text = String::from_utf8_lossy(&subject[..subject.len().min(60)]);
    assert_eq!(
        results[0],
        results[1],
        "{what} on {text:?} of {} at {offset} with {options:#x}",
        subject.len()
    );
}

/// Patterns whose code has a stack, some with a code unit that every match
/// must have and some that match the empty string.
const DEEP: &[(&str, u32)] = &[
    ("(a|b|ab)*c", 0),
    ("(?:x[a-z])+y", 0),
    ("(x[a-z]+)+y", 0),
    ("(?:a|b)*", PCRE2_NO_AUTO_POSSESS),
    ("(?:(a)|b)+c", 0),
    ("(?:[xz][a-z]+)+Y", PCRE2_CASELESS),
    ("(?:a|ab)+$", 0),
    ("(?:a|ab)*?(?:b|$)", 0),
    // php-pcre: assertions in a repeated group, and a repeated group in one.
    ("(?:a(?=b)|(?<=a)b)+c", 0),
    ("(?:(?!ba?c).)*c", 0),
    ("(?:(?!(?:ab)+c)[ab])*c", 0),
    ("(?!(?:a|b)+$)(?:(a)|b)*", 0),
    // php-pcre: groups that nothing goes back into, whose words stay.
    ("(?>(?:a|b)*)c", 0),
    ("(?=(?:a|b)*c)(?:(a)|b)+", 0),
    ("(?:(?>(a)|b)(?=(?:ab)*))+c", 0),
    ("(?:(?:x|a|b)*?b)*+c?", 0),
    ("(?:(a)?(?(1)b|c))+$", 0),
    // php-pcre: lazy groups and back references.
    ("(?:a|ab)*?c", 0),
    ("(?:x|(a)(b)?)+?$", 0),
    (r"(?:(a|b)(?:\1|b)?)+c", 0),
    ("(?:(?:ab)??(?:x|a|b))*c", 0),
];

#[test]
fn code_with_a_stack_matches_as_in_the_interpreter() {
    let mut subjects = [
        &b""[..],
        b"a",
        b"abc",
        b"cab",
        b"..xaby..",
        b"xabx",
        b"..xab",
    ]
    .map(<[u8]>::to_vec)
    .to_vec();
    subjects.push(b"ab".repeat(12));
    subjects.push([b"ab".repeat(12), b"c".to_vec()].concat());
    // The code unit that a match must have at both sides of 16 bytes from
    // the end, where the wide search stops.
    for after in [14, 15, 16] {
        subjects.push([&[b'.'; 20][..], b"xqy", &vec![b'.'; after]].concat());
    }
    for &(pattern, compiled) in DEEP {
        let code = code(pattern.as_bytes(), compiled, 2);
        assert!(!stackless(&code), "{pattern}");
        for subject in &subjects {
            for options in [
                0,
                PCRE2_NOTBOL,
                PCRE2_NOTEOL,
                PCRE2_NOTEMPTY,
                PCRE2_NOTEMPTY_ATSTART,
                PCRE2_ANCHORED,
                PCRE2_ENDANCHORED,
            ] {
                for limit in [0, 1, 2, 3, 10, 10_000_000] {
                    let mut limits = [MatchContext::new(), MatchContext::new()];
                    limits[0].set_match_limit(limit);
                    limits[1].set_depth_limit(limit);
                    for mc in &limits {
                        same(&code, subject, 0, options, mc, pattern);
                        // A small ovector has no room for the captures.
                        for pairs in 1..=2 {
                            let mut data = [MatchData::new(pairs), MatchData::new(pairs)];
                            for offset in [0, subject.len() / 2, subject.len()] {
                                same_data(&code, subject, offset, options, mc, &mut data, pattern);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_stack_that_runs_out_grows_the_buffer_as_in_the_interpreter() {
    // One match data for all the subjects, so that a later match meets the
    // buffer that an earlier one left.
    for &(pattern, compiled) in DEEP {
        let code = code(pattern.as_bytes(), compiled, 2);
        let mut data = [
            MatchData::from_pattern(&code),
            MatchData::from_pattern(&code),
        ];
        for count in [3, 40, 90, 200, 600, 300, 5] {
            for unit in [&b"ab"[..], b"xa"] {
                for end in [&b""[..], b"c", b"y"] {
                    let subject = [&b".."[..], &unit.repeat(count), end].concat();
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(2_000);
                    same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
                    mc.set_heap_limit(30);
                    same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
                }
            }
        }
    }
}

#[test]
fn a_far_code_unit_is_not_looked_for_as_in_the_interpreter() {
    // `REQ_CU_MAX` times 1000. A subject of this length is not searched for
    // the code unit that a match must have, so the first try meets the
    // limit, and in a shorter one there is no try.
    const FAR: usize = 5_000_000;
    let mut mc = MatchContext::new();
    mc.set_match_limit(2);
    for pattern in ["x[a-z]+y", "(?:x[a-z])+y"] {
        let code = code(pattern.as_bytes(), 0, 2);
        let mut subject = b"xaxaxa".to_vec();
        let mut data = [
            MatchData::from_pattern(&code),
            MatchData::from_pattern(&code),
        ];
        for len in [FAR - 1, FAR, FAR + 1] {
            subject.resize(len, b'.');
            same_data(&code, &subject, 0, 0, &mc, &mut data, pattern);
            same_data(&code, &subject, 1, 0, &mc, &mut data, pattern);
        }
    }
}

#[test]
fn the_starts_after_a_failed_try_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for pattern in LATE {
        for options in [
            0,
            PCRE2_NO_START_OPTIMIZE,
            PCRE2_FIRSTLINE,
            PCRE2_FIRSTLINE | PCRE2_NO_START_OPTIMIZE,
            PCRE2_CASELESS,
            PCRE2_ANCHORED,
        ] {
            for newline in NEWLINES {
                let code = code(pattern.as_bytes(), options, newline);
                for subject in LATE_SUBJECTS {
                    for offset in [0, 1, 4, subject.len() - 1, subject.len()] {
                        for moptions in [
                            0,
                            PCRE2_NOTEMPTY,
                            PCRE2_NOTEMPTY_ATSTART,
                            PCRE2_ANCHORED,
                            PCRE2_ENDANCHORED,
                        ] {
                            let what = format!("{pattern} nl {newline} opt {options:#x}");
                            same(&code, subject, offset, moptions, &mc, &what);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_offset_limit_stops_the_starts_of_the_native_code() {
    // A match with an offset limit takes the full way, which runs only the
    // code of the first scheme. CRLF newlines give a pattern that code.
    for pattern in LATE {
        for options in [0, PCRE2_NO_START_OPTIMIZE] {
            let code = code(pattern.as_bytes(), options | PCRE2_USE_OFFSET_LIMIT, 3);
            ran(pattern, || {
                for subject in LATE_SUBJECTS {
                    for limit in 0..=subject.len() {
                        let mut mc = MatchContext::new();
                        mc.set_offset_limit(limit);
                        same(&code, subject, 0, 0, &mc, pattern);
                    }
                }
            });
        }
    }
}

#[test]
fn each_start_of_the_native_code_has_the_whole_limits() {
    // The last tries take the most steps, so a limit stops a late one.
    for subject in [&b"a b ab c abc abcabcabc"[..], b"a ab abcabc9 abcabcabcabc"] {
        for pattern in LATE {
            for options in [0, PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS] {
                let code = code(pattern.as_bytes(), options, 2);
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
            }
        }
    }
}

#[test]
fn long_subjects_grow_the_buffer_as_in_the_interpreter() {
    // Each step of these patterns leaves points and the old values of
    // captures, so the buffer grows on both and the heap limit stops it.
    let mut subject = b"ab".repeat(2000);
    subject.extend_from_slice(b"x");
    for pattern in [
        "(a)*x",
        "(?:(a)|b)*x",
        "((a)(b))*x",
        "(?:(a)(b)?)+?x",
        "(a|b)*+y",
        "(?:a.?b)*x",
        "(?:a.{0,3}b)*x",
    ] {
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        for heap in [0, 1, 2, 5, 20, 100, 1000, u32::MAX] {
            let mut mc = MatchContext::new();
            mc.set_heap_limit(heap);
            same(&code, &subject, 0, 0, &mc, pattern);
        }
        for depth in [1, 10, 1000, 3000, 5000] {
            let mut mc = MatchContext::new();
            mc.set_depth_limit(depth);
            same(&code, &subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn one_match_data_keeps_its_buffer_and_its_answers_as_in_the_interpreter() {
    // The buffer of frames stays in the match data, and the heap limit is
    // checked only when it grows (`pcre2_match.c`, heap limit). So each
    // match of native code leaves the buffer as the interpreter leaves it,
    // and a later match with a low limit finds what the interpreter finds.
    const DEEP: &[&str] = &[
        r"(?:[a-c][a-c])+\d",
        r"(\w)+\d",
        r"^(\w)+x",
        r"(?:a|b|c)+7",
        r"(a|bc|b|c)+ ",
        r"^(?:a+b?|c)+1",
        r"((a|b)|(c))+x",
        r"(?:(a)|(b)|(c))+",
        r"^(?:\w\w?)+?x",
        r"^(a|b|c)+?1",
        r"^(?:(\w)(\w))*\w\d",
        r"(?:\w{2}){2,}\d",
    ];
    // Nested groups need a fixed depth of frames that can pass the depth
    // where the first buffer grows.
    let nested: Vec<String> = [10, 20, 26, 30, 36]
        .iter()
        .map(|&n| format!("{}a{}", "(".repeat(n), ")".repeat(n)))
        .collect();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for pattern in DEEP
        .iter()
        .copied()
        .chain(nested.iter().map(String::as_str))
    {
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        let mut native = MatchData::from_pattern(&code);
        let mut interp = MatchData::from_pattern(&code);
        for _ in 0..16 {
            // A new block of match data starts with a small buffer.
            if rng.next().is_multiple_of(4) {
                native = MatchData::new(1);
                interp = MatchData::new(1);
            }
            let length = rng.next() % 600;
            let mut subject: Vec<u8> = (0..length).map(|_| *rng.pick(b"abc")).collect();
            if rng.next().is_multiple_of(2) {
                subject.push(*rng.pick(b"17x "));
            }
            let mut mc = MatchContext::new();
            if rng.next().is_multiple_of(2) {
                mc.set_heap_limit((rng.next() % 100) as u32);
            }
            let a = match_pattern(&code, &subject, 0, 0, &mut native, Some(&mc));
            let b = match_pattern(&code, &subject, 0, PCRE2_NO_JIT, &mut interp, Some(&mc));
            let case = format!(
                "{pattern} on {} units with heap {}",
                subject.len(),
                mc.heap_limit()
            );
            assert_eq!(a, b, "{case}");
            if a > 0 {
                assert_eq!(native.ovector(), interp.ovector(), "{case}");
            }
            assert_eq!(native.heapframes_size(), interp.heapframes_size(), "{case}");
        }
    }
}

#[test]
fn the_budget_of_work_the_stop_and_the_failure_memory_count_as_in_the_interpreter() {
    let subjects = [&b"abcabc abcabc9"[..], &b"ab".repeat(300), b"(a|a)"];
    let mut patterns = LATE.to_vec();
    patterns.extend(["(?:a|a)+b", "(?:a|b)*c"]);
    for pattern in patterns {
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        for subject in subjects.iter().copied() {
            for limit in [0, 1, 5, 40, 1000] {
                let mut mc = MatchContext::new();
                mc.set_work_limit(limit);
                same(&code, subject, 0, 0, &mc, pattern);
            }
            for rc in [0, PCRE2_ERROR_TIMEOUT] {
                let mut mc = MatchContext::new();
                mc.set_interrupt(Some(Arc::new(move || rc)));
                same(&code, subject, 0, 0, &mc, pattern);
            }
            let mut mc = MatchContext::new();
            mc.set_failure_memory(1024);
            same(&code, subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn a_long_run_at_the_start_is_skipped_as_in_the_interpreter() {
    // A try at each start of the run would take time that grows with the
    // square of its length.
    let run = b"a".repeat(100_000);
    let mut guard = Guard::new(run.len() + 2).unwrap();
    let mc = MatchContext::new();
    for pattern in [r"[a-z]+\d", r"\w+\d", "a+b", "(?:a|b)+9"] {
        let code = code(pattern.as_bytes(), 0, 2);
        for tail in [&b""[..], b" 1", b"b"] {
            let subject = [&run[..], tail].concat();
            same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
        }
    }
}

#[test]
fn a_test_of_the_place_before_a_leading_run_keeps_the_matches() {
    // The native code skips the run after a failed try, also when the run
    // has characters of both kinds around a word boundary.
    let mut guard = Guard::new(64).unwrap();
    let mc = MatchContext::new();
    let patterns = [
        r"\b\w+\d",
        r"\B\w+\d",
        r"\b[a ]+1",
        r"\B[a ]*b|\d",
        r"\b\B\w+x|y",
        r"\b\w+x|\Wy",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        for head in [&b""[..], b" ", b"a ", b" a"] {
            for tail in [&b""[..], b" 1", b"b", b"1", b" a1", b"a b", b"x", b" y"] {
                let subject = [head, b"aa a aaa", tail].concat();
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn the_search_by_two_units_finds_each_start() {
    // The wide search looks at the unit after each first one too, up to
    // the end of the subject.
    let mut guard = Guard::new(128).unwrap();
    let mc = MatchContext::new();
    let patterns = ["zebra|giraffe|elephant", "(?i)ab|cd", "ab+c|x[yz]", "ab|ba"];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        for found in [
            &b"zebra"[..],
            b"elephant",
            b"AB",
            b"cD",
            b"abbbc",
            b"xz",
            b"ba",
        ] {
            for at in (0..=60).step_by(7).chain(60..=64) {
                let mut subject = b"eeaeceaxeazeb".repeat(5)[..at].to_vec();
                subject.extend_from_slice(found);
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
                subject.push(b'e');
                same_in(&mut guard, &code, &subject, 0, 0, &mc, pattern);
            }
        }
    }
}

#[test]
fn a_repeat_gives_back_to_the_item_after_it_under_each_limit() {
    // The give-back passes the characters where the item after the repeat
    // fails, and counts each one as the interpreter counts its frame.
    let patterns = [
        r"\w+\d",
        "[a-c]*b",
        "(?s).*b",
        "x[^y]{2,}b",
        "a+(?i)B",
        r"(?s)\w+.",
        r"\w+\d|c",
    ];
    let subjects = [
        &b"abcabc1"[..],
        b"aaab",
        b"xabcbcb",
        b"xab1ab",
        b"aaaaAaaaab",
        b"cccccc",
        b"",
        b"1",
    ];
    for pattern in patterns {
        let code = code(pattern.as_bytes(), 0, 2);
        ran(pattern, || {
            for subject in subjects {
                for limit in 0..24 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject, 0, 0, &mc, pattern);
                }
                same(&code, subject, 0, 0, &MatchContext::new(), pattern);
            }
        });
    }
}

#[test]
fn substitutions_match_as_in_the_interpreter() {
    let mc = MatchContext::new();
    for pattern in LATE.iter().chain(PATTERNS) {
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        for subject in LATE_SUBJECTS.iter().chain(SUBJECTS) {
            let replace = |options| {
                let mut buffer = [0; 512];
                let mut length = buffer.len();
                let rc = substitute(
                    &code,
                    subject,
                    0,
                    options | PCRE2_SUBSTITUTE_GLOBAL,
                    None,
                    Some(&mc),
                    b"<$0>",
                    &mut buffer,
                    &mut length,
                );
                (rc, buffer[..length.min(buffer.len())].to_vec())
            };
            assert_eq!(replace(0), replace(PCRE2_NO_JIT), "{pattern}");
        }
    }
}

/// php-pcre: a search under no limit or under a small one of each kind.
fn some_limit(rng: &mut Rng) -> MatchContext {
    let mut mc = MatchContext::new();
    let limit = (rng.next() % 24) as u32;
    match rng.next() % 6 {
        0 => mc.set_match_limit(limit),
        1 => mc.set_depth_limit(limit),
        2 => mc.set_heap_limit(limit),
        _ => 0,
    };
    mc
}

/// A small generator of patterns from the covered constructs, with a
/// fixed seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() % items.len() as u64) as usize]
    }
}

#[test]
fn random_patterns_match_as_in_the_interpreter() {
    const ATOMS: &[&str] = &[
        "a", "b", "(?i)a", "[ab]", "[^a]", ".", r"\d", r"\w", r"\s", r"\W", r"\b", r"\B", "^", "$",
        r"\A", r"\z", r"\Z", r"\G", "\n", "\r",
    ];
    const QUANTIFIERS: &[&str] = &[
        "*", "+", "?", "*?", "+?", "??", "*+", "++", "{2}", "{1,3}", "{2,}?", "{0,2}+",
    ];
    const UNITS: &[u8] = b"abAB1 _\n\r\x85-";
    /// A sequence of atoms, branches and groups, nested up to `depth`.
    fn sequence(rng: &mut Rng, depth: u32) -> String {
        let mut pattern = String::new();
        for k in 0..1 + rng.next() % 4 {
            if k > 0 && rng.next().is_multiple_of(5) {
                pattern.push('|');
            }
            let atom = if depth > 0 && rng.next().is_multiple_of(3) {
                let open = *rng.pick(&["(", "(?:"]);
                let mut group = format!("{open}{}", sequence(rng, depth - 1));
                if rng.next().is_multiple_of(3) {
                    group.push('|');
                    group.push_str(&sequence(rng, depth - 1));
                }
                group.push(')');
                group
            } else {
                rng.pick(ATOMS).to_string()
            };
            // A quantifier after an assertion is an error.
            let assertion = ["^", "$", r"\b", r"\B", r"\A", r"\z", r"\Z", r"\G"].contains(&&*atom);
            pattern.push_str(&atom);
            if !assertion && rng.next().is_multiple_of(2) {
                pattern.push_str(rng.pick(QUANTIFIERS));
            }
        }
        pattern
    }

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mc = MatchContext::new();
    let mut jitted = 0;
    for _ in 0..2000 {
        let pattern = sequence(&mut rng, 2);
        let newline = 1 + (rng.next() % 6) as u32;
        let options = *rng.pick(&[
            0,
            PCRE2_DOLLAR_ENDONLY,
            PCRE2_CASELESS,
            PCRE2_NO_AUTO_POSSESS,
        ]);
        let Some(code) = try_code(pattern.as_bytes(), options, newline) else {
            continue;
        };
        jitted += 1;
        for _ in 0..20 {
            let subject: Vec<u8> = (0..rng.next() % 10).map(|_| *rng.pick(UNITS)).collect();
            let offset = (rng.next() % (subject.len() as u64 + 1)) as usize;
            let moptions = *rng.pick(&[0, PCRE2_NOTBOL, PCRE2_NOTEOL, PCRE2_NOTEMPTY]);
            let what = format!("{pattern:?} nl {newline} opt {options:#x}");
            same(&code, &subject, offset, moptions, &mc, &what);
        }
    }
    // Possessive groups stay on the interpreter.
    assert!(jitted > 1500, "only {jitted} patterns have native code");
}

// php-pcre: native code for assertions.
#[test]
fn random_assertions_match_as_in_the_interpreter() {
    /// Pieces of a fixed length, for a lookbehind.
    const FIXED: &[&str] = &[
        "a", "b", ".", "[ab]", r"\d", r"\w", r"\b", "^", "$", "(?:a|b)",
    ];
    const ATOMS: &[&str] = &[
        "a", "b", ".", "[ab]", r"\w", "a*", "b+?", "[ab]*+", r"\b", "$",
    ];
    const UNITS: &[u8] = b"ab1 \n";
    /// Where a group outside a lookbehind ends.
    const ENDS: &[&str] = &[")", ")*", ")+", ")?", "){2}", ")*?"];
    /// A sequence of pieces with assertions, nested up to `depth`.
    fn sequence(rng: &mut Rng, depth: u32, fixed: bool) -> String {
        let mut pattern = String::new();
        for _ in 0..rng.next() % 4 {
            if depth > 0 && rng.next().is_multiple_of(3) {
                let kind = *rng.pick(&["(?=", "(?!", "(?<=", "(?<!"]);
                let behind = kind.starts_with("(?<");
                pattern.push_str(kind);
                pattern.push_str(&sequence(rng, depth - 1, behind));
                if rng.next().is_multiple_of(3) {
                    pattern.push('|');
                    pattern.push_str(&sequence(rng, depth - 1, behind));
                }
                pattern.push(')');
            } else if depth > 0 && !fixed && rng.next().is_multiple_of(4) {
                pattern.push_str("(?:");
                pattern.push_str(&sequence(rng, depth - 1, false));
                if rng.next().is_multiple_of(3) {
                    pattern.push('|');
                    pattern.push_str(&sequence(rng, depth - 1, false));
                }
                pattern.push_str(rng.pick(ENDS));
            } else if fixed {
                pattern.push_str(rng.pick(FIXED));
            } else {
                pattern.push_str(rng.pick(ATOMS));
            }
        }
        pattern
    }

    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut jitted = 0;
    for _ in 0..2000 {
        let mut pattern = sequence(&mut rng, 3, false);
        if rng.next().is_multiple_of(4) {
            pattern.push('|');
            pattern.push_str(&sequence(&mut rng, 2, false));
        }
        let Some(code) = try_code(pattern.as_bytes(), 0, 2) else {
            continue;
        };
        jitted += 1;
        for _ in 0..20 {
            let subject: Vec<u8> = (0..rng.next() % 8).map(|_| *rng.pick(UNITS)).collect();
            let offset = (rng.next() % (subject.len() as u64 + 1)) as usize;
            let moptions = *rng.pick(&[0, PCRE2_NOTBOL, PCRE2_NOTEMPTY]);
            let mc = some_limit(&mut rng);
            same(
                &code,
                &subject,
                offset,
                moptions,
                &mc,
                &format!("{pattern:?}"),
            );
        }
    }
    assert!(jitted > 1500, "only {jitted} patterns have native code");
}

// php-pcre: native code for groups that nothing goes back into.
#[test]
fn random_groups_match_as_in_the_interpreter() {
    const ATOMS: &[&str] = &[
        "a", "b", ".", "[ab]", r"\w", "a*", "b+?", "a+", "[ab]*+", r"\b", "$", "ab", r"\1", r"\2",
        "(?1)",
    ];
    const OPENS: &[&str] = &[
        "(", "(", "(?:", "(?:", "(?>", "(?=", "(?!", "(?(1)", "(?(?=a)", "(?(?!a.)", "(?(?<=b)",
    ];
    const ENDS: &[&str] = &[
        "", "", "", "*", "+", "?", "*+", "*+", "++", "?+", "*?", "+?", "??", "{2}", "{1,3}+",
    ];
    const UNITS: &[u8] = b"abab1 ";
    /// A sequence of atoms and groups, nested up to `depth`.
    fn sequence(rng: &mut Rng, depth: u32) -> String {
        let mut pattern = String::new();
        for _ in 0..1 + rng.next() % 3 {
            if depth == 0 || rng.next().is_multiple_of(2) {
                pattern.push_str(rng.pick(ATOMS));
                continue;
            }
            let open = *rng.pick(OPENS);
            pattern.push_str(open);
            pattern.push_str(&sequence(rng, depth - 1));
            if rng.next().is_multiple_of(2) {
                pattern.push('|');
                pattern.push_str(&sequence(rng, depth - 1));
            }
            pattern.push(')');
            if !matches!(open, "(?=" | "(?!") {
                pattern.push_str(rng.pick(ENDS));
            }
        }
        pattern
    }

    let mut rng = Rng(0x6a09_e667_f3bc_c908);
    let mut jitted = 0;
    for _ in 0..4000 {
        // The conditions on captures and the references need them.
        let pattern = sequence(&mut rng, 3) + "(b)?(a)??";
        let options = *rng.pick(&[0, PCRE2_CASELESS, PCRE2_NO_AUTO_POSSESS]);
        let Some(code) = try_code(pattern.as_bytes(), options, 2) else {
            continue;
        };
        jitted += 1;
        let mut data = [
            MatchData::from_pattern(&code),
            MatchData::from_pattern(&code),
        ];
        for _ in 0..12 {
            let subject: Vec<u8> = (0..rng.next() % 12).map(|_| *rng.pick(UNITS)).collect();
            let offset = (rng.next() % (subject.len() as u64 + 1)) as usize;
            let moptions = *rng.pick(&[0, PCRE2_NOTBOL, PCRE2_NOTEMPTY]);
            let mc = some_limit(&mut rng);
            let what = format!("{pattern:?} opt {options:#x}");
            same(&code, &subject, offset, moptions, &mc, &what);
            same_data(&code, &subject, offset, moptions, &mc, &mut data, &what);
        }
    }
    assert!(jitted > 2000, "only {jitted} patterns have native code");
}

/// The bytes of a hex string of the corpus, where `-` is the empty
/// pattern.
fn unhex(text: &str) -> Vec<u8> {
    let digits = text.strip_prefix('-').unwrap_or(text).as_bytes();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
#[ignore = "php-pcre: the corpus of the original's tests (tests/original_code.txt) is not vendored"]
fn patterns_of_the_original_tests_compile_and_match_as_in_the_interpreter() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/original_code.txt")).expect("the corpus");
    let mc = MatchContext::new();
    let mut jitted = 0;
    for line in text.lines() {
        let mut fields = line.split(' ');
        let options = u32::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let pattern = unhex(fields.next().unwrap());
        let Ok(code) = compile(&pattern, options, None) else {
            continue;
        };
        match code.jit() {
            Ok(()) if code.is_jit() => jitted += 1,
            Ok(()) | Err(crate::JitError::Unsupported) => continue,
            Err(e) => panic!("{:?}: {e}", String::from_utf8_lossy(&pattern)),
        }
        let what = String::from_utf8_lossy(&pattern);
        // The pattern itself is a subject that it often matches.
        for subject in [&pattern[..], b"", b"abc\nxyz", b"the quick brown fox\r\n"] {
            same(&code, subject, 0, 0, &mc, &what);
        }
    }
    // A change that leaves most patterns without native code shows here.
    assert!(jitted > 100, "only {jitted} patterns have native code");
}

#[test]
fn native_code_runs_with_any_newline_convention() {
    // The direct way leaves out a pattern whose start may move past the
    // LF of a CRLF, and the long way runs its code.
    let subject = [b"word ".repeat(40), b"x1".to_vec()].concat();
    for newline in NEWLINES {
        for pattern in [r"\w+\d", r"[a-z]+\d", "x1", r"(\w)+?1"] {
            let code = code(pattern.as_bytes(), 0, newline);
            let mc = MatchContext::new();
            ran(pattern, || same(&code, &subject, 0, 0, &mc, pattern));
        }
    }
}

// php-pcre: native code for UTF mode and the properties of Unicode.
/// Patterns of characters of UTF-8, classes, properties and word
/// boundaries, with repeats that give back characters.
const UTF_PATTERNS: &[&str] = &[
    "é",
    "aé|éa",
    ".",
    ".+",
    ".*?b",
    "a.{2}b",
    ".{2,3}?$",
    "^.$",
    "[^a]",
    "[^a]+b",
    "[^a]{2,}?$",
    "[à-ÿ]+",
    "[a-zé]*b",
    r"\w+",
    r"\d+",
    r"\s\S",
    r"\W\w",
    r"\b\w+\b",
    r"\B.",
    r"\p{L}+",
    r"\P{L}",
    r"\p{Lu}\p{Ll}*",
    r"[\p{L}\d]+",
    r"[^\p{L}]+?a",
    r"\p{Greek}+",
    r"[\x{100}-\x{2000}]+",
    r"[^\x{2028}a]+",
    r"(?<=é)x",
    r"(?<=\w\w)\d",
    r"(?<!\p{L})a",
    r"x(?=\p{L})",
    "(?:é|ab)+c",
    "([^x]+)x",
    "(?m)^.+$",
    r"\G.",
    r"[^\d\s]+",
    r"\d*(?:1st|2nd|(?![12])\dth)(?=\b|[A-Z_])",
    r"[A-Z\xc0-\xd6]?[a-z\xdf-\xf6]+(?=[\x00-\x2f\x{2000}-\x{206f}]|[A-Z]|$)",
    // A character of several code units where fewer are left is not read,
    // so the match notes less text as used.
    "ß|",
    "日|",
    "😀|",
    r"\W{1,3}\x{e9}\W??",
    r"\p{L}*Ω\S*+",
];

/// Valid UTF-8, with characters of one to four code units.
const UTF_SUBJECTS: &[&str] = &[
    "",
    "a",
    "é",
    "aé",
    "éab",
    "ééé",
    "aébx",
    "α β",
    "Ωmega1",
    "日本語",
    "x日yx",
    "😀a😀b",
    "a\u{2028}b",
    "1٣2th",
    "ÀÉÎõü",
    "ab\ncé",
    "fontSize",
    "lineHeight1x",
    "XMLHttpRequest",
    "3rd2ND1stA",
    "é\r\nx",
    "\u{feff}a",
    "ﬀ ‿x",
];

#[test]
fn utf_patterns_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    let mc = MatchContext::new();
    let mut jitted = 0;
    for newline in [2, 3, 5] {
        for options in [
            PCRE2_UTF | PCRE2_UCP,
            PCRE2_UTF,
            PCRE2_UTF | PCRE2_UCP | PCRE2_CASELESS,
            PCRE2_UTF | PCRE2_UCP | PCRE2_NO_START_OPTIMIZE,
            PCRE2_UTF | PCRE2_NO_AUTO_POSSESS,
        ] {
            for &pattern in UTF_PATTERNS {
                let Some(code) = try_code(pattern.as_bytes(), options, newline) else {
                    continue;
                };
                jitted += 1;
                let what = format!("{pattern} nl {newline} opt {options:#x}");
                ran(&what, || {
                    for subject in UTF_SUBJECTS {
                        let offsets = subject.char_indices().map(|(at, _)| at);
                        for offset in offsets.chain([subject.len()]) {
                            for moptions in [0, PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_ANCHORED] {
                                same(&code, subject.as_bytes(), offset, moptions, &mc, &what);
                            }
                        }
                    }
                });
            }
        }
    }
    assert!(jitted > 170, "only {jitted} patterns have native code");
}

/// php-pcre: a caseless or negated character from 128 on is a class, and a
/// repeat of one from 128 on compares the code units of the character and
/// of its other case, which may have another number of them.
#[test]
fn caseless_and_repeated_characters_above_127_match_as_in_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    const PATTERNS: &[&str] = &[
        "é+",
        "(?i)é",
        "(?i)éa",
        "(?i)é+",
        "(?i)é*?x",
        "[^é]+",
        "(?i)[^é]",
        "(?i)[^é]+x",
        "[^日]*?x",
        "日{2}",
        "😀{1,3}?$",
        "(?i)ÿ+",
        "(?i)ⱥ+",
        "(?i)Ⱥ",
        "(?i)[^ⱥ]+",
        "(?i)ß+x",
        "é++é",
        "(?:x|é+)é",
        "(?i)é{2,}+",
        "(?i)(?<=Ⱥ)x",
        "(?i)[^ⱥ]{2,}?$",
    ];
    const SUBJECTS: &[&str] = &[
        "",
        "x",
        "é",
        "éÉéx",
        "ÉÉ",
        "aéb",
        "ÿŸÿ",
        "ⱥȺⱥx",
        "ȺȺ",
        "Ⱥx",
        "日日日x",
        "😀😀😀😀",
        "ßẞßx",
        "éé日",
        "a😀",
        "Éa",
        "xéA",
    ];
    let mc = MatchContext::new();
    for options in [
        PCRE2_UTF | PCRE2_UCP,
        PCRE2_UTF,
        PCRE2_UTF | PCRE2_UCP | PCRE2_NO_START_OPTIMIZE,
        PCRE2_UTF | PCRE2_NO_AUTO_POSSESS,
    ] {
        for &pattern in PATTERNS {
            let code = code(pattern.as_bytes(), options, 2);
            let what = format!("{pattern} opt {options:#x}");
            ran(&what, || {
                for subject in SUBJECTS {
                    let offsets = subject.char_indices().map(|(at, _)| at);
                    for offset in offsets.chain([subject.len()]) {
                        for moptions in [0, PCRE2_NOTEMPTY, PCRE2_ANCHORED] {
                            same(&code, subject.as_bytes(), offset, moptions, &mc, &what);
                        }
                    }
                }
            });
        }
    }
}

#[test]
fn the_limits_stop_utf_repeats_where_they_stop_the_interpreter() {
    use pcre2_oxide::raw::{PCRE2_UCP, PCRE2_UTF};
    for subject in ["ééééééa", "a日b日c日d", "😀😀😀😀x", "ÉéÉéÉéa"] {
        for pattern in [
            "[^x]*y",
            r"\p{L}*?y",
            r"(?:é|a)+y",
            ".*y",
            r"[\x{100}-\x{1ffff}a-d]+y",
            r"\w+(?<=d)",
            r"\P{Lu}{2,}?y",
            "(?i)é+y",
            "(?i)é*?y",
            "(?i)[^y]+?y",
            "(?:日|😀)+y",
        ] {
            let options = PCRE2_UTF | PCRE2_UCP | PCRE2_NO_START_OPTIMIZE | PCRE2_NO_AUTO_POSSESS;
            let code = code(pattern.as_bytes(), options, 2);
            ran(pattern, || {
                for limit in 0..40 {
                    let mut mc = MatchContext::new();
                    mc.set_match_limit(limit);
                    same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
                    let mut mc = MatchContext::new();
                    mc.set_depth_limit(limit);
                    same(&code, subject.as_bytes(), 0, 0, &mc, pattern);
                }
            });
        }
    }
}

#[test]
fn utf_mode_reads_text_that_is_not_utf_inside_the_subject() {
    use pcre2_oxide::raw::{PCRE2_NO_UTF_CHECK, PCRE2_UCP, PCRE2_UTF};
    // Without the check of the subject the results are those of the code,
    // but the code reads nothing outside the subject, which the pages of
    // the guard would show.
    let mc = MatchContext::new();
    for pattern in [
        r"\p{L}+",
        ".+",
        "[^a]*b",
        r"\b\w",
        r"(?<=..)x",
        r"[\x{100}-\x{2000}]",
        "é+",
        "(?i)é*?b",
        "(?i)[^é]+",
        "(?i)Ⱥ",
    ] {
        let code = code(pattern.as_bytes(), PCRE2_UTF | PCRE2_UCP, 2);
        for subject in [
            &b"\xe6"[..],
            b"a\xf0\x9f",
            b"\x80\x80b",
            b"\xc3",
            b"x\xe2\x82",
        ] {
            GUARD.with_borrow_mut(|guard| {
                for at_end in [false, true] {
                    let guarded = guard.fill(subject, at_end).unwrap();
                    let mut data = MatchData::from_pattern(&code);
                    let _ =
                        match_pattern(&code, guarded, 0, PCRE2_NO_UTF_CHECK, &mut data, Some(&mc));
                }
            });
        }
    }
}

/// The instructions of a function in its layout, those that it runs.
fn laid_out(func: &cranelift_codegen::ir::Function) -> usize {
    let layout = &func.layout;
    layout.blocks().map(|b| layout.block_insts(b).count()).sum()
}

/// php-pcre: a pattern gets its code inside a search, and Cranelift's time
/// grows with the code, so the code of common patterns stays at most this
/// large (in a debug build, whose checks of positions add to it). A change
/// that makes more of it fails here.
#[test]
fn the_code_of_common_patterns_stays_small() {
    use pcre2_oxide::raw::internal::Program;
    use pcre2_oxide::raw::PCRE2_MULTILINE;
    const IPV4: &str = r"^(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|0?[0-9]?[0-9])\.(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|0?[0-9]?[0-9])\.(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|0?[0-9]?[0-9])\.(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|0?[0-9]?[0-9])$";
    let header = r"^(?:[ \t]*<\?(?:php)?)?[ \t\/*#@]*Plugin Name:(.*)$";
    let isa = crate::codegen::isa().unwrap();
    for (pattern, options, most) in [
        ("zz0", 0, 170),
        ("[^a-z0-9_\\-]", 0, 83),
        (header, PCRE2_MULTILINE | PCRE2_CASELESS, 350),
        (IPV4, 0, 1490),
    ] {
        let code = compile(pattern.as_bytes(), options, None).unwrap();
        let re = code.real_code();
        let program = Program::build(&re).unwrap();
        let convention = u32::from(re.header.newline_convention);
        let newline = super::Newline::of_convention(convention).unwrap();
        let single = re.header.overall_options & PCRE2_ANCHORED != 0;
        let two = super::second(isa, &program, newline, &re.tables[..], single).unwrap();
        let size = laid_out(&two.func);
        println!("{size:>5} {pattern}");
        assert!(
            size <= most,
            "{pattern}: {size} instructions, more than {most}"
        );
    }
}
