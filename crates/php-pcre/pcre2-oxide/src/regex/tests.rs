//! Tests of the Rust interface. The expected offsets and error numbers are
//! the ones of the library of the original for the same pattern and subject.

use super::*;

fn find(regex: &Regex, subject: &[u8]) -> Option<(usize, usize)> {
    regex.find(subject).unwrap().map(|m| (m.start(), m.end()))
}

fn build(pattern: &str, set: impl FnOnce(&mut RegexBuilder) -> &mut RegexBuilder) -> Regex {
    set(&mut RegexBuilder::new()).build(pattern).unwrap()
}

#[test]
fn options_by_name() {
    assert_eq!(
        find(&build("ABC", |b| b.caseless(true)), b"xabcx"),
        Some((1, 4))
    );
    assert_eq!(find(&Regex::new("ABC").unwrap(), b"xabcx"), None);
    assert_eq!(
        find(&build("a.c", |b| b.dotall(true)), b"a\nc"),
        Some((0, 3))
    );
    assert_eq!(find(&Regex::new("a.c").unwrap(), b"a\nc"), None);
    assert_eq!(
        find(&build("a b # c", |b| b.extended(true)), b"ab"),
        Some((0, 2))
    );
    assert_eq!(
        find(&build("^b", |b| b.multi_line(true)), b"a\nb"),
        Some((2, 3))
    );
    assert_eq!(find(&Regex::new("^b").unwrap(), b"a\nb"), None);
    assert_eq!(find(&build("a$", |b| b.crlf(true)), b"a\r\n"), Some((0, 1)));
    assert_eq!(find(&Regex::new("a$").unwrap(), b"a\r\n"), None);
    let word = "\\w+";
    assert_eq!(
        find(&build(word, |b| b.utf(true)), "été".as_bytes()),
        Some((2, 3))
    );
    let ucp = build(word, |b| b.utf(true).ucp(true));
    assert_eq!(find(&ucp, "été".as_bytes()), Some((0, 5)));
    // An option turned off again is off.
    let off = build("ABC", |b| b.caseless(true).caseless(false));
    assert_eq!(find(&off, b"abc"), None);
}

#[test]
fn options_by_bits() {
    let anchored = build("b", |b| b.options(PCRE2_ANCHORED));
    assert_eq!(find(&anchored, b"ab"), None);
    assert_eq!(find(&anchored, b"ba"), Some((0, 1)));
    let word = build("cat", |b| b.extra_options(PCRE2_EXTRA_MATCH_WORD));
    assert_eq!(find(&word, b"concat cat"), Some((7, 10)));
    let error = RegexBuilder::new().options(1 << 28).build("a").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Compile);
    assert_eq!(error.code(), PCRE2_ERROR_BAD_OPTIONS);
    // Bits replace the options set before, and the methods by name change
    // single options after them.
    let replaced = build("A", |b| b.caseless(true).options(PCRE2_DOTALL));
    assert_eq!(find(&replaced, b"a"), None);
    let after = build("A.", |b| b.options(PCRE2_DOTALL).caseless(true));
    assert_eq!(find(&after, b"a\n"), Some((0, 2)));
    let word = build("cat", |b| {
        b.extra_options(PCRE2_EXTRA_MATCH_WORD).extra_options(0)
    });
    assert_eq!(find(&word, b"concat"), Some((3, 6)));
}

#[test]
fn newline_conventions() {
    let cr = build("a$", |b| b.newline(PCRE2_NEWLINE_CR));
    assert_eq!(find(&cr, b"a\rb"), None);
    assert_eq!(find(&cr, b"a\r"), Some((0, 1)));
    assert_eq!(find(&cr, b"a\n"), None);
    let back = build("a$", |b| b.newline(PCRE2_NEWLINE_CR).crlf(false));
    assert_eq!(find(&back, b"a\n"), Some((0, 1)));
    let error = RegexBuilder::new().newline(99).build("a").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Compile);
    assert_eq!((error.code(), error.offset()), (PCRE2_ERROR_BADDATA, None));
}

#[test]
fn invalid_utf_subject() {
    let regex = build("a", |b| b.utf(true));
    let error = regex.find(b"ab\xff").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Match);
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(2));
    let error = regex.is_match(b"\xc3").unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR1);
    assert_eq!(error.offset(), Some(0));
    // Without UTF a byte is a character.
    assert_eq!(find(&Regex::new("a").unwrap(), b"\xffa"), Some((1, 2)));
}

#[test]
fn limits() {
    let subject = [&[b'a'; 20][..], b"b"].concat();
    let error = |regex: Regex, subject: &[u8]| regex.find(subject).unwrap_err().code();
    let regex = build("(a+)+$", |b| b.match_limit(10));
    assert_eq!(error(regex, &subject), PCRE2_ERROR_MATCHLIMIT);
    let regex = build("(a+)+$", |b| b.depth_limit(5));
    assert_eq!(error(regex, &subject), PCRE2_ERROR_DEPTHLIMIT);
    let regex = build("(a|b)*c", |b| b.heap_limit(0));
    assert_eq!(error(regex, &b"ab".repeat(20000)), PCRE2_ERROR_HEAPLIMIT);
    let regex = build("(a|b)*c", |b| b.heap_limit(1));
    assert_eq!(find(&regex, &b"ab".repeat(20000)), None);
    // The default limits let the backtracking of this subject finish.
    assert_eq!(find(&Regex::new("(a+)+$").unwrap(), &subject[6..]), None);
}

