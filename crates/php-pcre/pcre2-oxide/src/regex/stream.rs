//! The search of a text that comes in parts.
//!
//! The text so far is searched with `PCRE2_PARTIAL_HARD`, which ends a match
//! where the end of the subject could matter. The search then waits for more
//! text and starts again at the same place. Where a hard partial match of
//! the original takes the end of the subject for the end of the text, as at
//! `^` with `PCRE2_MULTILINE`, the match goes by `PARTIAL_STREAM`.

use std::fmt;
use std::io::{self, Read};
use std::ops::Range;

use super::pool::PoolGuard;
use super::{match_error, CaptureLocations, Error, ErrorKind, Until};
use crate::code_unit::get_char_len;
use crate::compile::{Compiled, RealCode};
use crate::consts::*;
use crate::internal::*;
use crate::match_next::bumpalong;
use crate::newline::{Newline, NLTYPE_FIXED};
use crate::r#match::{match_scan, GlobalSearch, StreamPart};
use crate::reader::{imm2, next_item, op};
use crate::ucd::ucd_graphbreak;
use crate::utf::valid_utf;

/// The least number of bytes that [`StreamReader`] asks its reader for.
const READ_SIZE: usize = 64 * 1024;

/// What the next step of a search is. The offsets count from the start of
/// the buffer.
#[derive(Clone, Copy)]
enum Next {
    /// A search from a start.
    Search {
        start: usize,
        /// Where the first try of this search began, or zero when the
        /// buffer no longer has that place.
        origin: usize,
        /// The first character that a lookbehind may look at.
        floor: usize,
        options: u32,
        /// The search came to this start through a valid character.
        goes_on: bool,
    },
    /// A search one character after an offset, once that character is here.
    After(usize),
    /// There are no more matches.
    Done,
}

/// What the text that comes next has to be past before a search tries it.
/// With `PCRE2_MATCH_INVALID_UTF` the search goes on after invalid UTF where
/// the text before it has no match.
#[derive(Clone, Copy, PartialEq)]
enum Past {
    Nothing,
    /// The rest of the valid text, where no other start can match.
    Valid,
    /// The invalid text.
    Invalid,
}

/// A search of a text that comes in parts, made by
/// [`Regex::stream`](super::Regex::stream).
///
/// The matches are the ones that [`Regex::find_iter`](super::Regex::find_iter)
/// finds in the whole text. [`push`](Stream::push) adds a part, after which
/// [`next_match`](Stream::next_match) gives the matches that no later part
/// can change. [`finish`](Stream::finish) marks the end of the text.
///
/// The search keeps the text that a match in progress needs and drops the
/// rest. A pattern such as `(?s)a.*b` can need all of the text after its
/// start, so [`buffer_limit`](Stream::buffer_limit) sets a limit for text
/// from elsewhere.
pub struct Stream<'r> {
    searches: Until<'r>,
    data: PoolGuard<'r>,
    locations: CaptureLocations,
    /// The end of the text so far, from the first byte that a search can
    /// still look at or from before it.
    buffer: Vec<u8>,
    /// The place of the buffer in the text.
    offset: u64,
    next: Next,
    past: Past,
    /// The UTF check of the buffer, which serves until the buffer changes.
    scan: GlobalSearch,
    /// The text has no more parts.
    finished: bool,
    /// The last search needs more text.
    waiting: bool,
    limit: usize,
    /// How many characters before its start a search can look at.
    look_back: usize,
    utf: bool,
    /// Invalid UTF splits the text.
    invalid: bool,
    /// The pattern has `\X`.
    clusters: bool,
    /// A CR at the end can be the first half of a newline.
    crlf: bool,
}

