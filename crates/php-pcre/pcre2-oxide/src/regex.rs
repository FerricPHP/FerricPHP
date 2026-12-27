//! The interface for Rust over the library, a compiled pattern with its
//! searches. The original has no such module, it is the face of the port.

mod builder;
mod captures;
mod error;
mod iter;
mod pool;
mod replace;
mod searcher;
mod split;
mod stop;
mod stream;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::sync::Arc;
use std::time::Duration;

pub use builder::RegexBuilder;
pub use captures::{CaptureLocations, CaptureNames, Captures};
pub use error::{Error, ErrorKind};
pub use iter::{CaptureMatches, Matches};
pub use searcher::Searcher;
pub use split::{Split, SplitN};
pub use stop::{Stop, Until};
pub use stream::{Stream, StreamMatch, StreamReader};

use crate::compile::Code;
use crate::consts::*;
use crate::context::MatchContext;
use crate::match_data::MatchData;
use crate::r#match::GlobalSearch;
use pool::Pool;

/// One match in a subject, with the offsets of its start and end in bytes.
///
/// `\K` in a lookahead can make a match end before it starts, as in
/// `(?=ab\K)` with `PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK`. Then
/// [`start`](Match::start) is greater than [`end`](Match::end), and the
/// match has no bytes.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Match<'s> {
    subject: &'s [u8],
    start: usize,
    end: usize,
}

impl<'s> Match<'s> {
    fn new(subject: &'s [u8], start: usize, end: usize) -> Match<'s> {
        Match {
            subject,
            start,
            end,
        }
    }

    /// The offset of the first byte of the match.
    pub fn start(&self) -> usize {
        self.start
    }

    /// The offset after the last byte of the match.
    pub fn end(&self) -> usize {
        self.end
    }

    /// The offsets of the match as a range, which is empty at the start of a
    /// match that ends before it starts. A slice of the subject by the range
    /// never panics.
    pub fn range(&self) -> Range<usize> {
        self.start..self.end.max(self.start)
    }

    /// The length of the match in bytes.
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the match has no bytes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes of the match. A match that ends before it starts, which
    /// `\K` in a lookahead makes, has none.
    pub fn as_bytes(&self) -> &'s [u8] {
        self.subject.get(self.start..self.end).unwrap_or_default()
    }
}

impl fmt::Debug for Match<'_> {
    /// The offsets and the bytes of the match, with the bytes outside
    /// printable ASCII escaped. The rest of the subject is left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Match")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("bytes", &self.as_bytes().escape_ascii().to_string())
            .finish()
    }
}

/// A compiled pattern that searches subjects of bytes.
///
/// Without options the pattern works as in PCRE2 by default. A character is
/// one byte, and `\w`, `\d` and the other classes know ASCII alone.
/// [`RegexBuilder::utf`] or `(*UTF)` at the start of the pattern makes it
/// read UTF-8.
///
/// A `Regex` can search from many threads at once. A clone shares the
/// compiled code.
pub struct Regex {
    pattern: Arc<Pattern>,
    code: Arc<Code>,
    names: Arc<[Option<String>]>,
    limits: Option<Arc<Limits>>,
    // The shards of the pool take more than a kibibyte, and a regex stays
    // small to move with it on the heap.
    pool: Box<Pool>,
}

/// The pattern as it was given.
struct Pattern {
    text: Box<str>,
    /// The bytes of a pattern that is no UTF-8. The text then has
    /// replacement characters.
    bytes: Option<Box<[u8]>>,
}

/// What a builder sets for the searches of its pattern.
struct Limits {
    context: MatchContext,
    timeout: Option<Duration>,
}