#[test]
fn search_from_offset() {
    let regex = Regex::new("abc").unwrap();
    let m = regex.find_at(b"abcabc", 1).unwrap().unwrap();
    assert_eq!((m.start(), m.end(), m.range()), (3, 6, 3..6));
    assert_eq!(
        (m.len(), m.is_empty(), m.as_bytes()),
        (3, false, &b"abc"[..])
    );
    // A lookbehind and a word boundary see the bytes before the start.
    let behind = Regex::new("(?<=a)b").unwrap();
    assert_eq!(
        behind.find_at(b"ab", 1).unwrap().map(|m| m.range()),
        Some(1..2)
    );
    assert!(!Regex::new("\\bb").unwrap().is_match_at(b"ab", 1).unwrap());
    let empty = Regex::new("").unwrap().find_at(b"ab", 2).unwrap().unwrap();
    assert_eq!((empty.range(), empty.is_empty()), (2..2, true));
    let error = Regex::new("a").unwrap().find_at(b"ab", 3).unwrap_err();
    assert_eq!(
        (error.code(), error.offset()),
        (PCRE2_ERROR_BADOFFSET, None)
    );
    assert!(Regex::new("a").unwrap().is_match_at(b"ab", 3).is_err());
}

#[test]
#[cfg_attr(target_family = "wasm", ignore = "no threads in wasm")]
fn search_from_threads() {
    let regex = Regex::new("(\\d+)-(\\d+)").unwrap();
    let copy = regex.clone();
    std::thread::scope(|scope| {
        // More threads than lists of blocks, so some searches make blocks
        // of their own and iterators give blocks back to other lists.
        for i in 0..24usize {
            let regex = if i % 2 == 0 { &regex } else { &copy };
            scope.spawn(move || {
                for j in 0..200usize {
                    let subject = format!("{}x{i}-{j}", "y".repeat(j));
                    let m = regex.find(subject.as_bytes()).unwrap().unwrap();
                    assert_eq!(m.start(), j + 1);
                    assert_eq!(m.as_bytes(), format!("{i}-{j}").as_bytes());
                    let all = regex.find_iter(b"1-2 3-4 5-6").count();
                    assert_eq!(all, 3);
                }
            });
        }
    });
    assert!(regex.is_match(b"1-2").unwrap());
}

#[test]
fn pattern_and_helpers() {
    let regex = Regex::new("a(b)").unwrap();
    assert_eq!(regex.as_str(), "a(b)");
    assert_eq!(format!("{regex:?}"), "Regex(\"a(b)\")");
    assert_eq!(MatchData::from_pattern(regex.code()).ovector_count(), 2);
    let error = Regex::new("(abc").unwrap_err();
    assert_eq!((error.code(), error.offset()), (114, Some(4)));
    assert_eq!(escape("a.b*c#d-e"), r"\Qa.b*c#d-e\E");
    let literal = Regex::new(&escape("1+1=(2)")).unwrap();
    assert_eq!(find(&literal, b"x1+1=(2)"), Some((1, 8)));
    assert_eq!(version(), (10, 44));
}

fn groups(caps: &Captures<'_>) -> Vec<Option<(usize, usize)>> {
    (0..caps.len())
        .map(|i| caps.get(i).map(|m| (m.start(), m.end())))
        .collect()
}

#[test]
fn groups_by_number() {
    let regex = Regex::new("(a)(b)?(c)").unwrap();
    assert_eq!(regex.captures_len(), 4);
    let caps = regex.captures(b"ac").unwrap().unwrap();
    assert_eq!(
        groups(&caps),
        [Some((0, 2)), Some((0, 1)), None, Some((1, 2))]
    );
    assert_eq!(
        (&caps[0], &caps[3], caps.is_empty()),
        (&b"ac"[..], &b"c"[..], false)
    );
    assert!(caps.get(4).is_none() && caps.get(usize::MAX).is_none());
    let mut locations = regex.capture_locations();
    regex.captures_read(&mut locations, b"ac").unwrap();
    assert_eq!(locations.get(3), Some((1, 2)));
    assert!(locations.get(4).is_none() && locations.get(usize::MAX / 2 + 1).is_none());
    assert!(locations.get(usize::MAX).is_none());
    assert!(regex.captures(b"ab").unwrap().is_none());
    // An unset group at the end still has its slot.
    let caps = Regex::new("(a)|(b)")
        .unwrap()
        .captures(b"a")
        .unwrap()
        .unwrap();
    assert_eq!(groups(&caps), [Some((0, 1)), Some((0, 1)), None]);
}

#[test]
fn groups_by_name() {
    let regex = Regex::new(r"(?<y>\d{4})-(?<m>\d\d)").unwrap();
    let names: Vec<_> = regex.capture_names().collect();
    assert_eq!(names, [None, Some("y"), Some("m")]);
    assert_eq!(regex.capture_names().len(), 3);
    assert_eq!(regex.capture_names().next_back(), Some(Some("m")));
    let caps = regex.captures(b"x2024-05").unwrap().unwrap();
    assert_eq!(groups(&caps), [Some((1, 8)), Some((1, 5)), Some((6, 8))]);
    assert_eq!((&caps["y"], &caps["m"]), (&b"2024"[..], &b"05"[..]));
    assert!(caps.name("d").is_none());
    assert_eq!(
        format!("{caps:?}"),
        "Captures({0: Some(\"2024-05\"), \"y\": Some(\"2024\"), \"m\": Some(\"05\")})"
    );
    let caps = Regex::new("(?<n>a)|b")
        .unwrap()
        .captures(b"b")
        .unwrap()
        .unwrap();
    assert!(caps.name("n").is_none());
    let names = Regex::new("(?<a>x)(y)(?<b>z)").unwrap();
    let list: Vec<_> = names.capture_names().collect();
    assert_eq!(list, [None, Some("a"), None, Some("b")]);
}

