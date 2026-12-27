//! Substitution into a new vector.

use std::borrow::Cow;

use super::stop::Watch;
use super::{match_error, whole, Captures, Error, ErrorKind, Match, Until};
use crate::consts::*;
use crate::match_data::MatchData;
use crate::match_next::next_match;
use crate::r#match::GlobalSearch;
use crate::substitute::substitute_scan;
use crate::utf::valid_utf;

/// Sets the length of the buffer, with an error of memory when the system
/// has no room for it.
fn resize(buffer: &mut Vec<u8>, length: usize) -> Result<(), Error> {
    buffer
        .try_reserve_exact(length.saturating_sub(buffer.len()))
        .map_err(|_| Error::new(ErrorKind::Substitute, PCRE2_ERROR_NOMEMORY, None))?;
    buffer.resize(length, 0);
    Ok(())
}

/// `replace` and `replace_all`. Without a match the result borrows the
/// subject and nothing is allocated.
///
/// The first match is found in a block of the pool, and
/// `PCRE2_SUBSTITUTE_MATCHED` hands it to `pcre2_substitute()`, which goes
/// on from there.
pub(super) fn replace<'s>(
    searches: Until<'_>,
    subject: &'s [u8],
    replacement: &[u8],
    options: u32,
) -> Result<Cow<'s, [u8]>, Error> {
    // pcre2_substitute.c, pcre2_substitute() checks a UTF replacement
    // before it searches, so a bad one is an error without a match too.
    let regex = searches.regex;
    if regex.code.real_code().overall_options & PCRE2_UTF != 0 {
        if let Err(error) = valid_utf(replacement) {
            let offset = Some(error.offset);
            return Err(Error::new(ErrorKind::Substitute, error.code, offset));
        }
    }
    // The search and the substitution after it share their time and their
    // work.
    let watch = searches.watch()?;
    let mut scan = GlobalSearch::default();
    regex.pool.with(|data| {
        if !searches.search_in(watch, data, subject, 0, 0, &mut scan)? {
            return Ok(Cow::Borrowed(subject));
        }
        let options = options | PCRE2_SUBSTITUTE_MATCHED;
        let data = Some(data);
        run(searches, watch, data, subject, replacement, options, scan).map(Cow::Owned)
    })
}

/// Adds bytes to the result, with an error of memory when the system has no
/// room for them.
fn append(result: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    result
        .try_reserve(bytes.len())
        .map_err(|_| Error::new(ErrorKind::Substitute, PCRE2_ERROR_NOMEMORY, None))?;
    result.extend_from_slice(bytes);
    Ok(())
}

/// `replace_with` and `replace_all_with`, the loop of pcre2_substitute.c,
/// pcre2_substitute() with a function for the replacement.
pub(super) fn replace_with<'s, R: AsRef<[u8]>>(
    searches: Until<'_>,
    subject: &'s [u8],
    global: bool,
    mut replacement: impl FnMut(&Captures<'s>) -> R,
) -> Result<Cow<'s, [u8]>, Error> {
    let regex = searches.regex;
    // The matches share their time and their work.
    let watch = searches.watch()?;
    let mut scan = GlobalSearch::default();
    let mut next = Some((0, 0));
    let mut copied = 0;
    let mut result = None;
    regex.pool.with(|data| {
        while let Some((start, options)) = next {
            if !searches.search_in(watch, data, subject, start, options, &mut scan)? {
                break;
            }
            let mut locs = regex.capture_locations();
            locs.set(data, true);
            let found = Captures::new(subject, locs, &regex.names);
            let whole = whole(data, subject);
            let between = part(subject, copied, start, whole)?;
            next = next_match(data, &*regex.code, subject)
                .filter(|_| global)
                .map(|(start, options)| (start, options | PCRE2_NO_UTF_CHECK));
            let result = result.get_or_insert_with(Vec::new);
            append(result, between)?;
            append(result, replacement(&found).as_ref())?;
            copied = whole.end();
            scan.tally.look_next();
        }
        let Some(mut result) = result.take() else {
            return Ok(Cow::Borrowed(subject));
        };
        append(&mut result, subject.get(copied..).unwrap_or_default())?;
        Ok(Cow::Owned(result))
    })
}