impl<'r> Stream<'r> {
    pub(super) fn new(searches: Until<'r>) -> Stream<'r> {
        let regex = searches.regex;
        let re = regex.code.real_code();
        let newline = Newline::from_convention(u32::from(re.newline_convention));
        let (look_back, clusters) = look_back(re);
        Stream {
            searches,
            data: regex.pool.get(),
            locations: regex.capture_locations(),
            buffer: Vec::new(),
            offset: 0,
            next: Next::Search {
                start: 0,
                origin: 0,
                floor: 0,
                options: 0,
                goes_on: false,
            },
            past: Past::Nothing,
            scan: GlobalSearch::default(),
            finished: false,
            waiting: false,
            limit: usize::MAX,
            look_back,
            utf: re.overall_options & PCRE2_UTF != 0,
            invalid: re.overall_options & PCRE2_MATCH_INVALID_UTF != 0,
            clusters,
            crlf: newline.is_some_and(|nl| nl.nltype != NLTYPE_FIXED || nl.nllen == 2),
        }
    }

    /// Sets a limit on the bytes that wait for the rest of a match. When
    /// more of them are needed, the search fails with
    /// `PCRE2_ERROR_HEAPLIMIT`. The size of a part does not count.
    pub fn buffer_limit(&mut self, bytes: usize) -> &mut Self {
        self.limit = bytes;
        self
    }

    /// Adds the next part of the text. A part after
    /// [`finish`](Stream::finish) has no effect.
    ///
    /// A match in progress is searched again from its start with each part.
    /// Parts of a few bytes make this slow when the matches are long.
    pub fn push(&mut self, part: &[u8]) {
        if self.finished || matches!(self.next, Next::Done) || part.is_empty() {
            return;
        }
        self.drop_searched();
        self.buffer.extend_from_slice(part);
        self.changed();
    }

    /// Reads the next part of the text into the buffer, up to `size` bytes.
    fn read_from(&mut self, reader: &mut impl Read, size: usize) -> io::Result<usize> {
        self.drop_searched();
        let length = self.buffer.len();
        self.buffer.resize(length.saturating_add(size), 0);
        let read = reader.read(&mut self.buffer[length..]);
        let read = read.map(|read| read.min(size));
        self.buffer.truncate(length + *read.as_ref().unwrap_or(&0));
        if read.as_ref().is_ok_and(|&read| read != 0) {
            self.changed();
        }
        read
    }

    /// Marks the end of the text. The matches that waited for more text are
    /// found after this.
    pub fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            self.changed();
        }
    }

    /// The next match. `None` means that the search needs another part, or
    /// after [`finish`](Stream::finish) that there are no more matches.
    ///
    /// The limits of the pattern apply to each search of the text so far.
    /// After an error there are no more matches. Invalid UTF is an error as
    /// soon as it is in the text so far, so the matches before it may be
    /// missing.
    pub fn next_match(&mut self) -> Result<Option<StreamMatch<'_>>, Error> {
        Ok(if self.advance()? {
            Some(self.current())
        } else {
            None
        })
    }

    /// Whether no part can bring another match, because the text has ended
    /// or because the pattern can match only at the start.
    pub fn is_done(&self) -> bool {
        matches!(self.next, Next::Done)
    }

    /// The match that `advance()` found.
    fn current(&self) -> StreamMatch<'_> {
        StreamMatch {
            text: &self.buffer,
            offset: self.offset,
            locations: &self.locations,
        }
    }

    /// The buffer or the end of the text is another one now.
    fn changed(&mut self) {
        self.scan = GlobalSearch::default();
        self.waiting = false;
    }

    /// Drops the text before the next search when it is half of the buffer,
    /// so that the moves of the rest take no more time than the text.
    fn drop_searched(&mut self) {
        let keep = self.kept_from();
        if keep < self.buffer.len() - keep {
            return;
        }
        self.buffer.drain(..keep);
        // The room of a long match that has ended goes back.
        if self.buffer.capacity() / 4 > self.buffer.len().max(READ_SIZE) {
            self.buffer.shrink_to(2 * self.buffer.len().max(READ_SIZE));
        }
        self.offset += keep as u64;
        match &mut self.next {
            Next::Search {
                start,
                origin,
                floor,
                ..
            } => {
                *start -= keep;
                *origin = origin.saturating_sub(keep);
                *floor = floor.saturating_sub(keep);
            }
            Next::After(at) => *at -= keep,
            Next::Done => {}
        }
    }

    /// The first byte that the next search can look at.
    fn kept_from(&self) -> usize {
        match self.next {
            Next::Search { start, .. } => self.before(start, self.look_back),
            Next::After(at) => self.before(at, self.look_back),
            Next::Done => self.buffer.len(),
        }
    }

    /// The place some characters before another one.
    fn back(&self, at: usize, count: usize) -> usize {
        // Each character has at least one byte.
        if !self.utf || at <= count {
            return at.saturating_sub(count);
        }
        let mut at = at;
        for _ in 0..count {
            if at == 0 {
                break;
            }
            at = self.step(at);
        }
        at
    }

    /// The place one character before another one, or six bytes where they
    /// have no start of a character. The last of those bytes is invalid, so
    /// a search does not look past them.
    fn step(&self, at: usize) -> usize {
        let first = at.saturating_sub(6);
        let start = self.buffer[first..at]
            .iter()
            .rposition(|b| b & 0xc0 != 0x80);
        first + start.unwrap_or(0)
    }

    /// The first byte that a search from a place can look at. The flags of
    /// `\X` come in pairs, which are counted from the first of a row of them.
    /// A pair before the place goes, so that the rest has the same count.
    fn before(&self, at: usize, count: usize) -> usize {
        let at = self.back(at, count);
        let flag = |at: usize| {
            let (c, _) = get_char_len(&self.buffer, at, true);
            ucd_graphbreak(c) == UCP_GB_REGIONAL_INDICATOR
        };
        if !self.clusters || at == 0 || at >= self.buffer.len() || !flag(at) {
            return at;
        }
        let (mut first, mut flags) = (at, 0);
        while first > 0 {
            let back = self.step(first);
            if !flag(back) {
                break;
            }
            (first, flags) = (back, flags + 1);
        }
        match flags % 2 {
            0 => at,
            _ => self.step(at),
        }
    }

    /// The length of the text that a search can have. A character that has
    /// not come in full and a CR that an LF may follow wait for more.
    fn ready(&self) -> usize {
        let text = &self.buffer[..];
        if self.finished {
            return text.len();
        }
        let ready = text.len() - usize::from(self.crlf && text.last() == Some(&b'\r'));
        if self.utf {
            // The first of them, since the length that it gives comes before
            // its bytes in the check of invalid UTF.
            let tail = text.len().saturating_sub(5);
            let cut = (tail..text.len()).find(|&at| {
                let first = text[at];
                (0xc0..0xfe).contains(&first) && text.len() - at < first.leading_ones() as usize
            });
            return cut.unwrap_or(ready);
        }
        ready
    }

    /// Finds the next match, whose groups go to `locations`.
    fn advance(&mut self) -> Result<bool, Error> {
        loop {
            let ready = self.ready();
            match self.next {
                Next::Done => return Ok(false),
                Next::After(at) if at < ready => {
                    let re = self.searches.regex.code.real_code();
                    self.next = self.search_from(bumpalong(re, &self.buffer[..ready], at), 0);
                }
                Next::After(_) if self.finished => self.next = Next::Done,
                Next::After(_) => return Ok(false),
                // After an empty match at the end of the text there is no
                // other one, as in `pcre2_next_match()`.
                Next::Search {
                    start,
                    origin,
                    options,
                    ..
                } if self.finished && options != 0 && start == origin && start >= ready => {
                    self.next = Next::Done;
                }
                Next::Search { .. } if self.waiting => return Ok(false),
                Next::Search {
                    start,
                    origin,
                    floor,
                    options,
                    goes_on,
                } => {
                    let part = StreamPart {
                        origin,
                        goes_on,
                        check_from: floor.max(self.before(start, self.look_back)),
                    };
                    return match self.search(ready, start, part, options) {
                        Ok(found) => Ok(found),
                        Err(error) => {
                            self.next = Next::Done;
                            Err(error)
                        }
                    };
                }
            }
        }
    }

    /// A new search at an offset.
    fn search_from(&self, start: usize, options: u32) -> Next {
        let re = self.searches.regex.code.real_code();
        // `find_iter()` checks the text once, after which a lookbehind can
        // look at all of it. With invalid UTF each search checks it.
        let floor = if self.invalid {
            self.back(start, usize::from(re.max_lookbehind))
        } else {
            0
        };
        Next::Search {
            start,
            origin: start,
            floor,
            options,
            goes_on: false,
        }
    }

    /// The first start from this one on that is past what `past` says. There
    /// is none when it is the end of the text that is ready.
    fn pass(&mut self, ready: usize, mut start: usize) -> usize {
        let text = &self.buffer[..ready];
        if self.past == Past::Valid {
            let Err(error) = valid_utf(&text[start..]) else {
                return ready;
            };
            start += error.offset;
            self.past = Past::Invalid;
        }
        while start < ready {
            // A character has six bytes at most.
            let one = &text[start..ready.min(start + 6)];
            if one[0] & 0xc0 != 0x80 && !matches!(valid_utf(one), Err(e) if e.offset == 0) {
                self.past = Past::Nothing;
                break;
            }
            start += 1;
        }
        start
    }

    /// One search of the text that is ready.
    fn search(
        &mut self,
        ready: usize,
        mut start: usize,
        part: StreamPart,
        options: u32,
    ) -> Result<bool, Error> {
        if self.past != Past::Nothing {
            start = self.pass(ready, start);
            if self.past != Past::Nothing {
                return self.wait(start);
            }
        }
        let searches = self.searches;
        let code = &*searches.regex.code;
        let data = self.data.data();
        let scan = &mut self.scan;
        scan.tally = Default::default();
        scan.stream = Some(part);
        let partial = if self.finished { 0 } else { PCRE2_PARTIAL_HARD };
        let subject = &self.buffer[..ready];
        let rc = searches.with_settings(searches.watch()?, |settings| {
            match_scan(
                code,
                subject,
                start,
                options | partial,
                settings,
                data,
                scan,
            )
        });
        match rc {
            PCRE2_ERROR_NOMATCH if self.finished => {
                self.next = Next::Done;
                Ok(false)
            }
            PCRE2_ERROR_NOMATCH | PCRE2_ERROR_PARTIAL => {
                if rc == PCRE2_ERROR_PARTIAL {
                    let again = data.ovector()[0];
                    return self.wait(again);
                }
                if self.scan.bad_end {
                    self.past = Past::Invalid;
                } else if self.scan.over {
                    if !self.invalid {
                        self.next = Next::Done;
                        return Ok(false);
                    }
                    self.past = Past::Valid;
                }
                self.wait(ready)
            }
            rc if rc >= 0 => {
                self.locations.set(data, true);
                let (from, to) = (data.ovector()[0], data.ovector()[1]);
                // The steps of `pcre2_next_match()`.
                self.next = if to < part.origin {
                    Next::Done
                } else if from != part.origin && to == part.origin {
                    Next::After(to)
                } else if from == to {
                    self.search_from(to, PCRE2_NOTEMPTY_ATSTART)
                } else {
                    self.search_from(to, 0)
                };
                Ok(true)
            }
            rc => {
                let error = match_error(rc, data);
                let Some(at) = error.offset() else {
                    return Err(error);
                };
                // The text that is not ready can say what the error is.
                let bad = valid_utf(self.buffer.get(at..).unwrap_or_default()).err();
                let code = bad.map_or(error.code(), |bad| bad.code);
                let offset = self.offset.saturating_add(at as u64);
                let offset = usize::try_from(offset).unwrap_or(usize::MAX);
                Err(Error::new(error.kind(), code, Some(offset)))
            }
        }
    }

    /// The search goes on from a start with the next part of the text.
    fn wait(&mut self, again: usize) -> Result<bool, Error> {
        if self.finished {
            self.next = Next::Done;
            return Ok(false);
        }
        let valid = !self.utf || valid_utf(&self.buffer[self.step(again)..again]).is_ok();
        if let Next::Search { start, goes_on, .. } = &mut self.next {
            if again > *start {
                *goes_on = valid;
            }
            *start = again;
        }
        self.waiting = true;
        if self.buffer.len() - self.before(again, 0) > self.limit {
            return Err(Error::new(ErrorKind::Match, PCRE2_ERROR_HEAPLIMIT, None));
        }
        Ok(false)
    }
}

