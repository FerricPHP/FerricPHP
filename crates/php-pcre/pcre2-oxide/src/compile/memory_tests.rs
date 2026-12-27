//! The requests of `compile_in()` to the memory functions of the caller,
//! compared with the ones of the original in `tests/original_memory.txt`
//! and with its source, pcre2_compile.c.

use super::errors::*;
use super::parse::parse_regex;
use super::parse_memory::{NameList, ParseMemory, Parsed, NAMED_GROUP_LIST_SIZE};
use super::test_support::{block, with_small_stack, LF};
use super::{cgroup, compile_in, Code, CompileError};
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::context::CompileContext;
use crate::memory::tests::Recorder;
use crate::memory::Heap;
use crate::opcodes::OP_CREF;

/// A pattern of 8-bit text in a width.
fn units<U: CodeUnit>(pattern: &str) -> Vec<U> {
    pattern.bytes().map(|c| U::from_u32(c.into())).collect()
}

/// Compiles with the memory functions of a test that let `budget` requests
/// through. Gives the requests of the call and its result as the corpus
/// has them. A compiled pattern is given back after that.
fn traced<U: CodeUnit>(
    pattern: &[U],
    options: u32,
    context: Option<&CompileContext>,
    budget: Option<usize>,
) -> (String, String) {
    let memory = Recorder {
        budget,
        ..Recorder::default()
    };
    let compiled: Result<Code<U, Recorder>, CompileError> =
        compile_in(pattern, options, context, &memory);
    let events = memory.take();
    let result = match &compiled {
        Ok(_) => String::from("ok"),
        Err(error) => format!("E{}@{}", error.code, error.offset),
    };
    (events, result)
}

fn names(count: usize) -> String {
    (0..count).map(|i| format!("(?<n{i}>a)")).collect()
}

/// The pattern and the options of a case of the corpus, as
/// `maint/original_memory.py` makes them. A case of the C interface gives
/// nothing.
fn case_pattern(full_name: &str) -> Option<(String, u32)> {
    let name = full_name;
    let groups = |count: usize, tail: &str| "(a)".repeat(count) + tail;
    let nested = |count: usize| "(".repeat(count) + "a" + &")".repeat(count);
    let name = name.split(", memory for").next()?;
    let utf = |pattern: &str| (pattern.to_string(), PCRE2_UTF);
    let plain = |pattern: &str| (pattern.to_string(), 0);
    let (pattern, options) = match name {
        "(a)(b)c|d+" => (name.to_string(), 0),
        "20 names" => (names(20), 0),
        "21 names" => (names(21), 0),
        "41 names" => (names(41), 0),
        "81 names" => (names(81), 0),
        "1023 literals" => ("a".repeat(1023), 0),
        "1024 literals" => ("a".repeat(1024), 0),
        "1100 literals" => ("a".repeat(1100), 0),
        "255 literals with auto callouts" => ("a".repeat(255), PCRE2_AUTO_CALLOUT),
        "(*UTF) and 1023 literals" => ("(*UTF)".to_string() + &"a".repeat(1023), 0),
        "lookbehind after 127 groups" => (groups(127, "(?<=b)"), 0),
        "lookbehind after 128 groups" => (groups(128, "(?<=b)"), 0),
        "lookbehind after 200 groups" => (groups(200, "(?<=b)"), 0),
        "classes" => plain("[a-z\\d]+[^x]"),
        "utf class of 1 range" => utf("[a-z]"),
        "utf class of 3 ranges" => utf("[a-c\\x{100}-\\x{200}x]"),
        "2 utf classes" => {
            // The case with requests that fail has other classes.
            if case_budget(full_name).is_some() {
                utf("[a-c\\x{100}-\\x{200}x][\\x{300}-\\x{310}y]")
            } else {
                utf("[a-c][\\x{100}-\\x{200}x-z\\x{400}]")
            }
        }
        "utf class of 8 wide characters" => {
            utf("[\\x{100}\\x{110}\\x{120}\\x{130}\\x{140}\\x{150}\\x{160}\\x{170}]")
        }
        "caseless utf class" => (
            "[a-f\\x{400}-\\x{410}k]".to_string(),
            PCRE2_UTF | PCRE2_CASELESS,
        ),
        "negated utf class" => utf("[^a]"),
        "utf class of \\d" => utf("[\\d]"),
        "utf class of a property" => utf("[\\pL]"),
        "call with arguments" => plain("(a)(b)(?1(2,1))(?R)"),
        "two calls with arguments" => plain("(a)(b)(c)(?1(2))(?2(3,1,2))"),
        "scan substring" => plain("(a)(?<n>b)(*scs:(1,<n>)c)"),
        "scan substring after 100 groups" => (groups(100, "(*scs:(1)c)"), 0),
        "extended class" => plain("(?[ [a-z] & [^aeiou] ])+"),
        "utf extended class" => utf("(?[ [\\x{100}-\\x{200}] - [\\x{150}] ])+"),
        "40 nested groups" => (nested(40), 0),
        "250 nested groups" => (nested(250), 0),
        "error, unmatched" => ("(a".to_string(), 0),
        "error after 21 names" => (names(21) + "(", 0),
        "error after a utf class" => ("[a-c\\x{100}-\\x{200}x](".to_string(), PCRE2_UTF),
        "error after 2 utf classes" => (
            "[\\x{100}-\\x{200}x][\\x{300}y]{2,1}".to_string(),
            PCRE2_UTF,
        ),
        "error after 1100 literals" => ("a".repeat(1100) + "(", 0),
        "error after a call with arguments" => ("(a)(b)(?1(2,1))(?<=a+)".to_string(), 0),
        "error in a lookbehind after 128 groups" => (groups(128, "(?<=b+)"), 0),
        _ => return None,
    };
    Some((pattern, options))
}