#[test]
fn duplicate_names_and_branch_reset() {
    // The first group with the name that is set, as pcre2_substring_get_byname().
    let either = Regex::new("(?J)(?<n>a)|(?<n>b)").unwrap();
    let caps = either.captures(b"b").unwrap().unwrap();
    assert_eq!(groups(&caps), [Some((0, 1)), None, Some((0, 1))]);
    assert_eq!(caps.name("n").map(|m| m.range()), Some(0..1));
    let both = Regex::new("(?J)(?<n>a)?(?<n>b)").unwrap();
    assert_eq!(&both.captures(b"ab").unwrap().unwrap()["n"], b"a");
    let names: Vec<_> = both.capture_names().collect();
    assert_eq!(names, [None, Some("n"), Some("n")]);
    let reset = Regex::new("(?|(?<x>a)|(?<x>b))").unwrap();
    assert_eq!(reset.captures_len(), 2);
    let caps = reset.captures(b"b").unwrap().unwrap();
    assert_eq!(groups(&caps), [Some((0, 1)), Some((0, 1))]);
    assert_eq!(&caps["x"], b"b");
}

#[test]
fn reused_locations() {
    let three = Regex::new("(a)(b)(c)").unwrap();
    let one = Regex::new("(b)").unwrap();
    let mut locs = three.capture_locations();
    assert_eq!((locs.len(), locs.get(0)), (4, None));
    let m = three.captures_read(&mut locs, b"abc").unwrap().unwrap();
    assert_eq!((m.range(), locs.get(3)), (0..3, Some((2, 3))));
    assert_eq!(
        format!("{locs:?}"),
        "CaptureLocations([Some((0, 3)), Some((0, 1)), Some((1, 2)), Some((2, 3))])"
    );
    // Locations of another pattern are replaced with ones that fit.
    let m = one
        .captures_read_at(&mut locs, b"abcb", 2)
        .unwrap()
        .unwrap();
    assert_eq!(
        (m.range(), locs.len(), locs.get(1)),
        (3..4, 2, Some((3, 4)))
    );
    assert!(one.captures_read(&mut locs, b"xyz").unwrap().is_none());
    assert_eq!(locs.get(0), None);
    assert_eq!(locs.clone().get(0), None);
    // A clone has the offsets of the last match.
    one.captures_read(&mut locs, b"ab").unwrap();
    assert_eq!(locs.clone().get(1), Some((1, 2)));
    let error = one.captures_read_at(&mut locs, b"b", 2).unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_BADOFFSET);
}

fn all(regex: &Regex, subject: &[u8]) -> Vec<(usize, usize)> {
    regex
        .find_iter(subject)
        .map(|m| m.map(|m| (m.start(), m.end())).unwrap())
        .collect()
}

#[test]
fn iterators_give_the_matches_of_a_global_search() {
    assert_eq!(
        all(&Regex::new("a*").unwrap(), b"baaab"),
        [(0, 0), (1, 4), (4, 4), (5, 5)]
    );
    // A CRLF is one newline, so no empty match falls between its bytes.
    let empty = Regex::new("").unwrap();
    assert_eq!(
        all(&empty, b"a\r\nb"),
        [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]
    );
    let crlf = build("", |b| b.crlf(true));
    assert_eq!(all(&crlf, b"a\r\nb"), [(0, 0), (1, 1), (3, 3), (4, 4)]);
    // In UTF the search moves on by characters.
    let utf = build("", |b| b.utf(true));
    assert_eq!(all(&utf, "éx".as_bytes()), [(0, 0), (2, 2), (3, 3)]);
    // `\K` in a lookaround gives matches that end before they start. The
    // original finds some of them twice, and so does the port.
    let ahead = build(r"(?=ab\K)", |b| {
        b.extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)
    });
    assert_eq!(all(&ahead, b"abab"), [(2, 0), (4, 2), (4, 2)]);
    let behind = build(r"(?<=\Ka)", |b| {
        b.extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)
    });
    assert_eq!(all(&behind, b"aaa"), [(0, 1), (0, 1), (1, 2), (2, 3)]);
    let first = ahead.find_iter(b"abab").next().unwrap().unwrap();
    assert_eq!(first.as_bytes(), b"");
    // After `\C` a search can start inside a character, and the repeat of
    // a cluster can end before its start. The iterators end there.
    let half = build(r"\A\C|\X?(?!x)", |b| {
        b.utf(true).extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)
    });
    assert_eq!(all(&half, "éx".as_bytes()).len(), 2);
    assert_eq!(half.captures_iter("éx".as_bytes()).count(), 2);
    let bytes = build(r"\C+\C\C*?", |b| b.utf(true));
    assert!(bytes.find_iter("😀".as_bytes()).count() < 5);
}

