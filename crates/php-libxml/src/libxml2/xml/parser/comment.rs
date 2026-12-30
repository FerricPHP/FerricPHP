// Derived from libxml2 2.9.14 parser.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT

//! The bodies of comments and processing instructions, over a byte slice
//! (ref: libxml2 2.9.14 parser.c `xmlParseComment`,
//! `xmlParseCommentComplex`, `xmlParsePI`), and where the internal subset
//! around them ends.
//!
//! The tokenizer reads the well-formed ones itself, without a copy, and
//! comes here for the others; the DTD scan comes here for all of them.

use crate::libxml2::abi::types::{
    XML_ERR_COMMENT_NOT_FINISHED, XML_ERR_HYPHEN_IN_COMMENT, XML_ERR_INVALID_CHAR,
};
use std::os::raw::c_int;

/// A fatal parser error, at `at` bytes into the slice.
pub(crate) struct BodyError {
    pub at: usize,
    pub code: c_int,
    pub msg: String,
    pub str1: Option<Vec<u8>>,
    pub int1: c_int,
}

/// Where a comment or processing instruction ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BodyEnd {
    /// After its terminator.
    Closed(usize),
    /// At the character (or the end of the input) that made the parser leave
    /// it unfinished: there is no event for it.
    Stopped(usize),
    /// At bytes that are not UTF-8.
    BadUtf8(usize),
}

/// A comment's text, the errors in it and its end.
pub(crate) struct Comment {
    pub text: Vec<u8>,
    pub errors: Vec<BodyError>,
    pub end: BodyEnd,
}

/// What `xmlCurrentChar` finds at a position.
enum Current {
    End,
    Bad,
    /// The character and its length in the input.
    Char(u32, usize),
}

/// libxml2's `IS_CHAR`.
pub(crate) const fn is_xml_char(c: u32) -> bool {
    matches!(c, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF)
}

/// `xmlCurrentChar`: a CR, with the LF after it if any, reads as an LF.
fn current_char(body: &[u8], at: usize, latin1: bool) -> Current {
    let Some(&b) = body.get(at) else {
        return Current::End;
    };
    match b {
        0 => Current::End,
        b'\r' => Current::Char(0xA, 1 + usize::from(body.get(at + 1) == Some(&b'\n'))),
        0x80.. if !latin1 => {
            let rest = &body[at..body.len().min(at + 4)];
            let valid = match std::str::from_utf8(rest) {
                Ok(s) => s,
                Err(e) => std::str::from_utf8(&rest[..e.valid_up_to()]).unwrap_or(""),
            };
            valid
                .chars()
                .next()
                .map_or(Current::Bad, |c| Current::Char(c.into(), c.len_utf8()))
        }
        _ => Current::Char(b.into(), 1),
    }
}

/// Appends the character `c`, `len` bytes long at `at`, to `text`.
fn copy_char(text: &mut Vec<u8>, body: &[u8], (at, c, len): (usize, u32, usize)) {
    if c == 0xA {
        text.push(b'\n');
    } else {
        text.extend_from_slice(&body[at..at + len]);
    }
}

/// `xmlParseComment` from after the `<!--`. In `latin1` every byte is a
/// character.
pub(crate) fn scan_comment(body: &[u8], latin1: bool) -> Comment {
    let byte = |i: usize| body.get(i).copied().unwrap_or(0);
    let mut text = Vec::new();
    let mut errors = Vec::new();
    // `ctxt->input->cur`: what is before it is in `text`.
    let mut cur = 0;
    let mut at = 0;
    loop {
        while matches!(byte(at), b'\t' | b'\n' | 0x20..=0x7F) && byte(at) != b'-' {
            at += 1;
        }
        let end = at.min(body.len());
        text.extend_from_slice(&body[cur.min(end)..end]);
        cur = at;
        if byte(at) == b'\r' && byte(at + 1) == b'\n' {
            cur = at + 1;
            at += 2;
            continue;
        }
        if byte(at) != b'-' {
            break;
        }
        if byte(at + 1) == b'-' {
            if byte(at + 2) == b'>' {
                return Comment {
                    text,
                    errors,
                    end: BodyEnd::Closed(at + 3),
                };
            }
            let shown = &text[..text.len().min(50)];
            errors.push(BodyError {
                at,
                code: XML_ERR_HYPHEN_IN_COMMENT,
                msg: if shown.is_empty() {
                    "Double hyphen within comment\n".to_owned()
                } else {
                    format!(
                        "Double hyphen within comment: <!--{}\n",
                        String::from_utf8_lossy(shown)
                    )
                },
                str1: (!shown.is_empty()).then(|| shown.to_vec()),
                int1: 0,
            });
            at += 1;
        }
        at += 1;
    }
    let end = comment_complex(body, latin1, cur, &mut text, &mut errors);
    Comment { text, errors, end }
}