/// The count of requests that a case lets through, from its name.
fn case_budget(name: &str) -> Option<usize> {
    let (_, budget) = name.split_once(", memory for ")?;
    budget.split(' ').next()?.parse().ok()
}

/// Runs the cases of one width and gives their count.
fn corpus_cases<U: CodeUnit>(corpus: &str) -> usize {
    let mut count = 0;
    for line in corpus.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [width, "compile", name, events, result] = fields[..] else {
            continue;
        };
        if width.parse() != Ok(U::WIDTH) {
            continue;
        }
        let Some((pattern, options)) = case_pattern(name) else {
            continue;
        };
        let found = traced::<U>(&units(&pattern), options, None, case_budget(name));
        let events = if events == "-" { "" } else { events };
        let expected = (events.to_string(), result.to_string());
        assert_eq!(found, expected, "{} bits, {name}", U::WIDTH);
        count += 1;
    }
    count
}

#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "sizes of the 64-bit original"
)]
fn first_pass_asks_for_the_memory_of_the_original() {
    let Some(root) = crate::tests_workspace::root() else {
        return;
    };
    let corpus = std::fs::read_to_string(root.join("tests/original_memory.txt"))
        .expect("the corpus of memory requests");
    // Every case of the kind but the six of the C interface. 14 of them
    // have requests that fail.
    assert_eq!(corpus_cases::<u8>(&corpus), 50);
    assert_eq!(corpus_cases::<u16>(&corpus), 50);
    assert_eq!(corpus_cases::<u32>(&corpus), 50);
}

/// The patterns of the corpus of code with their options, as
/// `maint/original_memory.py` reads them.
fn code_patterns(root: &std::path::Path) -> Vec<(u32, Vec<u8>)> {
    let corpus =
        std::fs::read_to_string(root.join("tests/original_code.txt")).expect("the corpus of code");
    let hex = |text: &str| -> Vec<u8> {
        let digits = if text == "-" { "" } else { text };
        (0..digits.len() / 2)
            .map(|at| u8::from_str_radix(&digits[2 * at..2 * at + 2], 16).expect("hex"))
            .collect()
    };
    corpus
        .lines()
        .map(|line| {
            let mut fields = line.split(' ');
            let options = u32::from_str_radix(fields.next().expect("options"), 16).expect("hex");
            (options, hex(fields.next().expect("a pattern")))
        })
        .collect()
}

/// A pattern of the corpus of code in a width. In UTF mode the wide
/// libraries get the characters of its UTF-8, and it is left out when it
/// has none.
fn in_width<U: CodeUnit>(pattern: &[u8], options: u32) -> Option<Vec<U>> {
    if U::WIDTH == 8 || options & PCRE2_UTF == 0 {
        return Some(pattern.iter().map(|&c| U::from_u32(c.into())).collect());
    }
    let text = std::str::from_utf8(pattern).ok()?;
    Some(if U::WIDTH == 16 {
        text.encode_utf16().map(|c| U::from_u32(c.into())).collect()
    } else {
        text.chars().map(|c| U::from_u32(c.into())).collect()
    })
}

/// Compiles the patterns of the corpus of code that the corpus of memory
/// has in one width, gives each one back, and gives their count.
fn corpus_patterns<U: CodeUnit>(corpus: &str, patterns: &[(u32, Vec<u8>)]) -> usize {
    let mut count = 0;
    for line in corpus.lines().filter(|line| !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [width, "pattern", index, events, result] = fields[..] else {
            continue;
        };
        if width.parse() != Ok(U::WIDTH) {
            continue;
        }
        let (options, pattern) = &patterns[index.parse::<usize>().expect("an index")];
        let units = in_width::<U>(pattern, *options).expect("a pattern in the width");
        let memory = Recorder::default();
        let compiled: Result<Code<U, Recorder>, CompileError> =
            compile_in(&units, *options, None, &memory);
        let found = match &compiled {
            Ok(_) => String::from("ok"),
            Err(error) => format!("E{}@{}", error.code, error.offset),
        };
        // The requests of the call, a mark, and what goes back with the
        // pattern.
        let mut all = vec![memory.take(), String::from("/")];
        drop(compiled);
        all.push(memory.take());
        all.retain(|part| !part.is_empty());
        let expected = (events.to_string(), result.to_string());
        assert_eq!((all.join(" "), found), expected, "{width} bits, {index}");
        count += 1;
    }
    count
}

#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "sizes of the 64-bit original"
)]
fn patterns_of_the_corpus_of_code_ask_for_the_memory_of_the_original() {
    let Some(root) = crate::tests_workspace::root() else {
        return;
    };
    let corpus = std::fs::read_to_string(root.join("tests/original_memory.txt"))
        .expect("the corpus of memory requests");
    let patterns = code_patterns(&root);
    // Every pattern in 8 bits and every tenth in 16 and 32 bits.
    assert_eq!(corpus_patterns::<u8>(&corpus, &patterns), patterns.len());
    assert!(corpus_patterns::<u16>(&corpus, &patterns) > 400);
    assert!(corpus_patterns::<u32>(&corpus, &patterns) > 400);
}