#[test]
fn iterators_end_after_an_error() {
    let regex = build("x", |b| b.utf(true));
    let mut matches = regex.find_iter(b"\xffx");
    let error = matches.next().unwrap().unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(0));
    assert!(matches.next().is_none());
    assert!(matches.next().is_none());

    let mut captures = regex.captures_iter(b"x\xff");
    assert!(captures.next().unwrap().unwrap_err().code() < 0);
    assert!(captures.next().is_none());
    // A limit stops a search in the middle of the subject.
    let limited = build(r"\d|(a+)+$", |b| b.match_limit(1000));
    let mut matches = limited.find_iter(b"1 aaaaaaaaaaaaaaaaaaaaaaaaab");
    assert_eq!(matches.next().unwrap().unwrap().range(), 0..1);
    let error = matches.next().unwrap().unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_MATCHLIMIT);
    assert!(matches.next().is_none());
}

#[test]
fn captures_iter_keeps_the_groups_of_each_match() {
    let regex = Regex::new(r"(\d)(x)?").unwrap();
    let found: Vec<Captures> = regex.captures_iter(b"1x2").map(Result::unwrap).collect();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].get(0).unwrap().range(), 0..2);
    assert_eq!(found[0].get(2).unwrap().as_bytes(), b"x");
    assert_eq!(found[1].get(1).unwrap().as_bytes(), b"2");
    assert!(found[1].get(2).is_none());
}

#[test]
fn replacements() {
    let group = Regex::new("(b)").unwrap();
    assert_eq!(&*group.replace(b"abc", b"[$1a]").unwrap(), b"a[ba]c");
    // A result longer than the first buffer takes a second call.
    let a = Regex::new("a").unwrap();
    assert_eq!(&*a.replace_all(b"aaaa", b"xyz").unwrap(), b"xyzxyzxyzxyz");
    assert_eq!(&*a.replace(b"aaaa", b"xyz").unwrap(), b"xyzaaa");
    let many = a.replace_all(&[b'a'; 1000], b"xyz").unwrap();
    assert_eq!(&*many, &b"xyz".repeat(1000)[..]);
    let long = vec![b'y'; 5000];
    let result = a.replace_all(b"aa", &long).unwrap();
    assert_eq!(result.len(), 10_000);
    let plus = Regex::new("a+").unwrap();
    assert_eq!(&*plus.replace_all(b"baaab", b"").unwrap(), b"bb");
    let star = Regex::new("a*").unwrap();
    assert_eq!(&*star.replace_all(b"baaab", b"-").unwrap(), b"-b--b-");
    assert_eq!(&*star.replace_all(b"", b"-").unwrap(), b"-");
    // Without a match the result is the subject itself.
    let none = Regex::new("z").unwrap();
    for result in [none.replace(b"abc", b"x"), none.replace_all(b"abc", b"x")] {
        assert!(matches!(result, Ok(Cow::Borrowed(b"abc"))));
    }
    let extended = Regex::new("(a)|b").unwrap();
    let options = PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED;
    assert_eq!(
        extended
            .substitute(b"ab", br"${1:+yes:no}\U$0", options)
            .unwrap(),
        b"yesAnoB"
    );
}

#[test]
fn replacement_errors() {
    let error = Regex::new("(a)")
        .unwrap()
        .replace(b"abc", b"x$2y")
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Substitute);
    assert_eq!(error.code(), PCRE2_ERROR_NOSUBSTRING);
    assert_eq!(error.offset(), Some(3));

    // The original gives no offset for a replacement that is no valid
    // UTF-8, and the port finds it.
    let utf = build("a", |b| b.utf(true));
    let error = utf.replace(b"abc", b"ok\xff").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Substitute);
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(2));
    let error = utf.replace(b"x\xffa", b"b").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Match);
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(1));
    // As in the original, a bad replacement is an error without a match
    // and before a bad subject.
    for subject in [&b"xyz"[..], b"x\xffa"] {
        let error = utf.replace_all(subject, b"ok\xff").unwrap_err();
        assert_eq!(
            (error.kind(), error.offset()),
            (ErrorKind::Substitute, Some(2))
        );
    }
    let raw = utf.substitute(b"xyz", b"ok\xff", 0).unwrap_err();
    assert_eq!((raw.kind(), raw.offset()), (ErrorKind::Substitute, Some(2)));

    let error = Regex::new("a")
        .unwrap()
        .substitute(b"a", b"b", PCRE2_SUBSTITUTE_MATCHED)
        .unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_NULL);
}

/// The parts that `split` gives, joined with `|`.
fn parts(pattern: &str, subject: &[u8]) -> String {
    let regex = Regex::new(pattern).unwrap();
    let parts: Vec<_> = regex.split(subject).map(Result::unwrap).collect();
    String::from_utf8(parts.join(&b'|')).unwrap()
}

#[test]
fn splitting() {
    assert_eq!(parts(",", b"a,b,,c"), "a|b||c");
    assert_eq!(parts(",", b",a,"), "|a|");
    assert_eq!(parts(",", b"abc"), "abc");
    assert_eq!(parts(",", b""), "");
    assert_eq!(parts("", b"abc"), "|a|b|c|");
    assert_eq!(parts("", b""), "|");
    // The empty match right after another one separates nothing.
    assert_eq!(parts(r"\s*", b"ab c"), "|a|b|c|");
    assert_eq!(parts("a*", b"baaab"), "|b|b|");
    // The search tries the place of an empty match again.
    assert_eq!(parts("|a", b"ab"), "||b|");
    assert_eq!(parts("(?=b)", b"abab"), "a|ba|b");
    assert_eq!(parts(r"a\K,", b"b,a,c"), "b,a|c");
    assert_eq!(parts("(*UTF)", "añb".as_bytes()), "|a|ñ|b|");
    let mut none = Regex::new("x").unwrap().split(b"").collect::<Vec<_>>();
    assert_eq!(none.pop(), Some(Ok(&b""[..])));
    assert!(none.is_empty());
}

