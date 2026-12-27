//! Tests of the DFA matcher. The expected values come from the library of
//! the original.

use super::*;
use crate::compile::compile;
use crate::r#match::callout::CalloutBlock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// The result of a DFA match: the return code and the offsets of the
/// matches, or of the part that a partial match has.
type Found = (i32, Vec<usize>);

/// What a test can set for a match.
struct Run<'a> {
    compile_options: u32,
    options: u32,
    offset: usize,
    pairs: u32,
    context: Option<&'a MatchContext>,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Run {
            compile_options: 0,
            options: 0,
            offset: 0,
            pairs: 10,
            context: None,
        }
    }
}

impl Run<'_> {
    fn found_in(&self, pattern: &[u8], subject: &[u8], workspace: &mut [i32]) -> Found {
        let code = compile(pattern, self.compile_options, None).unwrap();
        let mut data = MatchData::new(self.pairs);
        let rc = dfa_match(
            &code,
            subject,
            self.offset,
            self.options,
            &mut data,
            self.context,
            workspace,
        );
        let pairs = match rc {
            PCRE2_ERROR_PARTIAL => 1,
            0 => self.pairs as usize,
            rc => usize::try_from(rc).unwrap_or(0),
        };
        (rc, data.ovector()[..2 * pairs].to_vec())
    }

    fn found(&self, pattern: &[u8], subject: &[u8]) -> Found {
        self.found_in(pattern, subject, &mut [0; 1000])
    }
}

fn found(pattern: &[u8], subject: &[u8]) -> Found {
    Run::default().found(pattern, subject)
}

fn with_options(options: u32) -> Run<'static> {
    Run {
        options,
        ..Run::default()
    }
}

fn compiled_with(compile_options: u32) -> Run<'static> {
    Run {
        compile_options,
        ..Run::default()
    }
}

fn failed(rc: i32) -> Found {
    (rc, vec![])
}

#[test]
fn arguments_are_checked_like_in_the_original() {
    let rc = |run: Run, workspace: &mut [i32]| run.found_in(b"", b"ab", workspace).0;
    let mut workspace = [0; 1000];
    assert_eq!(
        rc(with_options(PCRE2_NO_JIT), &mut workspace),
        PCRE2_ERROR_BADOPTION
    );
    assert_eq!(rc(Run::default(), &mut [0; 19]), PCRE2_ERROR_DFA_WSSIZE);
    let beyond = Run {
        offset: 3,
        ..Run::default()
    };
    assert_eq!(rc(beyond, &mut workspace), PCRE2_ERROR_BADOFFSET);
    assert_eq!(
        rc(
            with_options(PCRE2_PARTIAL_SOFT | PCRE2_ENDANCHORED),
            &mut workspace
        ),
        PCRE2_ERROR_BADOPTION
    );
    assert_eq!(
        rc(compiled_with(PCRE2_MATCH_INVALID_UTF), &mut workspace),
        PCRE2_ERROR_DFA_UINVALID_UTF
    );

    // An offset limit needs the option of the pattern for it.
    let mut context = MatchContext::new();
    context.set_offset_limit(1);
    let limited = Run {
        context: Some(&context),
        ..Run::default()
    };
    assert_eq!(rc(limited, &mut workspace), PCRE2_ERROR_BADOFFSETLIMIT);

    // A limit beyond the subject is an error of its own.
    let mut context = MatchContext::new();
    context.set_offset_limit(3);
    let beyond = Run {
        context: Some(&context),
        ..Run::default()
    };
    assert_eq!(rc(beyond, &mut workspace), PCRE2_ERROR_BADOFFSETLIMITVALUE);

    // A restart needs the workspace of a partial match.
    for (which, count) in [(-1, 1), (2, 1), (0, 0), (1, 167)] {
        workspace[0] = which;
        workspace[1] = count;
        assert_eq!(
            rc(with_options(PCRE2_DFA_RESTART), &mut workspace),
            PCRE2_ERROR_DFA_BADRESTART
        );
    }

    // A subject in UTF-8 is checked, and so is the offset into it.
    let utf = |offset| Run {
        compile_options: PCRE2_UTF,
        offset,
        ..Run::default()
    };
    assert_eq!(utf(0).found(b"", b"a\xc3"), failed(PCRE2_ERROR_UTF8_ERR1));
    assert_eq!(
        utf(2).found(b"", b"a\xc3\xa9"),
        failed(PCRE2_ERROR_BADUTFOFFSET)
    );
}