/// Checks the requests and the result of patterns in one width.
fn check<U: CodeUnit>(cases: &[(&str, u32, &str, &str)]) {
    for &(pattern, options, events, result) in cases {
        let found = traced::<U>(&units(pattern), options, None, None);
        let expected = (events.to_string(), result.to_string());
        assert_eq!(found, expected, "{} bits, {pattern}", U::WIDTH);
    }
}

const WIDE_SIX: &str = "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}]";

// pcre2_compile_class.c, compile_optimize_class() and the calls of the free
// function in the second run. The requests are the ones of the original,
// read from its libraries.
#[test]
fn class_has_a_block_in_utf_mode_and_in_the_wide_libraries() {
    let (utf, caseless, ucp) = (PCRE2_UTF, PCRE2_CASELESS, PCRE2_UCP);
    check::<u8>(&[
        ("[a-z]", 0, "+192", "ok"),
        ("[a-z]", ucp | caseless, "+192", "ok"),
        ("[\\d]", utf, "+32 +192 -32", "ok"),
        ("[a-zc-f\\x{10ffff}\\x{10fffe}]", utf, "+76 +205 -76", "ok"),
        // Each other case that is not next to its range counts as one.
        ("[a-z]", utf | caseless, "+276 +203 -276", "ok"),
        ("[\\h\\V]", utf, "+148 +210 -148", "ok"),
        // The lists of characters are made in the block of the class.
        (WIDE_SIX, utf, "+92 +183 -92", "ok"),
        (
            "[a-\\x{101}\\x{200}\\x{300}\\x{400}\\x{500}\\x{7000}-\\x{8001}\\x{10000}]",
            utf,
            "+100 +219 -100",
            "ok",
        ),
        // A class of one character is no class, and a class that is
        // repeated has one block.
        (
            "[^\\x{100}]+[\\x{100}-\\x{200}]{0}[b-d\\x{200}]{2,3}",
            utf,
            "+52 +60 +217 -52 -60",
            "ok",
        ),
        (
            "(?:[\\x{100}-\\x{200}]|[\\x{300}])*",
            utf,
            "+52 +182 -52",
            "ok",
        ),
    ]);
    check::<u16>(&[
        ("[a-z]", 0, "+52 +196 -52", "ok"),
        ("[\\d]", 0, "+32 +196 -32", "ok"),
        ("[a-z]", caseless, "+52 +196 -52", "ok"),
        ("[a-z]", caseless | ucp, "+276 +210 -276", "ok"),
        ("[^a]", 0, "+166", "ok"),
        ("[\\D\\x{ffff}]", 0, "+60 +196 -60", "ok"),
        (WIDE_SIX, 0, "+92 +188 -92", "ok"),
    ]);
    check::<u32>(&[
        ("[a-z]", 0, "+52 +208 -52", "ok"),
        ("[a-z]", caseless | ucp, "+276 +236 -276", "ok"),
        (
            "[\\x{400}-\\x{410}\\x{10400}]",
            caseless | ucp,
            "+204 +236 -204",
            "ok",
        ),
        ("[\\D\\x{ffff}]", 0, "+60 +208 -60", "ok"),
        (WIDE_SIX, 0, "+92 +208 -92", "ok"),
    ]);
}

// A range that ends with the highest value of 32 bits ends the merging of
// the ranges, and the list for the characters from 0x80000000 on is for
// this width alone. The requests are the ones of the original, read from
// its library.
#[test]
fn class_of_the_highest_characters_of_32_bits_has_its_block() {
    check::<u32>(&[
        (
            "[\\x{fffffff0}-\\x{ffffffff}a\\x{ffffffff}\\D]",
            0,
            "+76 +208 -76",
            "ok",
        ),
        ("[\\x{ffffffff}\\x{fffffffe}]", 0, "+60 +200 -60", "ok"),
        (
            "[\\x{ffffffff}\\x{fffffffe}a-z\\D\\x{100}]",
            0,
            "+84 +208 -84",
            "ok",
        ),
        (
            "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}\\x{80000000}-\\x{ffffffff}]",
            0,
            "+100 +208 -100",
            "ok",
        ),
        (
            "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}\\x{7ffffff0}-\\x{80000010}\\x{ffffffff}]",
            0,
            "+108 +220 -108",
            "ok",
        ),
    ]);
}

// pcre2_compile_cgroup.c, _pcre2_compile_parse_recurse_args(). The block
// has room for the groups of the list as the pattern has them. The
// requests are the ones of the original, read from its library.
#[test]
#[ignore = "php-pcre: the 10.44 parser refuses lists of groups after calls (newer than 10.44)"]
fn list_of_groups_after_a_call_has_a_block() {
    check::<u8>(&[
        ("(a)(b)(?1(1,1,1))", 0, "+30 +185 -30", "ok"),
        ("(a)(b)(c)(?1(3,2,1,2,3,1,1))", 0, "+38 +201 -38", "ok"),
        (
            "(?<n>a)(?<n>b)(c)(?3(<n>,3))",
            PCRE2_DUPNAMES,
            "+30 +209 -30",
            "ok",
        ),
        ("(?<n>a)(?<m>b)(?1(<n>,<m>,<n>))", 0, "+30 +196 -30", "ok"),
        ("(a)(b)(?1(2)){3}(?2(1))?", 0, "+26 +26 +210 -26 -26", "ok"),
        // A list with an error has no block.
        ("(a)(?1(5))", 0, "", "E115@7"),
        ("(a)(?1(<x>))", 0, "", "E115@8"),
        ("(a)(?1())", 0, "", "E217@7"),
    ]);
    let numbers: Vec<String> = (1..=300).rev().map(|n| n.to_string()).collect();
    let pattern = "(a)".repeat(300) + "(?1(" + &numbers.join(",") + "))";
    check::<u8>(&[(&pattern, 0, "+7992 +624 +4062 -624 -7992", "ok")]);
    // The groups are in ascending order in the code, each once.
    let code = crate::compile(b"(a)(b)(c)(?1(3,2,1,2,3,1,1))", 0, None).expect("a pattern");
    let code = code.real_code().code;
    let list: Vec<u8> = [1, 2, 3].iter().flat_map(|&n| [OP_CREF, 0, n]).collect();
    let end = code.len() - 2 - crate::config::LINK_SIZE;
    assert_eq!(code[end - list.len()..end], list);
}