#[test]
fn splitting_into_a_number_of_parts() {
    let comma = Regex::new(",").unwrap();
    let parts = |limit| -> Vec<&[u8]> {
        let parts = comma.splitn(b"a,b,c", limit);
        assert_eq!(parts.size_hint(), (0, Some(limit)));
        parts.map(Result::unwrap).collect()
    };
    assert_eq!(parts(0), [&b""[..]; 0]);
    assert_eq!(parts(1), [&b"a,b,c"[..]]);
    assert_eq!(parts(2), [&b"a"[..], b"b,c"]);
    assert_eq!(parts(3), [&b"a"[..], b"b", b"c"]);
    assert_eq!(parts(9), [&b"a"[..], b"b", b"c"]);
    let mut ended = comma.splitn(b"a", 5);
    assert_eq!(ended.next(), Some(Ok(&b"a"[..])));
    assert_eq!(ended.next(), None);
    assert_eq!(ended.next(), None);
}

#[test]
fn splitting_ends_after_an_error() {
    let utf = build(",", |b| b.utf(true));
    let mut parts = utf.split(b"a,\xff");
    let error = parts.next().unwrap().unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(2));
    assert!(parts.next().is_none());
    let mut parts = utf.splitn(b"a,\xff", 3);
    assert!(parts.next().unwrap().is_err());
    assert!(parts.next().is_none());
    // A limit of one part searches nothing.
    assert_eq!(utf.splitn(b"\xff", 1).next(), Some(Ok(&b"\xff"[..])));
}

/// The patterns and subjects whose matches `\K` puts out of order, and some
/// that are in order.
const PLACES: [(&str, &[u8]); 10] = [
    (r"(?=ab\K)", b"xabxab"),
    (r"(?<=\Ka)", b"aab"),
    (r"(?<=\Kab)c|b", b"babcb"),
    (r"(?<=\K.)(?=b)", b"abab"),
    (r"(?=\K)", b"ab"),
    (r"(?<=\K..)", b"abcd"),
    (r"a*", b"baaab"),
    (r"a|", b"baab"),
    (r"(*CRLF)^", b"a\r\n\r\nb"),
    (r"(?m)(*ANYCRLF)$", b"a\r\nb\r\n"),
];

#[test]
fn a_function_replaces_as_a_plain_replacement_does() {
    for (pattern, subject) in PLACES {
        let Ok(regex) = RegexBuilder::new()
            .extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)
            .build(pattern)
        else {
            continue;
        };
        let all = regex.replace_all(subject, b"<$0>");
        let with = |found: &Captures<'_>| [b"<", found.get(0).unwrap().as_bytes(), b">"].concat();
        assert_eq!(regex.replace_all_with(subject, with), all, "{pattern}");
        let first = regex.replace(subject, b"<$0>");
        assert_eq!(regex.replace_with(subject, with), first, "{pattern}");
        // The parts and the matches together are the subject, and both
        // calls fail for the same matches.
        let parts: Result<Vec<_>, _> = regex.split(subject).collect();
        assert_eq!(parts.is_err(), all.is_err(), "{pattern}");
        if let Err(error) = parts {
            assert_eq!(error.code(), PCRE2_ERROR_BADSUBSPATTERN, "{pattern}");
        }
    }
}

#[test]
fn replacements_by_a_function() {
    let pair = Regex::new(r"(?<key>\w+)=(\w*)").unwrap();
    let subject = b"a=1, b=, c=3.";
    let swap = |found: &Captures<'_>| [&found[2], b"=", &found["key"]].concat();
    let swapped = pair.replace_all_with(subject, swap).unwrap();
    assert_eq!(&*swapped, b"1=a, =b, 3=c.");
    let swapped = pair.replace_with(subject, swap).unwrap();
    assert_eq!(&*swapped, b"1=a, b=, c=3.");
    // The result is no template, and a string can be one.
    let plain = pair.replace_all_with(subject, |_| "$1").unwrap();
    assert_eq!(&*plain, b"$1, $1, $1.");
    let same = pair.replace_all_with(b"none", |_| -> &str { unreachable!() });
    assert!(matches!(same.unwrap(), Cow::Borrowed(b"none")));
    // The function can search with the pattern that calls it.
    let nested = pair.replace_all_with(b"x=y", |_| pair.replace(b"k=v", b"$2").unwrap());
    assert_eq!(&*nested.unwrap(), b"v");
}

#[test]
fn the_calls_of_a_function_share_the_limits_of_one_search() {
    let word = RegexBuilder::new().work_limit(2_000).build(r"\w").unwrap();
    assert!(word.replace_all_with(b"abc", |_| "").is_ok());
    let error = word
        .replace_all_with(&b"a".repeat(5_000), |_| "")
        .unwrap_err();
    assert!(error.is_work_limit());
    // The time of the function counts, and the next search looks at once.
    let stop = Stop::new();
    let mut calls = 0;
    let error = Regex::new(r"\w")
        .unwrap()
        .until(&stop)
        .replace_all_with(b"abc", |_| {
            calls += 1;
            stop.cancel();
            ""
        })
        .unwrap_err();
    assert!(error.is_cancelled());
    assert_eq!(calls, 1);
}