/// `xmlParseCommentComplex`: the rest of a comment, from `at`, one character
/// at a time.
fn comment_complex(
    body: &[u8],
    latin1: bool,
    mut at: usize,
    text: &mut Vec<u8>,
    errors: &mut Vec<BodyError>,
) -> BodyEnd {
    let fatal = |at, code, msg: String, str1, int1| BodyError {
        at,
        code,
        msg,
        str1,
        int1,
    };
    let invalid = |at, c: u32| {
        fatal(
            at,
            XML_ERR_INVALID_CHAR,
            format!("xmlParseComment: invalid xmlChar value {c}\n"),
            None,
            c_int::try_from(c).unwrap_or(0),
        )
    };
    // `q` and `r`: the two characters before the current one.
    let mut held = [(0usize, 0u32, 0usize); 2];
    for i in 0..2 {
        match current_char(body, at, latin1) {
            Current::Bad => return BodyEnd::BadUtf8(at),
            Current::End => {
                errors.push(fatal(
                    at,
                    XML_ERR_COMMENT_NOT_FINISHED,
                    "Comment not terminated\n".to_owned(),
                    None,
                    0,
                ));
                return BodyEnd::Stopped(at);
            }
            Current::Char(c, len) => {
                held[i] = (at, c, len);
                if !is_xml_char(c) {
                    // C names the first character for the second one too.
                    errors.push(invalid(at, held[0].1));
                    return BodyEnd::Stopped(at);
                }
                at += len;
            }
        }
    }
    let [mut q, mut r] = held;
    let hyphen = u32::from(b'-');
    let mut first = true;
    loop {
        match current_char(body, at, latin1) {
            Current::Bad => return BodyEnd::BadUtf8(at),
            Current::End => {
                let shown = &text[..text.len().min(50)];
                errors.push(if first {
                    fatal(
                        at,
                        XML_ERR_COMMENT_NOT_FINISHED,
                        "Comment not terminated\n".to_owned(),
                        None,
                        0,
                    )
                } else {
                    fatal(
                        at,
                        XML_ERR_COMMENT_NOT_FINISHED,
                        format!(
                            "Comment not terminated \n<!--{}\n",
                            String::from_utf8_lossy(shown)
                        ),
                        Some(shown.to_vec()),
                        0,
                    )
                });
                return BodyEnd::Stopped(at);
            }
            Current::Char(c, _) if !is_xml_char(c) => {
                errors.push(invalid(at, c));
                return BodyEnd::Stopped(at);
            }
            Current::Char(c, len) => {
                if q.1 == hyphen && r.1 == hyphen {
                    if c == u32::from(b'>') {
                        return BodyEnd::Closed(at + 1);
                    }
                    errors.push(fatal(
                        at,
                        XML_ERR_HYPHEN_IN_COMMENT,
                        "Comment must not contain '--' (double-hyphen)\n".to_owned(),
                        None,
                        0,
                    ));
                }
                copy_char(text, body, q);
                q = r;
                r = (at, c, len);
                at += len;
                first = false;
            }
        }
    }
}

/// `xmlParsePI` from after the target and the blanks: the data, and where it
/// ended.
pub(crate) fn scan_pi_data(body: &[u8], latin1: bool) -> (Vec<u8>, BodyEnd) {
    let mut text = Vec::new();
    let mut at = 0;
    loop {
        match current_char(body, at, latin1) {
            Current::Bad => return (text, BodyEnd::BadUtf8(at)),
            Current::Char(c, len) if is_xml_char(c) => {
                if body[at..].starts_with(b"?>") {
                    return (text, BodyEnd::Closed(at + 2));
                }
                copy_char(&mut text, body, (at, c, len));
                at += len;
            }
            Current::Char(..) | Current::End => return (text, BodyEnd::Stopped(at)),
        }
    }
}

/// What the brackets of an internal subset are found to be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Subset {
    /// Where its `[` is.
    pub open: usize,
    /// Where its `]` is, unless the input ends first.
    pub close: Option<usize>,
}

/// The internal subset of a document type declaration, from after its
/// `<!DOCTYPE`: a bracket in a literal, a comment or a processing
/// instruction is none of its own.
pub(crate) fn find_subset(doctype: &[u8]) -> Option<Subset> {
    let mut i = 0;
    loop {
        match *doctype.get(i)? {
            b'>' => return None,
            b'[' => break,
            quote @ (b'"' | b'\'') => i += 2 + find(&doctype[i + 1..], &[quote])?,
            _ => i += 1,
        }
    }
    Some(Subset {
        open: i,
        close: subset_end(&doctype[i + 1..]).map(|end| i + 1 + end),
    })
}