// pcre2_compile_cgroup.c, _pcre2_compile_parse_scan_substr_args(). The
// requests are the ones of the original, read from its library.
#[test]
#[ignore = "php-pcre: the 10.44 parser refuses (*scs:) (newer than 10.44)"]
fn scan_of_a_substring_has_a_block_for_the_time_of_its_list() {
    check::<u8>(&[
        ("(a)(b)(c)(d)(e)(f)(g)(*scs:(1)c)", 0, "+1 -1 +240", "ok"),
        (
            "(a)(b)(c)(d)(e)(f)(g)(h)(*scs:(8,8)c)",
            0,
            "+2 -2 +250",
            "ok",
        ),
        ("(*scs:(1)a)(b)", 0, "+1 -1 +180", "ok"),
        (
            "(?<n>a)(?<n>b)(*scs:(<n>,2,<n>)c)(*scs:(1)d)",
            PCRE2_DUPNAMES,
            "+1 -1 +1 -1 +211",
            "ok",
        ),
        (
            "(a)(*scs:(1)[\\x{100}-\\x{200}])(?1(1))",
            PCRE2_UTF,
            "+1 -1 +52 +26 +194 -52 -26",
            "ok",
        ),
    ]);
}

// pcre2_compile.c, HAD_ERROR. The requests are the ones of the original,
// read from its libraries.
#[test]
#[ignore = "php-pcre: its patterns use (*scs:) and lists of groups after calls, which the 10.44 parser refuses"]
fn blocks_of_the_code_generator_go_back_after_an_error() {
    let failed = |pattern: &str, options: u32, results: &[(&str, &str)]| {
        for (budget, &(events, result)) in results.iter().enumerate() {
            let found = traced::<u8>(pattern.as_bytes(), options, None, Some(budget));
            let expected = (events.to_string(), result.to_string());
            assert_eq!(found, expected, "{pattern}, {budget}");
        }
    };
    // Without memory for a block the error is at the start.
    failed(
        "(a)(?<n>b)(*scs:(1,<n>)c)",
        0,
        &[("+1!", "E121@0"), ("+1 -1 +197!", "E121@0")],
    );
    failed(
        "xx(a)(b)(?1(2,1))(?R)",
        0,
        &[("+28!", "E121@0"), ("+28 +195! -28", "E121@0")],
    );
    failed(
        "[a-c](a)(?1(1))[\\x{100}-\\x{200}x-z\\x{400}](*scs:(1)b)",
        PCRE2_UTF,
        &[
            ("+52!", "E121@0"),
            ("+52 +26! -52", "E121@0"),
            ("+52 +26 +68! -52 -26", "E121@0"),
            ("+52 +26 +68 +1! -52 -26 -68", "E121@0"),
            ("+52 +26 +68 +1 -1 +264! -52 -26 -68", "E121@0"),
            ("+52 +26 +68 +1 -1 +264 -52 -26 -68", "ok"),
        ],
    );
    let wide = "[a-c](a)(?1(1))[\\x{100}-\\x{200}x-z\\x{400}]";
    for (budget, events) in [
        "+52!",
        "+52 +26! -52",
        "+52 +26 +68! -52 -26",
        "+52 +26 +68 +268! -52 -26 -68",
    ]
    .iter()
    .enumerate()
    {
        let (found, result) = traced::<u16>(&units(wide), 0, None, Some(budget));
        assert_eq!(found, *events);
        assert!(result.starts_with("E121@"), "{result}");
    }

    // An error of the first run gives the blocks so far back.
    check::<u8>(&[
        (
            "[\\x{100}-\\x{200}x][\\x{300}y](?9)",
            PCRE2_UTF,
            "+60 +60 -60 -60",
            "E115@31",
        ),
        (
            "(a)(b)(?1(2,1))[\\x{100}-\\x{200}](?9)",
            PCRE2_UTF,
            "+28 +52 -28 -52",
            "E115@35",
        ),
        (
            "[\\x{100}-\\x{200}x](a)(?1(2))",
            PCRE2_UTF,
            "+60 -60",
            "E115@25",
        ),
        (
            "[\\x{100}-\\x{200}](*scs:(3)a)",
            PCRE2_UTF,
            "+52 -52",
            "E115@24",
        ),
    ]);
}

