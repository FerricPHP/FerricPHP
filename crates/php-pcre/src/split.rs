// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `preg_split()` (`php_pcre_split_impl`), `preg_grep()` and `preg_quote()`.

use crate::cache::MatchConfig;
use crate::engine::{self, MatchContext, MatchData, Pooled};
use crate::error::PregError;
use crate::exec::{off, pairs, Exec};
use crate::fast::FastOutcome;
use crate::regex::Regex;
use crate::value::{MatchArray, Value};
use crate::{PREG_SPLIT_DELIM_CAPTURE, PREG_SPLIT_NO_EMPTY, PREG_SPLIT_OFFSET_CAPTURE};

fn piece(subject: &[u8], start: usize, end: usize, offset_capture: bool) -> Value {
    // An inverted span (PCRE2 offsets around `\K`) is empty, never a panic.
    let s = Value::Str(
        subject
            .get(start..end)
            .map_or_else(Vec::new, <[u8]>::to_vec),
    );
    if offset_capture {
        Value::pair(s, off(start))
    } else {
        s
    }
}

/// `preg_split($pattern, $subject, $limit, $flags)`.
///
/// Returns the list PHP returns, or the error that makes it return `false`
/// (`preg_last_error()` is `NoError` on success, the error otherwise).
pub fn split(
    re: &Regex,
    cfg: &MatchConfig,
    subject: &[u8],
    limit: i64,
    flags: i64,
) -> Result<MatchArray, PregError> {
    split_with_tail(re, cfg, subject, limit, flags).map(|(out, _)| out)
}

/// [`split`], also telling whether the list's last entry is the whole
/// subject as its tail (the piece from offset 0, without
/// `PREG_SPLIT_OFFSET_CAPTURE`): `php_pcre_split_impl` adds that one as
/// the subject string itself (`ZVAL_STR_COPY(&tmp, subject_str)` when
/// `start_offset == 0`), every other piece as a new string.
pub fn split_with_tail(
    re: &Regex,
    cfg: &MatchConfig,
    subject: &[u8],
    limit: i64,
    flags: i64,
) -> Result<(MatchArray, bool), PregError> {
    let offset_capture = flags & PREG_SPLIT_OFFSET_CAPTURE != 0;
    let mut spans = Vec::new();
    let whole_tail = split_spans(re, cfg, subject, limit, flags, &mut spans)?;
    let mut out = MatchArray::with_capacity(spans.len());
    for (start, end) in spans {
        out.push(if start == engine::PCRE2_UNSET {
            // An unset delimiter group.
            if offset_capture {
                Value::pair(Value::Str(Vec::new()), -1)
            } else {
                Value::Str(Vec::new())
            }
        } else {
            piece(subject, start, end, offset_capture)
        });
    }
    Ok((out, whole_tail))
}