/// Where the `]` ending an internal subset is, from after its `[`.
fn subset_end(subset: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_declaration = false;
    let mut i = 0;
    loop {
        let rest = &subset[i..];
        i += match *rest.first()? {
            b'<' if rest.starts_with(b"<!--") => match scan_comment(&rest[4..], false).end {
                BodyEnd::Closed(end) => 4 + end,
                _ => 4 + find(&rest[4..], b"-->")? + 3,
            },
            b'<' if rest.starts_with(b"<?") => 2 + find(&rest[2..], b"?>")? + 2,
            b'<' => {
                in_declaration = true;
                1
            }
            b'>' => {
                in_declaration = false;
                1
            }
            quote @ (b'"' | b'\'') if in_declaration => 2 + find(&rest[1..], &[quote])?,
            b'[' => {
                depth += 1;
                1
            }
            b']' if depth == 0 => return Some(i),
            b']' => {
                depth -= 1;
                1
            }
            _ => 1,
        };
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::{find_subset, scan_comment, scan_pi_data, BodyEnd, Subset};

    /// Texts, error positions and ends as PHP 8.5 (libxml2 2.9.14) reports
    /// them for a comment of the text given.
    #[test]
    fn comments() {
        let cases: [(&[u8], &[u8], &[usize], BodyEnd); 11] = [
            (b"ab-->c", b"ab", &[], BodyEnd::Closed(5)),
            (b"-->", b"", &[], BodyEnd::Closed(3)),
            (b"a--b-->", b"a--b", &[1], BodyEnd::Closed(7)),
            (b"--b-->", b"--b", &[0], BodyEnd::Closed(6)),
            (b"a--->x", b"a--->x", &[1, 6], BodyEnd::Stopped(6)),
            (b"a\r\nb\rc-->", b"a\nb\nc", &[], BodyEnd::Closed(9)),
            (b"a\x01b-->", b"a", &[1], BodyEnd::Stopped(1)),
            ("é-->".as_bytes(), "é".as_bytes(), &[], BodyEnd::Closed(5)),
            (
                "é--b-->".as_bytes(),
                "é--b".as_bytes(),
                &[4],
                BodyEnd::Closed(8),
            ),
            (
                "é--->".as_bytes(),
                "é-".as_bytes(),
                &[4],
                BodyEnd::Closed(6),
            ),
            (b"x\xFFy-->", b"x", &[], BodyEnd::BadUtf8(1)),
        ];
        for (body, text, errors, end) in cases {
            let got = scan_comment(body, false);
            assert_eq!(got.text, text, "{body:?}");
            assert_eq!(
                got.errors.iter().map(|e| e.at).collect::<Vec<_>>(),
                errors,
                "{body:?}"
            );
            assert_eq!(got.end, end, "{body:?}");
        }
        assert_eq!(scan_comment(b"x\xFFy-->", true).text, b"x\xFFy");
    }

    #[test]
    fn pi_data() {
        assert_eq!(
            scan_pi_data(b"a?b\r\n?>c", false),
            (b"a?b\n".to_vec(), BodyEnd::Closed(7))
        );
        assert_eq!(
            scan_pi_data(b"a\x01?>", false),
            (b"a".to_vec(), BodyEnd::Stopped(1))
        );
        assert_eq!(
            scan_pi_data(b"a", false),
            (b"a".to_vec(), BodyEnd::Stopped(1))
        );
    }

    #[test]
    fn subsets() {
        let cases: [(&[u8], Option<(usize, Option<usize>)>); 9] = [
            (b" a>[]", None),
            (b" a SYSTEM '[>' []>", Some((15, Some(16)))),
            (b"[<!--]>--->]-->]>", Some((0, Some(15)))),
            (b"[<!--]>-->]>", Some((0, Some(10)))),
            (b"[<?p ]>?>]>", Some((0, Some(9)))),
            (b"[<!ENTITY e ']>'>]>", Some((0, Some(17)))),
            (b"[ ' ]>'", Some((0, Some(4)))),
            (b"[<![x[]]]>", Some((0, Some(8)))),
            (b"[<!ENTITY e ']>", Some((0, None))),
        ];
        for (doctype, found) in cases {
            assert_eq!(
                find_subset(doctype),
                found.map(|(open, close)| Subset { open, close }),
                "{doctype:?}"
            );
        }
    }
}