// The requests are the ones of the original, read from its libraries.
#[test]
fn many_classes_and_long_classes_have_their_blocks_in_order() {
    let pattern = "[a-z]".repeat(50);
    let events = "+52 ".repeat(50) + "+1862" + &" -52".repeat(50);
    check::<u16>(&[(&pattern, 0, &events, "ok")]);

    // 3000 characters from 256 on, which become lists.
    let characters: String = (0..3000)
        .map(|n| format!("\\x{{{:x}}}", 0x100 + 2 * n))
        .collect();
    let pattern = format!("[{characters}]");
    check::<u8>(&[
        (
            &pattern,
            PCRE2_UTF,
            "+88332 +24044 +6171 -24044 -88332",
            "ok",
        ),
        (
            &pattern,
            PCRE2_UTF | PCRE2_CASELESS,
            "+88332 +26348 +5899 -26348 -88332",
            "ok",
        ),
    ]);
}

// The workspace of the first run and the blocks of the classes take no
// stack for the depth of a pattern.
#[test]
#[ignore = "php-pcre: its patterns use (*scs:) and lists of groups after calls, which the 10.44 parser refuses"]
fn classes_inside_deep_groups_fit_a_stack_of_512_kib() {
    fn deep<U: CodeUnit>() {
        let class = "[a-f\\x{100}-\\x{200}k]";
        let groups = "(?<n>a)(b)";
        let call = "(?1(<n>,2))(*scs:(1,2)c)";
        let inside = format!("{class}{call}{WIDE_SIX}");
        let pattern = groups.to_string() + &"(".repeat(248) + &inside + &")".repeat(248);
        let pattern: Vec<U> = units(&pattern);
        let options = PCRE2_UTF | PCRE2_CASELESS;
        let small = with_small_stack(|| traced::<U>(&pattern, options, None, None));
        let here = traced::<U>(&pattern, options, None, None);
        assert_eq!(small, here);
        assert_eq!(small.1, "ok");
        // The blocks of the class, of the list of the call, of the scan
        // of a substring among 250 groups and of the second class.
        assert!(small.0.starts_with("+332 +28 +32 -32 +92 +"), "{}", small.0);
        assert!(small.0.ends_with(" -332 -28 -92"), "{}", small.0);

        // A long class is sorted and made into lists in its block.
        let characters: String = (0..3000)
            .map(|n| format!("\\x{{{:x}}}", 0x100 + 2 * n))
            .collect();
        let long: Vec<U> = units(&format!("(?:[{characters}])+"));
        let small = with_small_stack(|| traced::<U>(&long, options, None, None));
        assert_eq!(small, traced::<U>(&long, options, None, None));
        assert_eq!(small.1, "ok");
    }
    deep::<u8>();
    deep::<u16>();
    deep::<u32>();
}

// The passes of the code generator, of the lookbehinds and of the anchors
// keep as many groups inside one another as the default limit lets open on
// the stack, as the original does. The requests are the ones of the
// original, read from its libraries.
#[test]
fn groups_to_the_limit_of_nesting_take_the_memory_of_the_original() {
    fn deep<U: CodeUnit>(pattern: &str, options: u32) -> (String, String) {
        let pattern: Vec<U> = units(pattern);
        with_small_stack(|| traced::<U>(&pattern, options, None, None))
    }
    let kinds = [
        ("(", "a", ")", 250, 0, ["+2161", "+2666", "+5180"]),
        ("(?:", "a", ")", 250, 0, ["+1661", "+2166", "+4180"]),
        ("(?>", "a", ")", 250, 0, ["+1661", "+2166", "+4180"]),
        ("(?=", "a", ")", 250, 0, ["+1661", "+2166", "+4180"]),
        (
            "(?<=",
            "a",
            ")",
            250,
            0,
            [
                "+5008 +1664 -5008",
                "+5008 +2170 -5008",
                "+5008 +4188 -5008",
            ],
        ),
        (
            "(?:^",
            "a",
            ")",
            250,
            0,
            [
                "+5008 +1911 -5008",
                "+5008 +2666 -5008",
                "+5008 +5180 -5008",
            ],
        ),
        (
            "(?:.*",
            "a",
            ")",
            250,
            PCRE2_DOTALL,
            [
                "+6008 +2161 -6008",
                "+6008 +3166 -6008",
                "+6008 +6180 -6008",
            ],
        ),
        (
            "(?=a",
            "a",
            ")",
            250,
            0,
            [
                "+5008 +2161 -5008",
                "+5008 +3166 -5008",
                "+5008 +6180 -5008",
            ],
        ),
        (
            "(?(?=^)",
            "a|b",
            ")",
            125,
            PCRE2_MULTILINE,
            ["+1791", "+2424", "+4696"],
        ),
        ("(?|(", "a", "))", 125, 0, ["+1911", "+2416", "+4680"]),
        (
            "(?:(*ACCEPT)|(",
            "a",
            "))",
            125,
            0,
            [
                "+8008 +25661 -8008",
                "+8008 +49666 -8008",
                "+8008 +161180 -8008",
            ],
        ),
        (
            "(?<=a|(",
            "b",
            "))",
            125,
            0,
            [
                "+4508 +2914 -4508",
                "+4508 +3920 -4508",
                "+4508 +7688 -4508",
            ],
        ),
    ];
    for (open, inside, close, count, options, [e8, e16, e32]) in kinds {
        let pattern = open.repeat(count) + inside + &close.repeat(count);
        let ok = |events: &str| (events.to_string(), "ok".to_string());
        assert_eq!(deep::<u8>(&pattern, options), ok(e8), "{open}");
        assert_eq!(deep::<u16>(&pattern, options), ok(e16), "{open}");
        assert_eq!(deep::<u32>(&pattern, options), ok(e32), "{open}");
    }
}