/// The pieces of `preg_split()` as `(start, end)` byte ranges of
/// `subject` appended to `out`, in order: an inverted or out-of-range
/// range (PCRE2 offsets around `\K`) is an empty piece, and a range whose
/// start is [`UNSET_SPAN`] is the empty piece of an unset delimiter group
/// (its offset is -1 under `PREG_SPLIT_OFFSET_CAPTURE`). Returns whether
/// the last piece is the whole subject as the tail (see
/// [`split_with_tail`]).
#[allow(clippy::too_many_lines)]
pub fn split_spans(
    re: &Regex,
    cfg: &MatchConfig,
    subject: &[u8],
    limit: i64,
    flags: i64,
    out: &mut Vec<(usize, usize)>,
) -> Result<bool, PregError> {
    let no_empty = flags & PREG_SPLIT_NO_EMPTY != 0;
    let delim_capture = flags & PREG_SPLIT_DELIM_CAPTURE != 0;
    let offset_capture = flags & PREG_SPLIT_OFFSET_CAPTURE != 0;
    let len = subject.len();
    let num_subpats = re.capture_count() + 1;
    let mut last_match = 0usize;

    let mut limit_val = limit;
    let run = if limit_val == -1 {
        true
    } else if limit_val == 0 {
        limit_val = -1;
        true
    } else {
        limit_val > 1
    };

    if run {
        if let Some(fast) = re.fast() {
            if let FastOutcome::Done(res) =
                fast.try_split_spans(re.is_utf(), cfg, subject, limit_val, flags, out)
            {
                return res;
            }
        }
        let mut ex = Exec::new(re, cfg, subject).ok_or(PregError::Internal)?;
        let mut start = 0usize;
        let mut count = ex.run(start, ex.first_options(start));
        'outer: loop {
            if count >= 0 {
                let mut n = pairs(count, num_subpats);
                loop {
                    let (s, e) = ex.span();
                    if e < s {
                        return Err(PregError::Internal);
                    }
                    if !no_empty || s != last_match {
                        out.push((last_match, s));
                        if limit_val != -1 {
                            limit_val -= 1;
                        }
                    }
                    if delim_capture {
                        let ov = ex.ov();
                        for i in 1..n {
                            let (gs, ge) = (ov[2 * i], ov[2 * i + 1]);
                            if !no_empty || gs != ge {
                                out.push((gs, ge));
                            }
                        }
                    }
                    start = e;
                    last_match = e;
                    if start == s {
                        if limit_val != -1 && limit_val <= 1 {
                            break 'outer;
                        }
                        count = ex.retry_not_empty(start);
                        if count >= 0 {
                            n = pairs(count, num_subpats);
                            continue;
                        } else if count == engine::PCRE2_ERROR_NOMATCH {
                            if start < len {
                                start += ex.unit_length(start);
                            } else {
                                break 'outer;
                            }
                        } else {
                            return Err(PregError::from_pcre2(count));
                        }
                    }
                    break;
                }
            } else if count == engine::PCRE2_ERROR_NOMATCH {
                break;
            } else {
                return Err(PregError::from_pcre2(count));
            }
            if limit_val != -1 && limit_val <= 1 {
                break;
            }
            count = ex.next(start);
        }
    }

    // `last:`
    let start = last_match;
    let mut whole_tail = false;
    if !no_empty || start < len {
        out.push((start, len));
        whole_tail = start == 0 && !offset_capture;
    }
    Ok(whole_tail)
}

/// The start of a [`split_spans`] range standing for an unset group.
pub const UNSET_SPAN: usize = engine::PCRE2_UNSET;

/// Reusable batch matcher for `preg_grep()`: acquires `MatchData` at most
/// once across all elements of the input array (and skips `MatchData` entirely
/// when [`Regex`] has a bytecode fast path that decides every element).
#[derive(Debug)]
pub struct GrepMatcher<'a> {
    re: &'a Regex,
    cfg: MatchConfig,
    ctx: MatchContext,
    md: Option<Pooled>,
}

impl<'a> GrepMatcher<'a> {
    /// Creates a batch matcher for `re` under `cfg`.
    #[inline]
    pub fn new(re: &'a Regex, cfg: MatchConfig) -> Self {
        let ctx = MatchContext::new(cfg.backtrack_limit, cfg.recursion_limit);
        Self {
            re,
            cfg: cfg.with_known_valid_utf8(false),
            ctx,
            md: None,
        }
    }

    /// Returns whether `re` matches `subject`, honouring the caller's
    /// per-element `known_valid_utf8` hint (`IS_STR_VALID_UTF8`).
    #[inline]
    pub fn matches(&mut self, subject: &[u8], known_valid_utf8: bool) -> Result<bool, PregError> {
        if let Some(fast) = self.re.fast() {
            let elem_cfg = self.cfg.with_known_valid_utf8(known_valid_utf8);
            if let FastOutcome::Done(res) = fast.try_grep_one(self.re.is_utf(), &elem_cfg, subject)
            {
                return res;
            }
        }
        let md = match &mut self.md {
            Some(md) => md,
            slot @ None => slot.insert(
                MatchData::acquire(self.re.capture_count() + 1).ok_or(PregError::Internal)?,
            ),
        };
        let skip_utf = !self.re.is_utf()
            || (known_valid_utf8 && subject.first().is_none_or(|&b| b & 0xC0 != 0x80));
        let options = if skip_utf {
            engine::PCRE2_NO_UTF_CHECK
        } else {
            0
        };
        let count = md.run(self.re.code(), subject, 0, options, &self.ctx);
        if count >= 0 {
            Ok(true)
        } else if count == engine::PCRE2_ERROR_NOMATCH {
            Ok(false)
        } else {
            Err(PregError::from_pcre2(count))
        }
    }
}