#[test]
fn patterns_of_bytes() {
    let regex = Regex::from_bytes(b"\xff(?<n>[\x80-\x90])").unwrap();
    assert_eq!(find(&regex, b"a\xff\x85"), Some((1, 3)));
    for regex in [&regex, &regex.clone()] {
        assert_eq!(regex.as_bytes(), b"\xff(?<n>[\x80-\x90])");
        assert_eq!(regex.as_str(), "\u{fffd}(?<n>[\u{fffd}-\u{fffd}])");
    }
    let text = Regex::from_bytes("ñ+".as_bytes()).unwrap();
    assert_eq!((text.as_str(), text.as_bytes()), ("ñ+", "ñ+".as_bytes()));
    assert_eq!(Regex::new("ñ+").unwrap().as_bytes(), "ñ+".as_bytes());
    let error = RegexBuilder::new()
        .utf(true)
        .build_bytes(b"ab\xff")
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Compile);
    assert_eq!(error.code(), PCRE2_ERROR_UTF8_ERR21);
    assert_eq!(error.offset(), Some(2));
}

#[test]
fn the_work_of_a_search_is_enough_for_it() {
    let subjects: [&[u8]; 6] = [
        b"",
        b"abc",
        b"ababababababababab-",
        &b"ab".repeat(70),
        &b"a".repeat(200),
        &[b"b".repeat(500), b"-abc".to_vec()].concat(),
    ];
    for pattern in [
        "",
        "c",
        "(?:a|b)*?-",
        "(?:a|b)+c",
        r"^(\w)+$",
        r"(\w)\1-",
        ".*+-a",
        "(*UTF).-",
        r"(?=(\w+))\1-",
        "(?s)(a(?1)?b)",
        "[^-]++abc",
        "x|-",
    ] {
        let regex = Regex::new(pattern).unwrap();
        for subject in subjects {
            let work = regex.work(subject).unwrap();
            assert_eq!(regex.work(subject), Ok(work));
            let limited = |limit| build(pattern, |b| b.work_limit(limit)).is_match(subject);
            assert_eq!(limited(work), regex.is_match(subject), "{pattern}");
            // The number is no more than a few units above the least limit.
            if work > 200 {
                let error = limited(work - 130).unwrap_err();
                assert!(error.is_work_limit(), "{pattern}");
            }
        }
    }
    let error = build("(?:a|a)+b", |b| b.work_limit(1_000))
        .work(&[&b"a".repeat(100)[..], b"-b"].concat())
        .unwrap_err();
    assert!(error.is_work_limit());
}

#[test]
fn escaped_text_matches_itself_with_any_options() {
    let texts = [
        "",
        "a.b",
        "$1.50",
        "a b\t#c\n",
        "x\u{85}y\u{2028}z",
        r"\E",
        r"a\Eb\E",
        r"\\E",
        "end\\",
        r"\Q",
        "[-]{}^|()?*+",
    ];
    let options: [fn(&mut RegexBuilder) -> &mut RegexBuilder; 4] = [
        |b| b,
        |b| b.extended(true),
        |b| b.extended(true).utf(true),
        |b| b.options(PCRE2_EXTENDED_MORE).caseless(true),
    ];
    for text in texts {
        for set in options {
            let regex = build(&escape(text), set);
            let found = find(&regex, text.as_bytes());
            assert_eq!(found, Some((0, text.len())), "{text:?}");
            assert_eq!(find(&regex, b"<>"), text.is_empty().then_some((0, 0)));
        }
    }
    assert_eq!(escape("a b"), r"\Qa b\E");
}

#[test]
fn debug_leaves_out_the_subject() {
    let regex = Regex::new("b+").unwrap();
    let found = regex.find(b"abbc\xff").unwrap().unwrap();
    assert_eq!(
        format!("{found:?}"),
        r#"Match { start: 1, end: 3, bytes: "bb" }"#
    );
    let mut matches = regex.find_iter(b"abc");
    assert_eq!(
        format!("{matches:?}"),
        r#"Matches(Walk { regex: Regex("b+"), subject_len: 3, next: Some(0) })"#
    );
    matches.next();
    matches.next();
    assert!(format!("{matches:?}").ends_with("next: None })"));
    let captures = regex.captures_iter(b"");
    assert!(format!("{captures:?}").starts_with("CaptureMatches(Walk {"));
}

#[test]
#[cfg_attr(panic = "abort", ignore = "a panic aborts the tests")]
fn a_panic_leaves_the_pattern_usable() {
    let regex = Regex::new("a").unwrap();
    let result = std::panic::catch_unwind(|| {
        let _found = regex.find(b"a");
        panic!("in the caller");
    });
    assert!(result.is_err());
    assert_eq!(find(&regex, b"ba"), Some((1, 2)));
}