impl fmt::Debug for Stream<'_> {
    /// The pattern, and how much text the search has seen and keeps.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("regex", self.searches.regex)
            .field("offset", &self.offset)
            .field("buffer_len", &self.buffer.len())
            .field("finished", &self.finished)
            .finish()
    }
}

/// A bound on the characters before its start that a search can look at.
/// The greatest step back of a lookbehind, `max_lookbehind`, leaves out the
/// lookbehinds inside others. One inside adds its step to the one of the
/// branch around it, and lookbehinds side by side take the greatest. A
/// lookbehind that calls a group, and one that scans a substring, which can
/// be further back, can take the steps of all of them. Each of those is
/// active once, as a pattern whose lookbehind calls itself does not compile. One more
/// character is for `\b`, and one keeps the start of the buffer out of
/// sight, since it is not the start of the text. A newline can take the
/// place of two characters.
///
/// Tells also whether the pattern has `\X`.
fn look_back(re: RealCode<'_, u8>) -> (usize, bool) {
    /// An open group, with the step back of the lookbehinds around it and
    /// the one of its branch, which only a lookbehind has.
    struct Open {
        around: usize,
        branch: usize,
    }
    let utf = re.overall_options & PCRE2_UTF != 0;
    let (mut nested, mut all) = (0usize, 0usize);
    let mut moved = false;
    let mut open: Vec<Open> = Vec::new();
    let mut clusters = false;
    let mut at = 0;
    while op(re.code, at) != OP_END {
        let inside = open
            .last()
            .map_or(0, |it| it.around.saturating_add(it.branch));
        match op(re.code, at) {
            // The greatest length is the last number of both items. Each
            // branch of a lookbehind starts with one.
            reverse @ (OP_REVERSE | OP_VREVERSE) => {
                let step = imm2(re.code, at + if reverse == OP_REVERSE { 1 } else { 3 });
                let step = step as usize;
                all = all.saturating_add(step);
                if let Some(group) = open.last_mut() {
                    group.branch = step;
                    nested = nested.max(group.around.saturating_add(step));
                }
            }
            group @ (OP_ASSERT..=OP_SCOND) => {
                moved |= group == OP_ASSERT_SCS;
                open.push(Open {
                    around: inside,
                    branch: 0,
                });
            }
            OP_ALT => {
                if let Some(group) = open.last_mut() {
                    group.branch = 0;
                }
            }
            OP_KET..=OP_KETRPOS => {
                open.pop();
            }
            OP_RECURSE => moved |= inside != 0,
            OP_EXTUNI => clusters = true,
            OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEEXACT | OP_TYPEPOSUPTO => {
                clusters |= op(re.code, at + 3) == OP_EXTUNI;
            }
            OP_TYPESTAR..=OP_TYPEPOSUPTO => clusters |= op(re.code, at + 1) == OP_EXTUNI,
            _ => {}
        }
        let next = next_item(re.code, at, utf);
        if next <= at {
            break;
        }
        at = next;
    }
    let steps = if moved { all } else { nested };
    let steps = steps.max(usize::from(re.max_lookbehind));
    (steps.saturating_add(3), clusters)
}