impl Regex {
    /// Compiles `pattern` with no options.
    ///
    /// ```
    /// use pcre2_oxide::{ErrorKind, Regex};
    ///
    /// assert!(Regex::new(r"\w+").is_ok());
    /// let error = Regex::new("a(b").unwrap_err();
    /// assert_eq!(error.kind(), ErrorKind::Compile);
    /// assert_eq!(error.offset(), Some(3));
    /// ```
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        RegexBuilder::new().build(pattern)
    }

    /// Compiles a pattern of bytes with no options. The bytes need not be
    /// UTF-8, and each of them is a character of the pattern.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let header = Regex::from_bytes(b"^\xff\xfe(.)").unwrap();
    /// let found = header.captures(b"\xff\xfea").unwrap().unwrap();
    /// assert_eq!(&found[1], b"a");
    /// ```
    pub fn from_bytes(pattern: &[u8]) -> Result<Regex, Error> {
        RegexBuilder::new().build_bytes(pattern)
    }

    fn from_parts(pattern: &[u8], code: Code, limits: Option<Arc<Limits>>) -> Regex {
        let code = Arc::new(code);
        let text = String::from_utf8_lossy(pattern);
        Regex {
            pattern: Arc::new(Pattern {
                bytes: matches!(text, Cow::Owned(_)).then(|| pattern.into()),
                text: text.into(),
            }),
            pool: Box::new(Pool::new(Arc::clone(&code))),
            names: captures::capture_names(&code),
            code,
            limits,
        }
    }

    /// The pattern as it was given. A pattern of bytes that are no UTF-8
    /// has the replacement character U+FFFD in their place, and
    /// [`as_bytes`](Regex::as_bytes) gives it unchanged.
    pub fn as_str(&self) -> &str {
        &self.pattern.text
    }

    /// The bytes of the pattern as they were given.
    pub fn as_bytes(&self) -> &[u8] {
        let pattern = &*self.pattern;
        pattern.bytes.as_deref().unwrap_or(pattern.text.as_bytes())
    }

    /// The compiled code, for the functions of [`raw`](crate::raw).
    pub fn code(&self) -> &Code {
        &self.code
    }

    /// Whether the pattern matches somewhere in `subject`.
    pub fn is_match(&self, subject: &[u8]) -> Result<bool, Error> {
        self.is_match_at(subject, 0)
    }

    /// Whether the pattern matches in `subject` from the offset `start`.
    /// Lookbehinds and `\b` see the bytes before `start`.
    pub fn is_match_at(&self, subject: &[u8], start: usize) -> Result<bool, Error> {
        self.searches().is_match_at(subject, start)
    }

    /// The first match in `subject`.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let number = Regex::new(r"\d+").unwrap();
    /// let found = number.find(b"room 101").unwrap().unwrap();
    /// assert_eq!(found.range(), 5..8);
    /// assert_eq!(number.find(b"none").unwrap(), None);
    /// ```
    pub fn find<'s>(&self, subject: &'s [u8]) -> Result<Option<Match<'s>>, Error> {
        self.find_at(subject, 0)
    }

    /// The first match in `subject` from the offset `start`. A start past
    /// the end of the subject gives the error `PCRE2_ERROR_BADOFFSET`.
    pub fn find_at<'s>(&self, subject: &'s [u8], start: usize) -> Result<Option<Match<'s>>, Error> {
        self.searches().find_at(subject, start)
    }

    /// Searches of `subject` from offsets that the caller picks, for a loop
    /// with its own rule for where the next search starts. In UTF mode each
    /// [`find_at`](Regex::find_at) checks the subject up to its end, and a
    /// searcher keeps that check for its next searches.
    ///
    /// ```
    /// use pcre2_oxide::RegexBuilder;
    ///
    /// // Matches that may overlap.
    /// let pair = RegexBuilder::new().utf(true).build(r"\w\w").unwrap();
    /// let mut searcher = pair.searcher(b"abc");
    /// let (mut start, mut found) = (0, Vec::new());
    /// while let Some(m) = searcher.find_at(start).unwrap() {
    ///     found.push(m.range());
    ///     start = m.start() + 1;
    /// }
    /// assert_eq!(found, [0..2, 1..3]);
    /// ```
    pub fn searcher<'r, 's>(&'r self, subject: &'s [u8]) -> Searcher<'r, 's> {
        self.searches().searcher(subject)
    }

    /// `find_at` with options of `pcre2_match()` and the check of the
    /// subject that the search before made. The iterators of
    /// `pcre2-oxide-compat` pass `PCRE2_NO_UTF_CHECK` after the first
    /// search. Not part of the API and outside semver.
    #[doc(hidden)]
    pub fn find_at_options<'s>(
        &self,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<Option<Match<'s>>, Error> {
        self.searches()
            .find_at_options(subject, start, options, scan)
    }

    /// The first match in `subject` with its groups.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let pair = Regex::new(r"(\w+)=(?<value>\w*)").unwrap();
    /// let found = pair.captures(b"key=on").unwrap().unwrap();
    /// assert_eq!(found.get(1).unwrap().as_bytes(), b"key");
    /// assert_eq!(found.name("value").unwrap().as_bytes(), b"on");
    /// ```
    pub fn captures<'s>(&self, subject: &'s [u8]) -> Result<Option<Captures<'s>>, Error> {
        self.searches().captures(subject)
    }

    /// Searches `subject` and puts the offsets of the groups in `locs`.
    /// Gives the whole match.
    pub fn captures_read<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at(locs, subject, 0)
    }

    /// `captures_read` from the offset `start`. Locations made by another
    /// pattern are replaced with ones of this pattern first.
    pub fn captures_read_at<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
    ) -> Result<Option<Match<'s>>, Error> {
        self.searches().captures_read_at(locs, subject, start)
    }

    /// `captures_read_at` with options of `pcre2_match()`, as
    /// `find_at_options`. Not part of the API and outside semver.
    #[doc(hidden)]
    pub fn captures_read_at_options<'s>(
        &self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<Option<Match<'s>>, Error> {
        self.searches()
            .captures_read_at_options(locs, subject, start, options, scan)
    }

    /// The name of each group, with `None` for a group without one. The
    /// first is the whole match, which has no name.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let date = Regex::new(r"(?<year>\d{4})-(\d\d)").unwrap();
    /// let names: Vec<_> = date.capture_names().collect();
    /// assert_eq!(names, [None, Some("year"), None]);
    /// ```
    pub fn capture_names(&self) -> CaptureNames<'_> {
        CaptureNames::new(&self.names)
    }

    /// The number of groups with the whole match, so at least 1.
    pub fn captures_len(&self) -> usize {
        self.names.len()
    }

    /// An empty set of group offsets for `captures_read`.
    pub fn capture_locations(&self) -> CaptureLocations {
        CaptureLocations::new(&self.code)
    }

    /// All matches in `subject`, in the order of a global search of the
    /// original. Perl with `/g`, `pcre2test` with `/g` and a substitution
    /// with `PCRE2_SUBSTITUTE_GLOBAL` find the same matches.
    ///
    /// After an empty match the search tries the same place again for a
    /// match with some bytes and moves on after that. So `a*` on `baaab`
    /// gives the matches at 0..0, 1..4, 4..4 and 5..5. The `regex` crate
    /// leaves out the empty match at 4..4, which touches the match before
    /// it.
    ///
    /// An error is given once, and the iterator ends after it.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let a = Regex::new("a*").unwrap();
    /// let found: Vec<_> = a.find_iter(b"baaab").map(|m| m.unwrap().range()).collect();
    /// assert_eq!(found, [0..0, 1..4, 4..4, 5..5]);
    /// ```
    pub fn find_iter<'r, 's>(&'r self, subject: &'s [u8]) -> Matches<'r, 's> {
        self.searches().find_iter(subject)
    }

    /// All matches in `subject` with their groups, in the order of
    /// [`find_iter`](Regex::find_iter).
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let pair = Regex::new(r"(\w+)=(\w+)").unwrap();
    /// let keys: Vec<Vec<u8>> = pair
    ///     .captures_iter(b"a=1 b=2")
    ///     .map(|found| found.unwrap().get(1).unwrap().as_bytes().to_vec())
    ///     .collect();
    /// assert_eq!(keys, [b"a", b"b"]);
    /// ```
    pub fn captures_iter<'r, 's>(&'r self, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        self.searches().captures_iter(subject)
    }

    /// The parts of `subject` between the matches.
    ///
    /// The matches are the ones of [`find_iter`](Regex::find_iter), except
    /// that an empty match right after another match separates nothing. A
    /// match at the start or at the end of the subject gives an empty part
    /// there, and a subject without a match is one part. `split` of Perl
    /// leaves out the empty parts at the end.
    ///
    /// An error is given once, and the iterator ends after it. A match that
    /// `\K` makes end before it starts, or start inside the match before it,
    /// gives the error `PCRE2_ERROR_BADSUBSPATTERN`, as in
    /// [`replace_all`](Regex::replace_all).
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let comma = Regex::new(r"\s*,\s*").unwrap();
    /// let parts: Result<Vec<_>, _> = comma.split(b"a , b,,c").collect();
    /// assert_eq!(parts.unwrap(), [&b"a"[..], b"b", b"", b"c"]);
    /// ```
    pub fn split<'r, 's>(&'r self, subject: &'s [u8]) -> Split<'r, 's> {
        self.searches().split(subject)
    }

    /// At most `limit` parts of `subject`, as [`split`](Regex::split) gives
    /// them. The last part is the rest of the subject with the matches in
    /// it. A limit of 0 gives no parts.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let colon = Regex::new(": *").unwrap();
    /// let parts: Result<Vec<_>, _> = colon.splitn(b"Date: 10:30", 2).collect();
    /// assert_eq!(parts.unwrap(), [&b"Date"[..], b"10:30"]);
    /// ```
    pub fn splitn<'r, 's>(&'r self, subject: &'s [u8], limit: usize) -> SplitN<'r, 's> {
        self.searches().splitn(subject, limit)
    }

    /// The subject with the first match replaced. Without a match it is the
    /// subject itself.
    ///
    /// The replacement has the syntax of `pcre2_substitute()`. `$1` or
    /// `${1}` is a group by number, `${name}` a group by name and `$$` a
    /// dollar. `$1a` is group 1 with an `a` after it, where the `regex`
    /// crate reads a group with the name `1a`.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let word = Regex::new(r"(\w+)").unwrap();
    /// assert_eq!(&*word.replace(b"hi there", b"[$1]").unwrap(), b"[hi] there");
    /// assert_eq!(&*word.replace_all(b"hi there", b"<$1>").unwrap(), b"<hi> <there>");
    /// ```
    pub fn replace<'s>(
        &self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        self.searches().replace(subject, replacement)
    }

    /// The subject with every match replaced. Without a match it is the
    /// subject itself.
    ///
    /// The matches are the ones of [`find_iter`](Regex::find_iter). A match
    /// that `\K` makes end before it starts gives the error
    /// `PCRE2_ERROR_BADSUBSPATTERN`, as in `pcre2_substitute()`.
    pub fn replace_all<'s>(
        &self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        self.searches().replace_all(subject, replacement)
    }

    /// The subject with the first match replaced by the result of a
    /// function, which gets the groups of the match. Without a match it is
    /// the subject itself.
    ///
    /// The result of the function goes into the new text as it is, and a
    /// `$` in it is a plain character.
    pub fn replace_with<'s, F, R>(
        &self,
        subject: &'s [u8],
        replacement: F,
    ) -> Result<Cow<'s, [u8]>, Error>
    where
        F: FnMut(&Captures<'s>) -> R,
        R: AsRef<[u8]>,
    {
        self.searches().replace_with(subject, replacement)
    }

    /// The subject with every match replaced by the result of a function,
    /// as [`replace_with`](Regex::replace_with) does for the first one.
    ///
    /// The matches and the errors are the ones of
    /// [`replace_all`](Regex::replace_all). All of them together have the
    /// work limit and the timeout of one search, and the time of the
    /// function counts too.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let number = Regex::new(r"\d+").unwrap();
    /// let doubled = number.replace_all_with(b"2 and 21", |found| {
    ///     let digits = std::str::from_utf8(&found[0]).unwrap();
    ///     (2 * digits.parse::<u32>().unwrap()).to_string()
    /// });
    /// assert_eq!(&*doubled.unwrap(), b"4 and 42");
    /// ```
    pub fn replace_all_with<'s, F, R>(
        &self,
        subject: &'s [u8],
        replacement: F,
    ) -> Result<Cow<'s, [u8]>, Error>
    where
        F: FnMut(&Captures<'s>) -> R,
        R: AsRef<[u8]>,
    {
        self.searches().replace_all_with(subject, replacement)
    }

    /// A substitution with any `PCRE2_SUBSTITUTE_` and match options of
    /// [`raw`](crate::raw). `PCRE2_SUBSTITUTE_EXTENDED` turns on the
    /// conditions such as `${1:+yes:no}` and the case escapes such as `\U`.
    ///
    /// An error in the replacement has the kind [`ErrorKind::Substitute`]
    /// and its offset in the replacement. Any other error has the kind
    /// [`ErrorKind::Match`]. The number of substitutions and a match of the
    /// caller need [`raw::substitute`](crate::raw::substitute), and
    /// `PCRE2_SUBSTITUTE_MATCHED` here gives the error `PCRE2_ERROR_NULL` of
    /// a missing match.
    ///
    /// ```
    /// use pcre2_oxide::raw::{PCRE2_SUBSTITUTE_EXTENDED, PCRE2_SUBSTITUTE_GLOBAL};
    /// use pcre2_oxide::Regex;
    ///
    /// let word = Regex::new(r"\w+").unwrap();
    /// let options = PCRE2_SUBSTITUTE_GLOBAL | PCRE2_SUBSTITUTE_EXTENDED;
    /// let upper = word.substitute(b"one two", br"\u$0", options).unwrap();
    /// assert_eq!(upper, b"One Two");
    /// ```
    pub fn substitute(
        &self,
        subject: &[u8],
        replacement: &[u8],
        options: u32,
    ) -> Result<Vec<u8>, Error> {
        self.searches().substitute(subject, replacement, options)
    }

    /// The work that the first search in `subject` takes, with or without a
    /// match, in the units of [`RegexBuilder::work_limit`]. The same search
    /// under a limit of this many units never fails with the error of the
    /// limit, which helps to choose one.
    ///
    /// The limits and the timeout of the pattern apply here too.
    ///
    /// ```
    /// use pcre2_oxide::{Regex, RegexBuilder};
    ///
    /// let pattern = "(?:a|b)+c";
    /// let usual = b"ababababc";
    /// let work = Regex::new(pattern).unwrap().work(usual).unwrap();
    /// let limited = RegexBuilder::new().work_limit(10 * work).build(pattern).unwrap();
    /// assert!(limited.is_match(usual).unwrap());
    /// let hard = [b"ab".repeat(10_000), b"-c".to_vec()].concat();
    /// let error = limited.is_match(&hard).unwrap_err();
    /// assert!(error.is_work_limit());
    /// ```
    pub fn work(&self, subject: &[u8]) -> Result<u64, Error> {
        self.searches().work(subject)
    }

    /// The same searches with a signal that can end them, from another
    /// thread with [`Stop::cancel`] or after a time with [`Stop::after`].
    ///
    /// A search looks at the signal again and again while it runs. One item
    /// of the pattern that goes over the whole subject, such as `.*+`, comes
    /// to its end before the search stops.
    ///
    /// ```
    /// use pcre2_oxide::{Regex, Stop};
    ///
    /// let word = Regex::new(r"\w+").unwrap();
    /// let stop = Stop::new();
    /// let mut words = word.until(&stop).find_iter(b"one two three");
    /// assert_eq!(words.next().unwrap().unwrap().as_bytes(), b"one");
    /// stop.cancel();
    /// assert!(words.next().unwrap().unwrap_err().is_cancelled());
    /// assert!(words.next().is_none());
    /// ```
    pub fn until<'r>(&'r self, stop: &'r Stop) -> Until<'r> {
        Until {
            regex: self,
            stop: Some(stop),
        }
    }

    /// Starts a search of a text that comes in parts, such as the packets of
    /// a connection. It finds the matches of [`find_iter`](Regex::find_iter)
    /// in the whole text, also the ones that begin in one part and end in
    /// another.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// let number = Regex::new(r"\d+").unwrap();
    /// let mut stream = number.stream();
    /// stream.push(b"7 and 12");
    /// assert_eq!(stream.next_match().unwrap().unwrap().as_bytes(), b"7");
    /// // The number may go on in the next part.
    /// assert!(stream.next_match().unwrap().is_none());
    /// stream.push(b"34 and 5");
    /// let found = stream.next_match().unwrap().unwrap();
    /// assert_eq!((found.start(), found.as_bytes()), (6, &b"1234"[..]));
    /// stream.finish();
    /// assert_eq!(stream.next_match().unwrap().unwrap().as_bytes(), b"5");
    /// assert!(stream.next_match().unwrap().is_none());
    /// ```
    ///
    /// Callouts see the text that the search keeps as their subject. A match
    /// in progress starts again with each part and calls them again.
    pub fn stream(&self) -> Stream<'_> {
        self.searches().stream()
    }

    /// Searches the text of a reader, such as a file that is larger than
    /// memory. The matches are the ones of [`find_iter`](Regex::find_iter)
    /// in the whole text.
    ///
    /// A match in progress is searched again after each read. This is slow
    /// for long matches when the reader gives a few bytes at a time.
    ///
    /// ```
    /// use pcre2_oxide::Regex;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let text = std::io::Cursor::new("key=1\nname=2\n");
    /// let setting = Regex::new(r"(?m)^(\w+)=(\d+)$").unwrap();
    /// let mut settings = setting.find_reader(text);
    /// while let Some(line) = settings.next_match()? {
    ///     println!("{} {:?}", line.start(), line.group(1));
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn find_reader<R: std::io::Read>(&self, reader: R) -> StreamReader<'_, R> {
        self.searches().find_reader(reader)
    }

    /// The searches without a signal.
    fn searches(&self) -> Until<'_> {
        Until {
            regex: self,
            stop: None,
        }
    }
}