#[test]
fn iterators_at_the_edges() {
    // `\C` splits a character, and the search after it goes on inside the
    // character, as in a global substitution of the original.
    let byte = build(r"\C", |b| b.utf(true));
    assert_eq!(
        all(&byte, "aéb".as_bytes()),
        [(0, 1), (1, 2), (2, 3), (3, 4)]
    );
    // With PCRE2_MATCH_INVALID_UTF a bad byte is skipped.
    let invalid = build("a|", |b| b.options(PCRE2_MATCH_INVALID_UTF));
    let subject = b"a\xffa";
    assert_eq!(all(&invalid, subject), [(0, 1), (1, 1), (2, 3), (3, 3)]);
    assert_eq!(
        &*invalid.replace_all(subject, b"<>").unwrap(),
        b"<><>\xff<><>"
    );
    let groups = invalid.captures_iter(subject).count();
    assert_eq!(groups, 4);
    // An empty subject has the one empty match.
    let star = Regex::new("x*").unwrap();
    assert_eq!(all(&star, b""), [(0, 0)]);
    assert_eq!(star.captures_iter(b"").count(), 1);
    assert_eq!(all(&Regex::new("x").unwrap(), b""), []);
    // `\G` and PCRE2_ANCHORED stop at the first gap.
    assert_eq!(all(&Regex::new(r"\Ga").unwrap(), b"aaba"), [(0, 1), (1, 2)]);
    let anchored = build("a", |b| b.options(PCRE2_ANCHORED));
    assert_eq!(all(&anchored, b"aaba"), [(0, 1), (1, 2)]);
}

#[test]
fn offsets_out_of_place() {
    let utf = build("a", |b| b.utf(true));
    let error = utf.find_at("éa".as_bytes(), 1).unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_BADUTFOFFSET);
    let error = utf.find_at(b"a", usize::MAX).unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_BADOFFSET);
}

#[test]
fn a_match_that_ends_before_it_starts() {
    let ahead = build(r"(?=ab\K)", |b| {
        b.extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK)
    });
    let subject = b"ab";
    let found = ahead.find(subject).unwrap().unwrap();
    assert_eq!((found.start(), found.end()), (2, 0));
    assert_eq!(found.range(), 2..2);
    assert_eq!(&subject[found.range()], b"");
    assert!(found.is_empty());
    let caps = ahead.captures(subject).unwrap().unwrap();
    assert_eq!(&caps[0], b"");
    let error = ahead.replace_all(subject, b"<>").unwrap_err();
    assert_eq!(error.code(), PCRE2_ERROR_BADSUBSPATTERN);
}

#[test]
fn groups_of_many_matches_share_one_block() {
    // Each item has its offsets alone, so the items of a long subject take
    // little memory together.
    let pair = Regex::new(r"(\w)(\d)").unwrap();
    let subject = b"a1 ".repeat(10_000);
    let all: Vec<_> = pair.captures_iter(&subject).map(Result::unwrap).collect();
    assert_eq!(all.len(), 10_000);
    assert_eq!(all[9_999].get(2).unwrap().range(), 29_998..29_999);
    let copy = all[5].clone();
    assert_eq!(&copy[1], b"a");
}

#[test]
fn a_regex_is_small_to_move() {
    assert!(std::mem::size_of::<Regex>() <= 8 * std::mem::size_of::<usize>());
}

#[test]
fn limits_stop_every_kind_of_search() {
    let regex = build("(a+)+$", |b| b.match_limit(10));
    let subject = [&[b'a'; 20][..], b"b"].concat();
    let code = |error: Error| (error.kind(), error.code());
    let limit = (ErrorKind::Match, PCRE2_ERROR_MATCHLIMIT);
    assert_eq!(code(regex.captures(&subject).unwrap_err()), limit);
    let mut locations = regex.capture_locations();
    assert_eq!(
        code(regex.captures_read(&mut locations, &subject).unwrap_err()),
        limit
    );
    let mut captures = regex.captures_iter(&subject);
    assert_eq!(code(captures.next().unwrap().unwrap_err()), limit);
    assert!(captures.next().is_none());
    assert_eq!(code(regex.replace(&subject, b"x").unwrap_err()), limit);
    assert_eq!(code(regex.replace_all(&subject, b"x").unwrap_err()), limit);
    let global = PCRE2_SUBSTITUTE_GLOBAL;
    assert_eq!(
        code(regex.substitute(&subject, b"x", global).unwrap_err()),
        limit
    );
    assert_eq!(code(regex.is_match(&subject).unwrap_err()), limit);
    // A limit after some replacements gives no part of the result.
    let regex = build(r"\d|(a+)+$", |b| b.match_limit(1000));
    let subject = [&b"1 "[..], &[b'a'; 25], b"b"].concat();
    assert_eq!(code(regex.replace_all(&subject, b"x").unwrap_err()), limit);
    assert_eq!(
        code(regex.substitute(&subject, b"x", global).unwrap_err()),
        limit
    );
    let first = [&b"x "[..], &subject[2..]].concat();
    assert_eq!(&*regex.replace(&subject, b"x").unwrap(), &first[..]);
}

#[test]
#[should_panic(expected = "no group at index '2'")]
fn a_missing_group_by_index_panics() {
    let regex = Regex::new("(a)|(b)").unwrap();
    let captures = regex.captures(b"a").unwrap().unwrap();
    let _ = &captures[2];
}

#[test]
#[should_panic(expected = "no group named 'n'")]
fn a_missing_group_by_name_panics() {
    let regex = Regex::new("(?<m>a)").unwrap();
    let captures = regex.captures(b"a").unwrap().unwrap();
    let _ = &captures["n"];
}

#[test]
fn unknown_extra_options_are_a_compile_error() {
    // pcre2_compile.c checks the extra options of the context against the
    // public ones and gives error 117 at offset 0.
    for bits in [0x8000_0000, 0x0080_0000] {
        let error = RegexBuilder::new()
            .extra_options(bits)
            .build("abc")
            .unwrap_err();
        assert_eq!(
            (error.kind(), error.code(), error.offset()),
            (ErrorKind::Compile, 117, Some(0))
        );
    }
}