/// Compares the requests of the port with a file of the requests of the
/// original for other patterns, which a script writes from the libraries
/// of the original. A line of the file has the width, the options, the
/// extra options, the newline convention, the limit on nesting, the count
/// of requests that succeed or -1, the code units, the events and the
/// result. The path of the file is in `PCRE2_MEMORY_TRACES`.
#[test]
#[ignore = "needs a file of requests of the original"]
fn traces_of_a_file_are_the_ones_of_the_original() {
    fn line_of<U: CodeUnit>(fields: &[&str]) -> (String, String) {
        let number = |text: &str, radix| u32::from_str_radix(text, radix).expect("a number");
        let mut context = CompileContext::new();
        context.set_compile_extra_options(number(fields[2], 16));
        context.set_newline(number(fields[3], 10));
        context.set_parens_nest_limit(number(fields[4], 10));
        let budget = fields[5].parse::<usize>().ok();
        let pattern: Vec<U> = fields[6]
            .split(',')
            .filter(|unit| !unit.is_empty() && *unit != "-")
            .map(|unit| U::from_u32(number(unit, 16)))
            .collect();
        traced::<U>(&pattern, number(fields[1], 16), Some(&context), budget)
    }

    let path = std::env::var("PCRE2_MEMORY_TRACES").expect("the path of the file");
    let text = std::fs::read_to_string(path).expect("the file of requests");
    let mut differ = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 9, "{line}");
        let found = match fields[0] {
            "8" => line_of::<u8>(&fields),
            "16" => line_of::<u16>(&fields),
            _ => line_of::<u32>(&fields),
        };
        let events = if fields[7] == "-" { "" } else { fields[7] };
        if found != (events.to_string(), fields[8].to_string()) {
            differ += 1;
            if differ <= 10 {
                eprintln!("{line}\n  port: {} {}", found.0, found.1);
            }
        }
    }
    assert_eq!(differ, 0, "of {}", text.lines().count());
}

/// The requests of a successful call in 8 bits.
fn requests(pattern: &str, options: u32, context: Option<&CompileContext>) -> String {
    let (events, result) = traced::<u8>(pattern.as_bytes(), options, context, None);
    assert_eq!(result, "ok", "{pattern}");
    events
}

// pcre2_compile.c, max_parsed_pattern() and the lines after its call. The
// requests are the ones of the original, read from its libraries. The last
// request of each call is the block of the pattern.
#[test]
fn room_of_the_parsed_pattern_counts_callouts_and_the_ends_of_a_line() {
    let literals = |count: usize| "a".repeat(count);
    // Five elements for a character and five more.
    let callouts = PCRE2_AUTO_CALLOUT;
    assert_eq!(requests(&literals(203), callouts, None), "+1789");
    assert_eq!(
        requests(&literals(204), callouts, None),
        "+4100 +1797 -4100"
    );

    // Four elements more for the matching of whole lines and words.
    for extra in [PCRE2_EXTRA_MATCH_LINE, PCRE2_EXTRA_MATCH_WORD] {
        let mut context = CompileContext::new();
        context.set_compile_extra_options(extra);
        let context = Some(&context);
        assert_eq!(requests(&literals(1019), 0, context), "+2205");
        assert_eq!(requests(&literals(1020), 0, context), "+4100 +2207 -4100");
    }

    // The items at the start of a pattern take no room.
    let start = "(*UCP)(*LIMIT_MATCH=10)";
    assert_eq!(
        requests(&(start.to_string() + &literals(1023)), 0, None),
        "+2205"
    );
    assert_eq!(
        requests(&(start.to_string() + &literals(1024)), 0, None),
        "+4100 +2207 -4100"
    );
}

#[test]
fn room_of_the_parsed_pattern_counts_large_characters_twice_in_32_bits() {
    let large = |count: usize| -> (String, String) {
        let mut pattern = vec![0x8000_0000; count];
        pattern.push(u32::from(b'|'));
        traced::<u32>(&pattern, 0, None, None)
    };
    let ok = |events: &str| (events.to_string(), "ok".to_string());
    // 511 characters of two elements, one more element and the end.
    assert_eq!(large(511), ok("+4268"));
    assert_eq!(large(512), ok("+4104 +4276 -4104"));
}

// pcre2_compile.c, EXIT and HAD_ERROR. The requests are the ones of the
// original, read from its library.
#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "sizes of the 64-bit original"
)]
fn blocks_of_the_first_pass_go_back_in_the_order_of_the_original() {
    // A parsed pattern, a list of names and the lengths of the groups
    // that all need a block.
    let pattern = names(21) + &"(a)".repeat(110) + "(?<=b)" + &"c".repeat(600);
    assert_eq!(
        requests(&pattern, 0, None),
        "+4464 +640 +1056 +2806 -4464 -640 -1056"
    );

    // Each request that fails gives the error of the original, and the
    // blocks so far go back. Without the block for the lengths of the
    // groups the original gives its null pointer to the free function.
    let failed = |budget, events: &str, result: &str| {
        let found = traced::<u8>(pattern.as_bytes(), 0, None, Some(budget));
        assert_eq!(found, (events.to_string(), result.to_string()));
    };
    failed(0, "+4464!", "E121@0");
    failed(1, "+4464 +640! -4464", "E121@177");
    failed(2, "+4464 +640 +1056! -4464 -640 -null", "E121@0");
    failed(3, "+4464 +640 +1056 +2806! -4464 -640 -1056", "E121@0");

    // An error of the code generator comes with the blocks as well.
    let pattern = "a".repeat(1100) + "(?1)";
    let found = traced::<u8>(pattern.as_bytes(), 0, None, None);
    assert_eq!(found, ("+4420 -4420".to_string(), "E115@1103".to_string()));
}