/// The error of a failed search. An invalid UTF-8 subject has the offset of
/// the bad character, which `pcre2_get_startchar()` gives.
fn match_error(rc: i32, data: &MatchData) -> Error {
    let offset = (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1)
        .contains(&rc)
        .then(|| data.startchar());
    Error::new(ErrorKind::Match, rc, offset)
}

/// The whole match of the last search.
fn whole<'s>(data: &MatchData, subject: &'s [u8]) -> Match<'s> {
    match data.ovector() {
        [start, end, ..] => Match::new(subject, *start, *end),
        _ => Match::new(subject, 0, 0),
    }
}

impl Clone for Regex {
    fn clone(&self) -> Regex {
        Regex {
            pattern: Arc::clone(&self.pattern),
            code: Arc::clone(&self.code),
            names: Arc::clone(&self.names),
            limits: self.limits.clone(),
            pool: Box::new(Pool::new(Arc::clone(&self.code))),
        }
    }
}

impl fmt::Debug for Regex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Regex").field(&self.as_str()).finish()
    }
}

// A panic in a search leaves the pattern as it was. A panic in a callout of
// the builder unwinds through the search, the match data goes back to the
// pool and is set up again by the next search. The state of the callout
// itself is the business of the caller.
impl UnwindSafe for Regex {}
impl RefUnwindSafe for Regex {}