mod callouts {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    #[test]
    fn a_callout_sees_its_text_and_position() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let regex = build(r#"(\d+)(?C"num")-(\w+)(?C"word")"#, |b| {
            b.callout(move |block| {
                let text = String::from_utf8_lossy(block.callout_string.unwrap_or_default());
                let group = block.capture_last;
                log.lock()
                    .unwrap()
                    .push((text.into_owned(), group, block.current_position));
                0
            })
        });
        assert_eq!(find(&regex, b"x 12-ab"), Some((2, 7)));
        let seen = seen.lock().unwrap();
        assert_eq!(*seen, [("num".into(), 1, 4), ("word".into(), 2, 7)]);
    }

    #[test]
    fn a_positive_result_backtracks_and_a_negative_one_is_an_error() {
        let byte = build(r"\b(\d+)(?C1)\b", |b| {
            b.callout(|block| {
                let start = block.offset_vector.get(2).unwrap();
                let digits = &block.subject[start..block.current_position];
                let value = std::str::from_utf8(digits).unwrap().parse::<u32>();
                value.map_or(1, |value| i32::from(value > 255))
            })
        });
        assert_eq!(find(&byte, b"300 42"), Some((4, 6)));
        assert_eq!(find(&byte, b"256 999"), None);
        assert_eq!(find(&byte, b"4294967296 7"), Some((11, 12)));

        let stop = build("a(?C2)b", |b| b.callout(|_| PCRE2_ERROR_CALLOUT));
        let error = stop.find(b"xab").unwrap_err();
        assert_eq!(
            (error.kind(), error.code(), error.offset()),
            (ErrorKind::Match, PCRE2_ERROR_CALLOUT, None)
        );
        assert_eq!(find(&stop, b"xb"), None);

        // PCRE2_ERROR_NOMATCH ends the search with no match, the match at
        // 4 too.
        let end = build("a(?C1)b", |b| b.callout(|_| PCRE2_ERROR_NOMATCH));
        assert_eq!(find(&end, b"xab ab"), None);
        assert!(!end.is_match(b"ab").unwrap());

        // The other codes of the library are reserved and give
        // PCRE2_ERROR_CALLOUT. The codes from PCRE2_ERROR_CALLOUT_MAX down
        // belong to the application and pass through.
        for (code, error) in [
            (PCRE2_ERROR_PARTIAL, PCRE2_ERROR_CALLOUT),
            (PCRE2_ERROR_CALLOUT_MAX + 1, PCRE2_ERROR_CALLOUT),
            (PCRE2_ERROR_CALLOUT_MAX, PCRE2_ERROR_CALLOUT_MAX),
            (-5000, -5000),
        ] {
            let end = build("a(?C1)b", move |b| b.callout(move |_| code));
            assert_eq!(end.find(b"xab ab").unwrap_err().code(), error);
        }
    }

    #[test]
    fn replacements_and_automatic_callouts_call_the_function() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let mut builder = RegexBuilder::new();
        builder.callout(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            0
        });
        let regex = builder.clone().build("o(?C)").unwrap();
        let replaced = regex.replace_all(b"foo", b"0").unwrap();
        assert_eq!(&*replaced, b"f00");
        assert_eq!(calls.swap(0, Ordering::Relaxed), 2);

        // Before `a`, before `b` and at the end, as `pcre2test` shows with
        // /auto_callout on the original.
        let auto = builder.options(PCRE2_AUTO_CALLOUT).build("ab").unwrap();
        assert_eq!(find(&auto, b"ab"), Some((0, 2)));
        assert_eq!(calls.load(Ordering::Relaxed), 3);
        assert_eq!(format!("{builder:?}").matches("Callout").count(), 1);
    }

    #[test]
    #[cfg_attr(panic = "abort", ignore = "a panic aborts the tests")]
    fn a_panic_in_a_callout_leaves_the_regex_usable() {
        let armed = Arc::new(AtomicBool::new(true));
        let trap = Arc::clone(&armed);
        let regex = build("a(?C1)b", |b| {
            b.callout(move |_| {
                if trap.swap(false, Ordering::Relaxed) {
                    panic!("callout");
                }
                0
            })
        });
        let result = catch_unwind(AssertUnwindSafe(|| regex.find(b"ab")));
        assert!(result.is_err());
        assert_eq!(find(&regex, b"xab"), Some((1, 3)));
    }

    #[test]
    fn a_callout_can_search_with_its_own_regex() {
        // Each search keeps a list of blocks locked, so the nested ones take
        // the other lists and then new blocks. The iterators give their
        // blocks back to a free list or drop them. Statics, since a regex
        // that its own callout kept would never be freed.
        static DEPTH: AtomicUsize = AtomicUsize::new(0);
        static THIS: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let regex = build("a(?C1)b", |b| {
            b.callout(|_| {
                if DEPTH.fetch_add(1, Ordering::Relaxed) < 40 {
                    let regex = THIS.get().unwrap();
                    assert_eq!(find(regex, b"ab"), Some((0, 2)));
                    assert!(regex.is_match(b"ab").unwrap());
                    assert_eq!(regex.find_iter(b"ab").count(), 1);
                }
                0
            })
        });
        assert!(THIS.set(regex).is_ok());
        assert_eq!(find(THIS.get().unwrap(), b"xab"), Some((1, 3)));
        assert!(DEPTH.load(Ordering::Relaxed) > 40);
    }
}