/// Whether `re` matches `subject` (`php_pcre_grep_impl()` for one entry,
/// where `invert` keeps the entries that do not match).
pub fn grep_one(
    re: &Regex,
    cfg: &MatchConfig,
    subject: &[u8],
    invert: bool,
) -> Result<bool, PregError> {
    // The UTF-8 validity hint describes one subject, not a whole array.
    let cfg = cfg.with_known_valid_utf8(false);
    if let Some(fast) = re.fast() {
        if let FastOutcome::Done(res) = fast.try_grep_one(re.is_utf(), &cfg, subject) {
            return res.map(|m| m != invert);
        }
    }
    let mut ex = Exec::new(re, &cfg, subject).ok_or(PregError::Internal)?;
    let count = ex.run(0, ex.first_options(0));
    if count >= 0 {
        Ok(!invert)
    } else if count == engine::PCRE2_ERROR_NOMATCH {
        Ok(invert)
    } else {
        Err(PregError::from_pcre2(count))
    }
}

/// `preg_grep($pattern, $array, $flags)`: returns the positions (into
/// `items`) of the entries to keep — the VM copies those entries with their
/// original keys.  `invert` is `$flags & PREG_GREP_INVERT`.
pub fn grep<'s, I>(
    re: &Regex,
    cfg: &MatchConfig,
    items: I,
    invert: bool,
) -> Result<Vec<usize>, PregError>
where
    I: IntoIterator<Item = &'s [u8]>,
{
    grep_batch(re, cfg, items.into_iter().map(|s| (s, false)), invert)
}