// The original has its nest stack in the workspace on its stack,
// pcre2_compile.c, "top_nest". The requests are the ones of the original,
// read from its libraries.
#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "sizes of the 64-bit original"
)]
fn nest_stack_of_the_first_pass_takes_no_memory_of_the_caller() {
    fn check<U: CodeUnit>(most: usize, events: &str) {
        let mut context = CompileContext::new();
        context.set_parens_nest_limit(1000);
        let nested = |count: usize| {
            let pattern = "(?:".repeat(count) + "a" + &")".repeat(count);
            traced::<U>(&units(&pattern), 0, Some(&context), None)
        };
        // As many groups as the workspace of the original has room for.
        assert_eq!(nested(most), (events.to_string(), "ok".to_string()));
        // One group more.
        let parsed = 4 * (4 * most + 6);
        let failed = (
            format!("+{parsed} -{parsed}"),
            format!("E184@{}", 3 * most + 2),
        );
        assert_eq!(nested(most + 1), failed);
    }
    // The original has "+6008 +2411 -6008" and so on. The two runs of the
    // code generator take a block of the caller each for the groups deeper
    // than the 256 that its arrays on the stack have room for.
    check::<u8>(375, "+6008 +61440 -61440 +2411 +61440 -61440 -6008");
    check::<u16>(375, "+6008 +61440 -61440 +3166 +61440 -61440 -6008");
    let blocks = "+61440 +122880 -61440 -122880";
    check::<u32>(750, &format!("+12008 {blocks} +12180 {blocks} -12008"));
}

/// Runs the first pass with room for `room` elements of which the pattern
/// was reckoned to need `size`.
fn parsed_in(
    pattern: &[u8],
    options: u32,
    room: usize,
    size: usize,
) -> Result<Vec<u32>, (i32, usize)> {
    let mut parsed = vec![0; room];
    let mut first = [cgroup::NamedGroup::default(); NAMED_GROUP_LIST_SIZE];
    let mut more = None;
    let mut cb = block(pattern, LF);
    let memory = ParseMemory {
        parsed: Parsed::new(&mut parsed, size),
        names: NameList::new(&mut first, &mut more, &Heap),
    };
    match parse_regex(0, options, 0, &mut cb, memory) {
        Ok(()) => Ok(cb.parsed_pattern.to_vec()),
        Err(code) => Err((code, cb.erroroffset)),
    }
}

// The original has this error for a parsed pattern that reaches the end
// of its room, which its reckoning of the room keeps from happening.
#[test]
fn parsed_pattern_without_room_is_an_internal_error() {
    assert_eq!(parsed_in(b"abc", 0, 4, 4).map(|parsed| parsed.len()), Ok(4));
    // The check comes at the start of an item and before the end.
    assert_eq!(parsed_in(b"abc", 0, 4, 2), Err((ERR63, 2)));
    assert_eq!(parsed_in(b"abc", 0, 4, 3), Err((ERR63, 3)));
    assert_eq!(parsed_in(b"abc", PCRE2_LITERAL, 4, 2), Err((ERR63, 2)));
    assert_eq!(parsed_in(b"abc", PCRE2_LITERAL, 4, 3), Err((ERR63, 3)));
    // An item of several elements may pass the end, as in the original,
    // while the array has room.
    assert_eq!(parsed_in(b"a{2,3}", 0, 8, 2), Err((ERR63, 6)));
    assert_eq!(parsed_in(b"(?=a)", 0, 8, 1), Err((ERR63, 3)));
    // Elements without room are dropped, and the pass ends with the error.
    assert_eq!(parsed_in(b"a{2,3}b", 0, 2, 2), Err((ERR63, 6)));
    assert_eq!(parsed_in(b"abcd", 0, 2, 9), Err((ERR63, 4)));
    assert_eq!(parsed_in(b"(*ACCEPT)??x", 0, 1, 9), Err((ERR63, 12)));
    assert_eq!(
        parsed_in(b"[a-z\\d]x", PCRE2_AUTO_CALLOUT, 3, 60),
        Err((ERR63, 8))
    );
    assert_eq!(parsed_in(b"", 0, 0, 0), Err((ERR63, 0)));
}