/// A match in a text that comes in parts. The offsets count from the start
/// of the whole text.
#[derive(Clone, Copy)]
pub struct StreamMatch<'s> {
    text: &'s [u8],
    offset: u64,
    locations: &'s CaptureLocations,
}

impl<'s> StreamMatch<'s> {
    /// The offset of the first byte of the match.
    pub fn start(&self) -> u64 {
        self.locations.get(0).map_or(0, |(start, _)| self.at(start))
    }

    /// The offset after the last byte of the match.
    pub fn end(&self) -> u64 {
        self.locations.get(0).map_or(0, |(_, end)| self.at(end))
    }

    /// The offsets of the match as a range, which is empty at the start of a
    /// match that ends before it starts.
    pub fn range(&self) -> Range<u64> {
        self.start()..self.end().max(self.start())
    }

    /// The bytes of the match. A match that ends before it starts, which
    /// `\K` in a lookahead makes, has none.
    pub fn as_bytes(&self) -> &'s [u8] {
        self.group(0).unwrap_or_default()
    }

    /// The bytes of a group by its number, if the group took part in the
    /// match. Group 0 is the whole match.
    pub fn group(&self, number: usize) -> Option<&'s [u8]> {
        let (start, end) = self.locations.get(number)?;
        Some(self.text.get(start..end).unwrap_or_default())
    }

    /// The bytes of a group by its name, if the group took part in the
    /// match.
    pub fn name(&self, name: &str) -> Option<&'s [u8]> {
        self.group(self.locations.number(name)?)
    }

    /// The offsets of a group by its number, if the group took part in the
    /// match.
    pub fn group_range(&self, number: usize) -> Option<Range<u64>> {
        let (start, end) = self.locations.get(number)?;
        Some(self.at(start)..self.at(end.max(start)))
    }

    fn at(&self, index: usize) -> u64 {
        self.offset + index as u64
    }
}