/// Batch [`grep`] accepting `(subject, known_valid_utf8)` pairs and acquiring
/// `MatchData` at most once across all elements.
pub fn grep_batch<'s, I>(
    re: &Regex,
    cfg: &MatchConfig,
    items: I,
    invert: bool,
) -> Result<Vec<usize>, PregError>
where
    I: IntoIterator<Item = (&'s [u8], bool)>,
{
    let mut matcher = GrepMatcher::new(re, *cfg);
    let mut kept = Vec::new();
    for (idx, (subject, valid_utf8)) in items.into_iter().enumerate() {
        if matcher.matches(subject, valid_utf8)? != invert {
            kept.push(idx);
        }
    }
    Ok(kept)
}

/// The bytes `preg_quote()` always escapes, as a lookup table.
const QUOTED: [bool; 256] = {
    let specials = b".\\+*?[^]$(){}=!><|:-#\0";
    let mut table = [false; 256];
    let mut i = 0;
    while i < specials.len() {
        table[specials[i] as usize] = true;
        i += 1;
    }
    table
};

/// Whether `preg_quote()` escapes byte `c` (the first byte of the
/// delimiter is `delim`, 0 for none).
#[inline]
fn quoted(c: u8, delim: u8) -> bool {
    QUOTED[usize::from(c)] || c == delim
}

/// `preg_quote($str, $delimiter)`: backslash-escapes
/// `. \ + * ? [ ^ ] $ ( ) { } = ! > < | : - #`, turns NUL into `\000` and
/// also escapes the first byte of `delimiter` when given.
pub fn quote(input: &[u8], delimiter: Option<&[u8]>) -> Vec<u8> {
    quote_if_needed(input, delimiter).unwrap_or_else(|| input.to_vec())
}

/// [`quote`], or `None` when nothing in `input` is escaped: `preg_quote()`
/// then returns its argument itself (`RETURN_STR_COPY(str)` once its
/// counting pass found `extra_len == 0`). The result is allocated at its
/// exact length, as `zend_string_safe_alloc(1, len, extra_len, 0)`.
pub fn quote_if_needed(input: &[u8], delimiter: Option<&[u8]>) -> Option<Vec<u8>> {
    let len = quoted_len(input, delimiter)?;
    let mut out = vec![0; len];
    quote_into(input, delimiter, &mut out);
    Some(out)
}

/// The length of `preg_quote()`'s result, or `None` when nothing in
/// `input` is escaped (the counting pass of `php_pcre`'s `preg_quote()`).
pub fn quoted_len(input: &[u8], delimiter: Option<&[u8]>) -> Option<usize> {
    let delim = delimiter.map_or(0, |d| d.first().copied().unwrap_or(0));
    let extra: usize = input
        .iter()
        .filter(|&&c| quoted(c, delim))
        .map(|&c| if c == 0 { 3 } else { 1 })
        .sum();
    (extra != 0).then(|| input.len() + extra)
}

/// [`quote_single_pass`]'s buffer cannot hold the worst-case expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferTooSmall;

/// Single-pass `preg_quote()` into a caller-provided stack buffer when the
/// worst-case expansion (`4 * input.len()`) fits in `out`. Returns `Ok(None)`
/// when nothing in `input` needed escaping, `Ok(Some(len))` when `out[..len]`
/// holds the quoted bytes, or [`BufferTooSmall`] when `out` is too small.
///
/// # Errors
///
/// [`BufferTooSmall`] when `out` is shorter than `4 * input.len()`.
#[inline]
pub fn quote_single_pass(
    input: &[u8],
    delimiter: Option<&[u8]>,
    out: &mut [u8],
) -> Result<Option<usize>, BufferTooSmall> {
    if input.len().saturating_mul(4) > out.len() {
        return Err(BufferTooSmall);
    }
    let delim = delimiter.and_then(|d| d.first().copied()).unwrap_or(0);
    let mut at = 0usize;
    let mut changed = false;
    for &c in input {
        if quoted(c, delim) {
            changed = true;
            if c == 0 {
                out[at..at + 4].copy_from_slice(b"\\000");
                at += 4;
            } else {
                out[at] = b'\\';
                out[at + 1] = c;
                at += 2;
            }
        } else {
            out[at] = c;
            at += 1;
        }
    }
    Ok(changed.then_some(at))
}

/// Writes `preg_quote()`'s result into `out`, which is [`quoted_len`]
/// bytes long.
pub fn quote_into(input: &[u8], delimiter: Option<&[u8]>, out: &mut [u8]) {
    let delim = delimiter.map_or(0, |d| d.first().copied().unwrap_or(0));
    let mut at = 0;
    for &c in input {
        if c == 0 {
            out[at..at + 4].copy_from_slice(b"\\000");
            at += 4;
        } else {
            if quoted(c, delim) {
                out[at] = b'\\';
                at += 1;
            }
            out[at] = c;
            at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(a: &MatchArray) -> Vec<String> {
        a.values()
            .map(|v| String::from_utf8_lossy(v.as_bytes().unwrap()).into_owned())
            .collect()
    }

    #[test]
    fn basic_split() {
        let cfg = MatchConfig::default();
        let re = Regex::compile(b"/[\\s,]+/").unwrap();
        let r = split(&re, &cfg, b"hypertext language, programming", -1, 0).unwrap();
        assert_eq!(strs(&r), ["hypertext", "language", "programming"]);
        let r = split(&re, &cfg, b"a b c", 2, 0).unwrap();
        assert_eq!(strs(&r), ["a", "b c"]);
        let r = split(&re, &cfg, b"a b c", 1, 0).unwrap();
        assert_eq!(strs(&r), ["a b c"]);
    }

    #[test]
    fn split_chars_no_empty() {
        let cfg = MatchConfig::default();
        let re = Regex::compile(b"//").unwrap();
        let r = split(&re, &cfg, b"string", -1, PREG_SPLIT_NO_EMPTY).unwrap();
        assert_eq!(strs(&r), ["s", "t", "r", "i", "n", "g"]);
        let r = split(&re, &cfg, b"ab", -1, 0).unwrap();
        assert_eq!(strs(&r), ["", "a", "b", ""]);
        let re = Regex::compile(b"//u").unwrap();
        let r = split(&re, &cfg, "é€".as_bytes(), -1, PREG_SPLIT_NO_EMPTY).unwrap();
        assert_eq!(strs(&r), ["é", "€"]);
    }

    #[test]
    fn split_delims_offsets() {
        let cfg = MatchConfig::default();
        let re = Regex::compile(b"/(-)|(\\+)/").unwrap();
        let r = split(&re, &cfg, b"a-b+c", -1, PREG_SPLIT_DELIM_CAPTURE).unwrap();
        assert_eq!(strs(&r), ["a", "-", "b", "", "+", "c"]);
        let r = split(&re, &cfg, b"a-b", -1, PREG_SPLIT_OFFSET_CAPTURE).unwrap();
        let second = r.get_index(1).unwrap().as_array().unwrap();
        assert_eq!(second.get_index(1), Some(&Value::Int(2)));
    }

    /// The tail from offset 0 is told apart from a piece of the same length
    /// (`/$/` with `PREG_SPLIT_NO_EMPTY`: the piece before the empty match).
    #[test]
    fn split_tells_the_whole_subject_tail() {
        let cfg = MatchConfig::default();
        let whole = |pat: &[u8], subject: &[u8], limit: i64, flags: i64| {
            let re = Regex::compile(pat).unwrap();
            split_with_tail(&re, &cfg, subject, limit, flags).unwrap().1
        };
        assert!(whole(b"/z/", b"abc", -1, 0));
        assert!(whole(b"/z/", b"abc", -1, PREG_SPLIT_NO_EMPTY));
        assert!(whole(b"/b/", b"abc", 1, 0));
        assert!(!whole(b"/b/", b"abc", -1, 0));
        assert!(!whole(b"/$/", b"abc", -1, 0), "the tail is the empty piece");
        assert!(!whole(b"/$/", b"abc", -1, PREG_SPLIT_NO_EMPTY));
        assert!(!whole(
            b"/(abc)/",
            b"abc",
            -1,
            PREG_SPLIT_NO_EMPTY | PREG_SPLIT_DELIM_CAPTURE
        ));
        assert!(!whole(b"/z/", b"abc", -1, PREG_SPLIT_OFFSET_CAPTURE));
        assert!(whole(b"/z/", b"", -1, 0));
        assert!(
            !whole(b"/z/", b"", -1, PREG_SPLIT_NO_EMPTY),
            "no entry at all"
        );
    }

    #[test]
    fn grep_and_quote() {
        let cfg = MatchConfig::default();
        let re = Regex::compile(b"/^\\d+$/").unwrap();
        let items: [&[u8]; 3] = [b"1", b"a", b"22"];
        assert_eq!(grep(&re, &cfg, items, false).unwrap(), vec![0, 2]);
        assert_eq!(grep(&re, &cfg, items, true).unwrap(), vec![1]);
        let re = Regex::compile(b"/./u").unwrap();
        let items: [&[u8]; 2] = [b"a", b"\xff"];
        assert_eq!(grep(&re, &cfg, items, false), Err(PregError::BadUtf8));

        assert_eq!(
            quote(b"Hello $world [*]", None),
            b"Hello \\$world \\[\\*\\]"
        );
        assert_eq!(quote(b"a/b#c\0", Some(b"/x")), b"a\\/b\\#c\\000");
        assert_eq!(quote(b"", Some(b"/")), b"");
        assert_eq!(quote(b"a\0", Some(b"")), b"a\\000");
        // Nothing to escape: no copy (the binding returns its argument).
        assert_eq!(quote_if_needed(b"abc", None), None);
        assert_eq!(quote_if_needed(b"", Some(b"/")), None);
        assert_eq!(quote_if_needed(b"a/b", Some(b"#")), None);
        let q = quote_if_needed(b"a/b", Some(b"/")).unwrap();
        assert_eq!(q, b"a\\/b");
        assert_eq!(q.capacity(), 4, "exact size");
        // A delimiter that is special anyway is escaped once.
        assert_eq!(quote(b"a#b", Some(b"#")), b"a\\#b");
    }

    /// The bytes `preg_quote()` escapes (checked against
    /// `/usr/bin/php8.5` for every byte value).
    #[test]
    fn quoted_table_matches_php() {
        let expected: &[u8] = &[
            0, 33, 35, 36, 40, 41, 42, 43, 45, 46, 58, 60, 61, 62, 63, 91, 92, 93, 94, 123, 124,
            125,
        ];
        for c in 0..=255u8 {
            assert_eq!(quoted(c, 0), expected.contains(&c), "byte {c}");
        }
        assert!(quoted(b'/', b'/') && !quoted(b'/', 0));
    }
}