/// The requests of a copy with tables and of a decode, compared with the
/// lines of the corpus for the pattern and the pair that the original uses
/// there. Gives the count of the lines compared.
fn copies_and_decodes<U: CodeUnit>(corpus: &str) -> usize {
    let width = U::WIDTH.to_string();
    let lines: Vec<Vec<&str>> = corpus
        .lines()
        .map(|line| line.split('\t').collect())
        .filter(|fields: &Vec<&str>| fields.len() == 5 && fields[0] == width)
        .collect();
    let expected = |kind: &str, name: &str| {
        lines
            .iter()
            .find(|fields| fields[1] == kind && fields[2] == name)
            .map(|fields| fields[3].to_string())
            .unwrap_or_else(|| panic!("{width} bits, {kind}, {name}"))
    };
    let compiled = |memory: &Recorder| -> Code<U, Recorder> {
        let code = compile_in(&units::<U>("(a)(b)c|d+"), 0, None, memory).expect("a pattern");
        memory.take();
        code
    };

    let memory = Recorder::default();
    let code = compiled(&memory);
    let made = memory.made.get();
    let copy = code.copy().expect("memory");
    assert_eq!(memory.take(), expected("copy", "code"));
    let with_tables = code.try_copy_with_tables().expect("memory");
    assert_eq!(memory.take(), expected("copy", "code with tables"));
    let copy_of_it = with_tables.copy().expect("memory");
    assert_eq!(
        memory.take(),
        expected("copy", "copy of the copy with tables")
    );
    drop(with_tables);
    assert_eq!(memory.take(), expected("copy", "free the copy with tables"));
    drop(copy_of_it);
    assert_eq!(memory.take(), expected("copy", "free its copy"));
    drop(copy);
    assert_eq!(memory.take(), expected("copy", "free the copy"));
    let mut count = 6;

    // The budget counts the requests of the compile too.
    for budget in 0..3 {
        let memory = Recorder {
            budget: Some(made + budget),
            ..Recorder::default()
        };
        let code = compiled(&memory);
        drop(code.try_copy_with_tables());
        let name = format!("code with tables, memory for {budget} blocks");
        let wanted = expected("copy", &name);
        // A copy that is made goes back here, which the corpus leaves out.
        let events = memory.take();
        assert!(
            events.starts_with(&wanted),
            "{width} bits, {name}, {events}"
        );
        count += 1;
    }

    let first = crate::compile(&units::<U>("(a)(b)c|d+"), 0, None).expect("a pattern");
    let second = crate::compile(&units::<U>("(?:a|b)+c"), 0, None).expect("a pattern");
    let data = crate::serialize_encode(&[&first, &second]).expect("data");
    for budget in [None, Some(0), Some(1), Some(2), Some(3)] {
        let memory = Recorder {
            budget,
            ..Recorder::default()
        };
        let decoded = crate::serialize_decode_in::<U, Recorder>(&data, 2, &memory);
        let name = match budget {
            None => String::from("decode 2 patterns"),
            Some(budget) => format!("decode, memory for {budget} blocks"),
        };
        assert_eq!(memory.take(), expected("serialize", &name), "{width} bits");
        count += 1;
        if budget.is_none() {
            let mut decoded = decoded.expect("patterns").into_iter();
            drop(decoded.next());
            assert_eq!(memory.take(), expected("serialize", "free the first"));
            drop(decoded.next());
            assert_eq!(memory.take(), expected("serialize", "free the second"));
            count += 2;
        }
    }

    // Three patterns show the order in which the blocks go back after a
    // failure, and a bad magic number in the second one shows that its
    // block is asked for before the check.
    let third = crate::compile(&units::<U>("xyz+"), 0, None).expect("a pattern");
    let data = crate::serialize_encode(&[&first, &second, &third]).expect("data");
    for budget in [None, Some(0), Some(1), Some(2), Some(3)] {
        let memory = Recorder {
            budget,
            ..Recorder::default()
        };
        let decoded = crate::serialize_decode_in::<U, Recorder>(&data, 3, &memory);
        let name = match budget {
            None => String::from("decode 3, memory for 4 blocks"),
            Some(budget) => format!("decode 3, memory for {budget} blocks"),
        };
        drop(decoded);
        let events = memory.take();
        let wanted = expected("serialize", &name);
        // The patterns that are made go back here, which the corpus leaves out.
        assert!(
            events.starts_with(&wanted),
            "{width} bits, {name}, {events}"
        );
        count += 1;
    }
    // The first pattern starts after the header of the data and the tables,
    // and its size is at offset 72 of its header. The magic number of a
    // pattern is at offset 88.
    let mut damaged = data.to_vec();
    let first_at = 16 + crate::internal::TABLES_LENGTH;
    let size: [u8; 8] = damaged[first_at + 72..first_at + 80]
        .try_into()
        .expect("8 bytes");
    let magic = first_at + u64::from_le_bytes(size) as usize + 88;
    damaged[magic..magic + 4].fill(0);
    for budget in [None, Some(2)] {
        let memory = Recorder {
            budget,
            ..Recorder::default()
        };
        let decoded = crate::serialize_decode_in::<U, Recorder>(&damaged, 3, &memory);
        let error = match budget {
            None => PCRE2_ERROR_BADSERIALIZEDDATA,
            Some(_) => PCRE2_ERROR_NOMEMORY,
        };
        assert_eq!(decoded.err(), Some(error), "{width} bits");
        let name = match budget {
            None => String::from("decode 3, bad magic in the second"),
            Some(budget) => {
                format!("decode 3, bad magic in the second, memory for {budget} blocks")
            }
        };
        assert_eq!(memory.take(), expected("serialize", &name), "{width} bits");
        count += 1;
    }
    count
}

#[test]
fn copies_with_tables_and_decodes_ask_for_the_memory_of_the_original() {
    let Some(root) = crate::tests_workspace::root() else {
        return;
    };
    let corpus = std::fs::read_to_string(root.join("tests/original_memory.txt"))
        .expect("the corpus of memory requests");
    assert_eq!(copies_and_decodes::<u8>(&corpus), 23);
    assert_eq!(copies_and_decodes::<u16>(&corpus), 23);
    assert_eq!(copies_and_decodes::<u32>(&corpus), 23);
}