// A pattern and the blocks of its searches can go to other threads, as the
// compiled code and match data of the original can.
const _: () = {
    const fn shared<T: Send + Sync + UnwindSafe + RefUnwindSafe>() {}
    shared::<Regex>();
    shared::<RegexBuilder>();
    shared::<Stop>();
    shared::<Until<'_>>();
    shared::<MatchData<u8>>();
    shared::<MatchData<u16>>();
    shared::<MatchData<u32>>();
};

/// A pattern that matches `text` literally, with any options except
/// `PCRE2_LITERAL`, which reads the quote itself as text.
///
/// The text goes between `\Q` and `\E`, which PCRE2 reads as plain
/// characters, white space of extended mode included. A `\E` in the text
/// ends the quote, gets a backslash of its own and starts a new quote.
///
/// ```
/// use pcre2_oxide::{escape, Regex, RegexBuilder};
///
/// let price = Regex::new(&escape("$1.50")).unwrap();
/// assert!(price.is_match(b"costs $1.50").unwrap());
/// assert!(!price.is_match(b"costs $1x50").unwrap());
/// let spaced = RegexBuilder::new().extended(true).build(&escape("a b#")).unwrap();
/// assert!(spaced.is_match(b"a b#").unwrap());
/// ```
pub fn escape(text: &str) -> String {
    format!(r"\Q{}\E", text.replace(r"\E", r"\E\\E\Q"))
}

/// The major and minor version of PCRE2 that the port follows, such as
/// `(10, 50)`.
pub fn version() -> (u32, u32) {
    (crate::raw::PCRE2_MAJOR, crate::raw::PCRE2_MINOR)
}