/// The bytes from the end of the last match to `found`, whose search started
/// at `start`. `\K` can make a match end before it starts or start before
/// its search, which pcre2_substitute.c, pcre2_substitute() does not
/// support.
pub(super) fn part<'s>(
    subject: &'s [u8],
    last: usize,
    start: usize,
    found: Match<'_>,
) -> Result<&'s [u8], Error> {
    match subject.get(last..found.start()) {
        Some(part) if start <= found.start() && found.start() <= found.end() => Ok(part),
        _ => Err(Error::new(
            ErrorKind::Match,
            PCRE2_ERROR_BADSUBSPATTERN,
            None,
        )),
    }
}

/// `pcre2_substitute()` into a buffer that grows to the result.
pub(super) fn substitute(
    searches: Until<'_>,
    subject: &[u8],
    replacement: &[u8],
    options: u32,
) -> Result<Vec<u8>, Error> {
    let watch = searches.watch()?;
    let scan = GlobalSearch::default();
    // A block of the pool has no match of the caller. With
    // PCRE2_SUBSTITUTE_MATCHED the call goes without a block and gives
    // PCRE2_ERROR_NULL, the error of the original for a match that is
    // missing.
    if options & PCRE2_SUBSTITUTE_MATCHED != 0 {
        return run(searches, watch, None, subject, replacement, options, scan);
    }
    searches.regex.pool.with(|data| {
        let data = Some(data);
        run(searches, watch, data, subject, replacement, options, scan)
    })
}

/// One substitution with `data` as the match data of the caller.
///
/// The original writes into a buffer of the caller. With
/// `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` a buffer that is too small gives the
/// length that the result needs, and the second call gets a buffer of that
/// length, as pcre2_substitute.c, pcre2_substitute() expects of its callers.
/// Both calls start with the work in `scan`, so that the work limit does
/// not depend on the size of the first buffer.
fn run(
    searches: Until<'_>,
    watch: Option<Watch<'_>>,
    mut data: Option<&mut MatchData>,
    subject: &[u8],
    replacement: &[u8],
    options: u32,
    scan: GlobalSearch,
) -> Result<Vec<u8>, Error> {
    let options = options | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH;
    let mut call = |buffer: &mut [u8], length: &mut usize| {
        searches.with_settings(watch, |settings| {
            substitute_scan(
                &*searches.regex.code,
                subject,
                options,
                data.as_deref_mut(),
                settings,
                replacement,
                buffer,
                length,
                scan,
            )
        })
    };
    // A global substitution often writes more than the subject, so its
    // first buffer has room for twice the subject. Most results then need
    // one call.
    let copies = if options & PCRE2_SUBSTITUTE_GLOBAL != 0 {
        2
    } else {
        1
    };
    let room = subject
        .len()
        .saturating_mul(copies)
        .saturating_add(replacement.len());
    let mut buffer = Vec::new();
    resize(&mut buffer, room.saturating_add(1))?;
    let mut length = 0;
    let mut rc = call(&mut buffer, &mut length);
    // The length that the first call asks for is the length of the result
    // with its zero, so the second call is the last one.
    if rc == PCRE2_ERROR_NOMEMORY && length != PCRE2_UNSET {
        resize(&mut buffer, length)?;
        rc = call(&mut buffer, &mut length);
    }
    if rc >= 0 {
        buffer.truncate(length);
        // A result much shorter than the room it got gives the rest back,
        // so that a kept result does not hold twice the subject.
        if buffer.capacity() / 2 > length {
            buffer.shrink_to_fit();
        }
        return Ok(buffer);
    }
    let in_replacement = |offset| Error::new(ErrorKind::Substitute, rc, offset);
    if rc == PCRE2_ERROR_NOMEMORY {
        return Err(in_replacement(None));
    }
    if length != PCRE2_UNSET {
        return Err(in_replacement(Some(length)));
    }
    // The original checks a UTF replacement before the subject and passes
    // no length back for it. A UTF error with a bad replacement is the
    // error of the replacement.
    if (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1).contains(&rc) {
        if let Err(error) = valid_utf(replacement) {
            return Err(in_replacement(Some(error.offset)));
        }
    }
    Err(match data {
        Some(data) => match_error(rc, data),
        None => Error::new(ErrorKind::Match, rc, None),
    })
}