#[test]
fn utf_matches_at_an_offset_look_back_to_the_subject_start() {
    // php-pcre: as in the matcher of frames. The results are the ones of
    // the original.
    let at = |offset| Run {
        compile_options: PCRE2_UTF,
        offset,
        ..Run::default()
    };
    let lines = "ab\ncé".as_bytes();
    assert_eq!(at(3).found(b"(*ANYCRLF)(?m)^.+$", lines), (1, vec![3, 6]));
    assert_eq!(at(3).found(b"(*ANYCRLF)(?m)^c", b"ab\rc"), (1, vec![3, 4]));
    let flags = "\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{1f1e9}".as_bytes();
    assert_eq!(at(4).found(br"\X", flags), (1, vec![4, 8]));
    assert_eq!(at(4).found(br"\X.", flags), (1, vec![4, 12]));
}

#[test]
fn groups_and_anchors_match_like_the_original() {
    assert_eq!(found(b"", b"abc"), (1, vec![0, 0]));
    assert_eq!(found(b"^$", b""), (1, vec![0, 0]));
    assert_eq!(found(b"^$", b"a"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(|)", b"ab"), (1, vec![0, 0]));
    assert_eq!(found(b"\\A\\z", b""), (1, vec![0, 0]));
    assert_eq!(found(b"\\Z", b"ab\n"), (1, vec![2, 2]));
    assert_eq!(found(b"\\z", b"ab\n"), (1, vec![3, 3]));

    let multiline = compiled_with(PCRE2_MULTILINE);
    assert_eq!(multiline.found(b"$", b"a\nb"), (1, vec![1, 1]));
    let from_one = |compile_options| Run {
        compile_options,
        offset: 1,
        ..Run::default()
    };
    assert_eq!(
        from_one(PCRE2_MULTILINE).found(b"^", b"a\nb"),
        (1, vec![2, 2])
    );
    assert_eq!(from_one(0).found(b"\\G", b"ab"), (1, vec![1, 1]));

    // An empty match can be refused, everywhere or at the start.
    assert_eq!(
        with_options(PCRE2_NOTEMPTY).found(b"", b"ab"),
        failed(PCRE2_ERROR_NOMATCH)
    );
    assert_eq!(
        with_options(PCRE2_NOTEMPTY_ATSTART).found(b"", b"ab"),
        (1, vec![1, 1])
    );

    // The same end of a match is found once.
    let one_pair = Run {
        pairs: 1,
        ..Run::default()
    };
    assert_eq!(one_pair.found(b"(?:|(?:|))", b"x"), (1, vec![0, 0]));
}

#[test]
fn all_matches_at_a_position_are_found_the_longest_first() {
    let plain = compiled_with(PCRE2_NO_AUTO_POSSESS);
    assert_eq!(
        plain.found(b"a*", b"aaa"),
        (4, vec![0, 3, 0, 2, 0, 1, 0, 0])
    );
    assert_eq!(
        plain.found(b"[a-c]{2,3}x?", b"abcx"),
        (3, vec![0, 4, 0, 3, 0, 2])
    );

    // A vector that is too small has the longest matches.
    let three_pairs = Run {
        pairs: 3,
        ..compiled_with(PCRE2_NO_AUTO_POSSESS)
    };
    assert_eq!(
        three_pairs.found(b"a*", b"aaaa"),
        (0, vec![0, 4, 0, 3, 0, 2])
    );

    // The shortest match ends the search.
    let shortest = Run {
        options: PCRE2_DFA_SHORTEST,
        ..compiled_with(PCRE2_NO_AUTO_POSSESS)
    };
    assert_eq!(shortest.found(b"a*", b"aaaa"), (1, vec![0, 0]));
}

#[test]
fn characters_types_and_classes_match_like_the_original() {
    assert_eq!(found(b"(?i)k+", b"Kk"), (1, vec![0, 2]));
    assert_eq!(found(b"\\w+\\s\\d", b"ab 1"), (1, vec![0, 4]));
    assert_eq!(found(b"a\\Rb", b"a\r\nb"), (1, vec![0, 4]));
    assert_eq!(found(b"a\\Cb", b"axb"), (1, vec![0, 3]));
    assert_eq!(
        compiled_with(PCRE2_DOTALL).found(b"a.b", b"a\r\nb"),
        failed(PCRE2_ERROR_NOMATCH)
    );

    let utf = compiled_with(PCRE2_UTF);
    assert_eq!(
        utf.found(b"\\X\\X", "e\u{301}a".as_bytes()),
        (1, vec![0, 4])
    );
    assert_eq!(
        utf.found(b"\\p{Lu}+", "a\u{c9}\u{c0}b".as_bytes()),
        (1, vec![1, 5])
    );
}

#[test]
fn items_without_support_are_errors() {
    assert_eq!(found(b"(a)\\1", b"aa"), failed(PCRE2_ERROR_DFA_UITEM));
    assert_eq!(found(b"a(*THEN)b", b"ab"), failed(PCRE2_ERROR_DFA_UITEM));
}

#[test]
fn partial_matches_go_on_in_a_restart() {
    let code = compile(b"abc\\d+", 0, None).unwrap();
    let mut data = MatchData::new(10);
    let mut workspace = [0; 1000];
    let mut run = |subject: &[u8], options| {
        let rc = dfa_match(&code, subject, 0, options, &mut data, None, &mut workspace);
        (rc, data.ovector()[..2].to_vec())
    };
    assert_eq!(
        run(b"xabc12", PCRE2_PARTIAL_HARD),
        (PCRE2_ERROR_PARTIAL, vec![1, 6])
    );
    assert_eq!(run(b"3x", PCRE2_DFA_RESTART), (1, vec![0, 1]));

    // A soft partial match prefers a complete one.
    assert_eq!(run(b"xabc12", PCRE2_PARTIAL_SOFT), (1, vec![1, 6]));

    // The first half of a newline of two at the end of the subject is a
    // partial match.
    let hard = with_options(PCRE2_PARTIAL_HARD);
    assert_eq!(hard.found(b"abc$", b"abc\r"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(
        hard.found(b"(*CRLF)abc$", b"abc\r"),
        (PCRE2_ERROR_PARTIAL, vec![0, 4])
    );
    assert_eq!(
        hard.found(b"(*CRLF)a.", b"a\r"),
        (PCRE2_ERROR_PARTIAL, vec![0, 2])
    );
}

#[test]
fn restart_has_no_more_states_than_a_list_has_room_for() {
    // The count of a restart is checked against the room of one list. In
    // 23 integers each list has room for 3 states, in 26 and 29 for 4.
    let code = compile(b"abcdef", 0, None).unwrap();
    let mut data = MatchData::new(10);
    let restart = |workspace: &mut [i32], data: &mut MatchData| {
        dfa_match(&code, b"def", 0, PCRE2_DFA_RESTART, data, None, workspace)
    };
    for (size, count, rc) in [
        (23, 3, 1),
        (26, 4, 1),
        (29, 4, 1),
        (23, 4, PCRE2_ERROR_DFA_BADRESTART),
        (26, 5, PCRE2_ERROR_DFA_BADRESTART),
        (29, 5, PCRE2_ERROR_DFA_BADRESTART),
    ] {
        let mut workspace = vec![0; size];
        let partial = dfa_match(
            &code,
            b"abc",
            0,
            PCRE2_PARTIAL_HARD,
            &mut data,
            None,
            &mut workspace,
        );
        assert_eq!(
            (partial, workspace[0], workspace[1]),
            (PCRE2_ERROR_PARTIAL, 0, 1)
        );
        let state = [workspace[2], workspace[3], workspace[4]];

        // The same state, repeated, in the second list.
        let room = (size - 2) / 6;
        let mut crafted = vec![0; size];
        crafted[0] = 1;
        crafted[1] = count;
        for k in 0..count as usize {
            let at = 2 + 3 * (room + k);
            if at + 3 <= size {
                crafted[at..at + 3].copy_from_slice(&state);
            }
        }
        assert_eq!(restart(&mut crafted, &mut data), rc, "{size} {count}");
    }
}

#[test]
fn small_workspace_is_an_error() {
    let run = compiled_with(PCRE2_NO_START_OPTIMIZE);
    let mut workspace = [0; 20];
    assert_eq!(
        run.found_in(b"a|b|c|d", b"d", &mut workspace),
        failed(PCRE2_ERROR_DFA_WSSIZE)
    );
    assert_eq!(
        run.found_in(b"a|b|c", b"c", &mut workspace),
        (1, vec![0, 1])
    );
}

#[test]
fn damaged_workspace_of_a_restart_does_not_panic() {
    // The states of a restart come from the caller. Whatever they are,
    // the match ends with some result.
    let patterns: [(u32, &[u8]); 4] = [
        (0, b"abc\\d+(?=x)|[a-z]{2,}z"),
        (PCRE2_UTF, b"(?>a+)(b|c)*+\\X\\R"),
        (0, b"^(a(?1)?b)$|(?(?=a)b|c)"),
        (PCRE2_UTF, b"z{3,5}\\p{L}+?"),
    ];
    let mut seed = 0x2545_f491_u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for (options, pattern) in patterns {
        let code = compile(pattern, options, None).unwrap();
        let length = code.real_code().code.len() as u32;
        let mut data = MatchData::new(4);
        for round in 0..2000 {
            // Room for 33 states in a list and for a 34th one after it.
            let mut workspace = [0; 203];
            for unit in workspace.iter_mut() {
                // Offsets inside the code, around it and far from it.
                let value = next();
                *unit = match value % 8 {
                    0 => value as i32,
                    1 => -((value >> 8) % (length + 4)).cast_signed(),
                    2 => i32::MIN + (value % 3).cast_signed(),
                    _ => ((value >> 8) % (length + 4)).cast_signed(),
                };
            }
            workspace[0] = round & 1;
            workspace[1] = 1 + (next() % 40).cast_signed();
            let partial = if round & 2 == 0 {
                0
            } else {
                PCRE2_PARTIAL_HARD
            };
            let options = PCRE2_DFA_RESTART | partial;
            dfa_match(
                &code,
                b"ab1\r\nzzab",
                0,
                options,
                &mut data,
                None,
                &mut workspace,
            );
        }
    }
}

#[test]
fn assertions_and_atomic_groups_match_like_the_original() {
    assert_eq!(found(b"a(?=b)", b"ab"), (1, vec![0, 1]));
    assert_eq!(found(b"a(?!b)", b"ab"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(?<=a)b", b"ab"), (1, vec![1, 2]));
    assert_eq!(found(b"(?<!a)b", b"ab"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(?>a+)b", b"aab"), (1, vec![0, 3]));
    assert_eq!(found(b"(?>a+)a", b"aaa"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(a)*+b", b"aab"), (1, vec![0, 3]));
    assert_eq!(found(b"(a)*+a", b"aaa"), failed(PCRE2_ERROR_NOMATCH));
    assert_eq!(found(b"(?(?=a)ab|cd)", b"cd"), (1, vec![0, 2]));
    assert_eq!(found(b"(a)(?(1)b|c)", b"ab"), failed(PCRE2_ERROR_DFA_UCOND));
}

#[test]
fn calls_of_groups_match_like_the_original() {
    assert_eq!(found(b"^(a(?1)?b)$", b"aabb"), (1, vec![0, 4]));
    assert_eq!(found(b"(?(R)a|b)(?R)?", b"ba"), (2, vec![0, 2, 0, 1]));
    assert_eq!(
        compiled_with(PCRE2_NO_AUTO_POSSESS).found(b"(?:(?1))+(a*)", b"aaa"),
        (4, vec![0, 3, 0, 2, 0, 1, 0, 0])
    );
    // A call at the same place again is a loop.
    assert_eq!(
        found(b"(a|(?R))*z", b"aaz"),
        failed(PCRE2_ERROR_RECURSELOOP)
    );
    // A call has room for 500 matches.
    let mut subject = vec![b'a'; 602];
    subject[0] = b'x';
    subject[601] = b'y';
    assert_eq!(
        compiled_with(PCRE2_NO_AUTO_POSSESS).found(b"x(?1)y(a*)", &subject),
        failed(PCRE2_ERROR_DFA_RECURSE)
    );
}

#[test]
fn limits_end_a_match_like_in_the_original() {
    let limited =
        |set: fn(&mut MatchContext, u32) -> i32, limit, pattern: &[u8], subject: &[u8]| {
            let mut context = MatchContext::new();
            set(&mut context, limit);
            let run = Run {
                context: Some(&context),
                ..Run::default()
            };
            run.found(pattern, subject)
        };
    let nested = "a".repeat(5) + &"b".repeat(5);
    let nested = nested.as_bytes();
    let all = (1, vec![0, 10]);

    let depth = MatchContext::set_depth_limit;
    assert_eq!(
        limited(depth, 2, b"(?=(?=(?=a)))a", b"a"),
        failed(PCRE2_ERROR_DEPTHLIMIT)
    );
    assert_eq!(limited(depth, 3, b"(?=(?=(?=a)))a", b"a"), (1, vec![0, 1]));

    let calls = MatchContext::set_match_limit;
    assert_eq!(
        limited(calls, 5, b"^(a(?1)?b)$", nested),
        failed(PCRE2_ERROR_MATCHLIMIT)
    );
    assert_eq!(limited(calls, 6, b"^(a(?1)?b)$", nested), all);

    // The first nested calls take no heap memory.
    let heap = MatchContext::set_heap_limit;
    assert_eq!(
        limited(heap, 1, b"^(a(?1)?b)$", nested),
        failed(PCRE2_ERROR_HEAPLIMIT)
    );
    assert_eq!(limited(heap, 100, b"^(a(?1)?b)$", nested), all);
    assert_eq!(limited(heap, 0, b"^(a(?1)?b)$", b"aabb"), (1, vec![0, 4]));
}

#[test]
fn deep_nesting_takes_heap_memory_and_no_stack() {
    // The original calls itself once for each level. The port has a
    // frame on the heap for it, which the heap limit bounds.
    let deep = "a".repeat(3000) + &"b".repeat(3000);
    assert_eq!(found(b"^(a(?1)?b)$", deep.as_bytes()), (1, vec![0, 6000]));
    let mut context = MatchContext::new();
    context.set_heap_limit(2000);
    let limited = Run {
        context: Some(&context),
        ..Run::default()
    };
    assert_eq!(
        limited.found(b"^(a(?1)?b)$", deep.as_bytes()),
        failed(PCRE2_ERROR_HEAPLIMIT)
    );
}

#[test]
fn callouts_see_the_match_and_can_end_it() {
    use std::sync::{Arc, Mutex};
    // Each callout notes its number, position, start and string. It
    // gives what a table says for its number.
    let run = |pattern: &[u8], subject: &[u8], results: &'static [(u32, i32)]| {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let notes = Arc::clone(&seen);
        let mut context = MatchContext::new();
        context.set_callout(Some(Arc::new(move |cb: &CalloutBlock| {
            let string = cb.callout_string.map(<[u8]>::to_vec);
            notes.lock().unwrap().push((
                cb.callout_number,
                cb.current_position,
                cb.start_match,
                string,
            ));
            assert_eq!((cb.capture_top, cb.capture_last, cb.mark), (1, 0, None));
            results
                .iter()
                .find(|&&(number, _)| number == cb.callout_number)
                .map_or(0, |&(_, rc)| rc)
        })));
        let run = Run {
            compile_options: PCRE2_NO_START_OPTIMIZE,
            context: Some(&context),
            ..Run::default()
        };
        let (rc, _) = run.found(pattern, subject);
        let seen = seen.lock().unwrap().clone();
        (rc, seen)
    };
    assert_eq!(
        run(b"a(?C1)b(?C{x})c", b"abc", &[]),
        (1, vec![(1, 1, 0, None), (0, 2, 0, Some(b"x".to_vec()))])
    );
    // A positive result fails at the callout, so the match moves on.
    assert_eq!(
        run(b"a(?C1)", b"aa", &[(1, 1)]),
        (PCRE2_ERROR_NOMATCH, vec![(1, 1, 0, None), (1, 2, 1, None)])
    );
    // A negative result ends the match with it.
    assert_eq!(
        run(b"a(?C2)", b"aa", &[(2, PCRE2_ERROR_CALLOUT)]).0,
        PCRE2_ERROR_CALLOUT
    );
    // A callout before a condition that is an assertion.
    assert_eq!(
        run(b"(?(?C3)(?=a)ab|cd)", b"ab", &[]),
        (1, vec![(3, 0, 0, None)])
    );
}

#[test]
fn a_match_keeps_a_copy_of_its_subject_and_the_next_one_drops_it() {
    // `pcre2_dfa_match()`.
    let code = compile(b"b+", 0, None).unwrap();
    let mut data = MatchData::new(2);
    let ws = &mut [0; 100];
    let subject = b"abbc".to_vec();
    let rc = dfa_match(
        &code,
        &subject,
        0,
        PCRE2_COPY_MATCHED_SUBJECT,
        &mut data,
        None,
        ws,
    );
    assert_eq!(rc, 1);
    assert_eq!(data.copied_subject(), Some(&b"abbc"[..]));
    assert_eq!(data.subject_id, None);
    assert!(data.matched_by_dfa);
    assert_eq!((data.subject_length, data.startchar), (4, 1));

    // A failure to match drops the copy and points to the subject.
    let rc = dfa_match(&code, b"xyz", 0, 0, &mut data, None, ws);
    assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    assert_eq!(data.copied_subject(), None);
    assert_eq!(data.subject_length, 3);

    // A bad option leaves the block as it is.
    let rc = dfa_match(&code, &subject, 9, 0, &mut data, None, ws);
    assert_eq!((rc, data.subject_length), (PCRE2_ERROR_BADOFFSET, 3));

    // An empty subject keeps an empty copy.
    let code = compile(b"x*", 0, None).unwrap();
    let rc = dfa_match(
        &code,
        b"",
        0,
        PCRE2_COPY_MATCHED_SUBJECT,
        &mut data,
        None,
        ws,
    );
    assert_eq!(rc, 1);
    assert_eq!(data.copied_subject(), Some(&b""[..]));
}

/// Runs a pattern with a function that ends the match at its call `last`,
/// and gives the return code and the count of the calls.
fn stopped(options: u32, pattern: &[u8], subject: &[u8], last: u32) -> (i32, u32) {
    let calls = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&calls);
    let mut context = MatchContext::new();
    context.set_interrupt(Some(Arc::new(move || {
        let call = seen.fetch_add(1, Ordering::Relaxed) + 1;
        if call >= last {
            PCRE2_ERROR_TIMEOUT
        } else {
            0
        }
    })));
    let run = Run {
        compile_options: options | PCRE2_NO_START_OPTIMIZE,
        context: Some(&context),
        ..Run::default()
    };
    let rc = run.found(pattern, subject).0;
    (rc, calls.load(Ordering::Relaxed))
}

#[test]
fn a_function_can_stop_a_match() {
    let a = b"a".repeat(4_000);
    for pattern in [
        &b"(?:a|b)+c"[..],
        b"(?=a+c)a",
        b"(?!a+c)a++b",
        b"(?>a+)b",
        b"(a|b(?1))++c",
        b"a++(?<=a{200})c",
        b"(?(?=a+c)a|b)",
    ] {
        let text = String::from_utf8_lossy(pattern);
        let result = stopped(0, pattern, &a, 20);
        assert_eq!(result, (PCRE2_ERROR_TIMEOUT, 20), "{text}");
    }
    // Each cluster of two flags counts all of the indicators before it.
    let flags = "\u{1f1e6}".repeat(4_000);
    let result = stopped(PCRE2_UTF, br"^\X+$", flags.as_bytes(), 100);
    assert_eq!(result, (PCRE2_ERROR_TIMEOUT, 100));
    // Short matches do not come to the first call.
    assert_eq!(stopped(0, b"a+", b"xaax", 1), (1, 0));
}

#[test]
fn each_callout_looks_at_the_function() {
    let code = compile(b"a(?C1)b(?C2)c", 0, None).unwrap();
    for last in 1..=2 {
        let calls = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&calls);
        let mut context = MatchContext::new();
        context.set_callout(Some(Arc::new(|_: &_| 0)));
        context.set_interrupt(Some(Arc::new(move || {
            i32::from(seen.fetch_add(1, Ordering::Relaxed) + 1 == last)
        })));
        let mut data = MatchData::new(1);
        let ws = &mut [0; 100];
        let rc = dfa_match(&code, b"abc", 0, 0, &mut data, Some(&context), ws);
        assert_eq!(rc, PCRE2_ERROR_CANCELLED);
        assert_eq!(calls.load(Ordering::Relaxed), last);
    }
}

#[test]
fn the_first_line_ends_at_its_newline() {
    let find = |subject: &[u8]| {
        let run = Run {
            compile_options: PCRE2_FIRSTLINE,
            ..Run::default()
        };
        run.found(b"a(?=c)", subject)
    };
    assert_eq!(find(b"abab\nac").0, PCRE2_ERROR_NOMATCH);
    assert_eq!(find(b"abac\nac").0, 1);
    // With a search for the newline at each start this takes 10^10 steps.
    assert_eq!(find(&b"ab".repeat(100_000)).0, PCRE2_ERROR_NOMATCH);
}

#[test]
fn a_work_limit_counts_over_all_start_positions() {
    let subject = [&b"ab".repeat(30)[..], b"-abc"].concat();
    for pattern in [
        &b"(?:a|b)+c"[..],
        br"(?=(?:a|b)+-)\w+-a(?!c)",
        b"(a|b(?1))+c",
        b"ba-|bb|-b|-a",
    ] {
        let full = found(pattern, &subject);
        let least = (0..20_000)
            .find(|&limit| {
                let mut context = MatchContext::new();
                context.set_work_limit(limit);
                let run = Run {
                    context: Some(&context),
                    ..Run::default()
                };
                let result = run.found(pattern, &subject);
                assert!(result == full || result == failed(PCRE2_ERROR_WORKLIMIT));
                result == full
            })
            .unwrap();
        assert!(least > 60, "{least}");
    }
}