impl fmt::Debug for StreamMatch<'_> {
    /// The offsets and the bytes of the match, with the bytes outside
    /// printable ASCII escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamMatch")
            .field("start", &self.start())
            .field("end", &self.end())
            .field("bytes", &self.as_bytes().escape_ascii().to_string())
            .finish()
    }
}

/// The matches in the text of a reader, made by
/// [`Regex::find_reader`](super::Regex::find_reader).
#[derive(Debug)]
pub struct StreamReader<'r, R> {
    stream: Stream<'r>,
    reader: R,
}

impl<'r, R: Read> StreamReader<'r, R> {
    pub(super) fn new(stream: Stream<'r>, reader: R) -> StreamReader<'r, R> {
        StreamReader { stream, reader }
    }

    /// Sets a limit on the bytes that wait for the rest of a match, as
    /// [`Stream::buffer_limit`] does.
    pub fn buffer_limit(&mut self, bytes: usize) -> &mut Self {
        self.stream.buffer_limit(bytes);
        self
    }

    /// The next match, or `None` at the end of the text. It reads on as far
    /// as the search needs.
    ///
    /// The search goes on after each read, so that a match is found as soon
    /// as its text is there. When the text that it keeps is longer than 64
    /// KiB, as for a long match in progress, it reads as much again first.
    ///
    /// An error of the search comes as an [`io::Error`] with the [`Error`]
    /// inside, and the search ends with it. After an error of the reader the
    /// next call tries to read again.
    pub fn next_match(&mut self) -> io::Result<Option<StreamMatch<'_>>> {
        loop {
            if self.stream.advance().map_err(io::Error::other)? {
                return Ok(Some(self.stream.current()));
            }
            if self.stream.is_done() {
                return Ok(None);
            }
            // A match in progress is searched again from its start, so the
            // text that comes before the next search grows with it. The
            // limit of the buffer bounds the text read.
            let kept = self.stream.buffer.len();
            let mut wanted = match kept > READ_SIZE {
                true => kept.min(self.stream.limit).max(1),
                false => 1,
            };
            while wanted != 0 {
                match self
                    .stream
                    .read_from(&mut self.reader, READ_SIZE.max(wanted))
                {
                    Ok(0) => {
                        self.stream.finish();
                        break;
                    }
                    Ok(length) => wanted = wanted.saturating_sub(length),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
        }
    }
}

// A search can go to another thread with its pattern.
const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<Stream<'_>>();
    sendable::<StreamReader<'_, io::Empty>>();
};
