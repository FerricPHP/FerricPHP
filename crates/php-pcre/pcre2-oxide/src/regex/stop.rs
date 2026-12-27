//! Searches that another thread or a point in time can end. The original
//! has no such thing, its callers use a callout for that.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{
    match_error, replace, whole, CaptureLocations, CaptureMatches, Captures, Error, ErrorKind,
    Match, Matches, Regex, Searcher, Split, SplitN, Stream, StreamReader,
};
use crate::consts::*;
use crate::context::MatchSettings;
use crate::match_data::MatchData;
use crate::r#match::{match_scan, GlobalSearch};

/// A signal that ends searches, for [`Regex::until`].
///
/// Clones share the signal, so one can go to another thread and stop the
/// searches from there. A stop is final, and each later search with the
/// same signal fails at its start. A short search that already runs can
/// still end with its result.
///
/// ```
/// use pcre2_oxide::{Regex, Stop};
///
/// let stop = Stop::new();
/// let other = stop.clone();
/// std::thread::spawn(move || other.cancel());
///
/// // Without the signal this search would go on for years.
/// let slow = Regex::new("(?:a|a)+b").unwrap();
/// let subject = [&b"a".repeat(60)[..], b"-b"].concat();
/// let error = slow.until(&stop).find(&subject).unwrap_err();
/// assert!(error.is_cancelled());
/// ```
#[derive(Clone, Debug, Default)]
pub struct Stop {
    cancelled: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl Stop {
    /// A signal that stops nothing until [`cancel`](Stop::cancel).
    pub fn new() -> Stop {
        Stop::default()
    }

    /// A signal that also stops the searches when `time` from now has
    /// passed. All searches with the signal share this time, such as the
    /// ones of an iterator.
    ///
    /// # Panics
    ///
    /// On `wasm32-unknown-unknown`, which has no clock.
    ///
    /// ```
    /// use pcre2_oxide::{Regex, Stop};
    /// use std::time::Duration;
    ///
    /// let slow = Regex::new("(?:a|a)+b").unwrap();
    /// let subject = [&b"a".repeat(60)[..], b"-b"].concat();
    /// let stop = Stop::after(Duration::from_millis(20));
    /// assert!(slow.until(&stop).find(&subject).unwrap_err().is_timeout());
    /// ```
    pub fn after(time: Duration) -> Stop {
        Stop {
            cancelled: Arc::default(),
            deadline: Instant::now().checked_add(time),
        }
    }

    /// Stops the searches with this signal and its clones.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// The error of a search that has to stop now, or 0.
    fn check(&self) -> i32 {
        if self.cancelled.load(Ordering::Relaxed) {
            PCRE2_ERROR_CANCELLED
        } else if passed(self.deadline) {
            PCRE2_ERROR_TIMEOUT
        } else {
            0
        }
    }
}

/// Whether a deadline has passed. Without one the clock is not read.
fn passed(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|deadline| Instant::now() >= deadline)
}

/// What can stop one search or one substitution while it runs.
#[derive(Clone, Copy)]
pub(super) struct Watch<'r> {
    stop: Option<&'r Stop>,
    /// The end of the time of [`RegexBuilder::timeout`](super::RegexBuilder::timeout).
    deadline: Option<Instant>,
}

impl Watch<'_> {
    /// The result of the function that the match calls.
    fn check(&self) -> i32 {
        match self.stop.map_or(0, Stop::check) {
            0 if passed(self.deadline) => PCRE2_ERROR_TIMEOUT,
            rc => rc,
        }
    }
}

/// The searches of a [`Regex`] that a [`Stop`] can end, made by
/// [`Regex::until`].
///
/// Each method works like the one of `Regex` with the same name. A search
/// that was stopped fails with an error for which
/// [`Error::is_cancelled`] or [`Error::is_timeout`] is true.
#[derive(Clone, Copy, Debug)]
#[must_use = "it searches only when one of its methods is called"]
pub struct Until<'r> {
    pub(super) regex: &'r Regex,
    /// `None` for the methods of `Regex`, which search through this type.
    pub(super) stop: Option<&'r Stop>,
}

impl<'r> Until<'r> {
    /// [`Regex::is_match`] until the stop.
    pub fn is_match(self, subject: &[u8]) -> Result<bool, Error> {
        self.is_match_at(subject, 0)
    }

    /// [`Regex::is_match_at`] until the stop.
    pub fn is_match_at(self, subject: &[u8], start: usize) -> Result<bool, Error> {
        self.regex
            .pool
            .with(|data| self.search(data, subject, start, 0, &mut GlobalSearch::default()))
    }

    /// [`Regex::find`] until the stop.
    pub fn find<'s>(self, subject: &'s [u8]) -> Result<Option<Match<'s>>, Error> {
        self.find_at(subject, 0)
    }

    /// [`Regex::find_at`] until the stop.
    pub fn find_at<'s>(self, subject: &'s [u8], start: usize) -> Result<Option<Match<'s>>, Error> {
        self.find_at_options(subject, start, 0, &mut GlobalSearch::default())
    }

    /// [`Regex::find_at_options`]. Not part of the API and outside semver.
    #[doc(hidden)]
    pub fn find_at_options<'s>(
        self,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<Option<Match<'s>>, Error> {
        self.regex.pool.with(|data| {
            let matched = self.search(data, subject, start, options, scan)?;
            Ok(matched.then(|| whole(data, subject)))
        })
    }

    /// [`Regex::captures`] until the stop.
    pub fn captures<'s>(self, subject: &'s [u8]) -> Result<Option<Captures<'s>>, Error> {
        let mut locs = self.regex.capture_locations();
        if self.captures_read(&mut locs, subject)?.is_none() {
            return Ok(None);
        }
        Ok(Some(Captures::new(subject, locs, &self.regex.names)))
    }

    /// [`Regex::captures_read`] until the stop.
    pub fn captures_read<'s>(
        self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at(locs, subject, 0)
    }

    /// [`Regex::captures_read_at`] until the stop.
    pub fn captures_read_at<'s>(
        self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
    ) -> Result<Option<Match<'s>>, Error> {
        self.captures_read_at_options(locs, subject, start, 0, &mut GlobalSearch::default())
    }

    /// [`Regex::captures_read_at_options`]. Not part of the API and outside
    /// semver.
    #[doc(hidden)]
    pub fn captures_read_at_options<'s>(
        self,
        locs: &mut CaptureLocations,
        subject: &'s [u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<Option<Match<'s>>, Error> {
        if !Arc::ptr_eq(&locs.code, &self.regex.code) {
            *locs = self.regex.capture_locations();
        }
        self.regex.pool.with(|data| {
            let matched = self.search(data, subject, start, options, scan);
            locs.set(data, matched == Ok(true));
            Ok(matched?.then(|| whole(data, subject)))
        })
    }

    /// [`Regex::searcher`] until the stop.
    pub fn searcher<'s>(self, subject: &'s [u8]) -> Searcher<'r, 's> {
        Searcher::new(self, subject)
    }

    /// [`Regex::find_iter`] until the stop. The time of [`Stop::after`] is
    /// for all the matches together. The iterator gives the error of the
    /// stop once and ends after it.
    pub fn find_iter<'s>(self, subject: &'s [u8]) -> Matches<'r, 's> {
        Matches::new(self, subject)
    }

    /// [`Regex::captures_iter`] until the stop, as
    /// [`find_iter`](Until::find_iter).
    pub fn captures_iter<'s>(self, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        CaptureMatches::new(self, subject)
    }

    /// [`Regex::stream`] until the stop. The stop ends the search that
    /// follows it.
    pub fn stream(self) -> Stream<'r> {
        Stream::new(self)
    }

    /// [`Regex::find_reader`] until the stop, which is looked at in each
    /// search. A read that waits goes on.
    pub fn find_reader<R: std::io::Read>(self, reader: R) -> StreamReader<'r, R> {
        StreamReader::new(self.stream(), reader)
    }

    /// [`Regex::split`] until the stop, as [`find_iter`](Until::find_iter).
    pub fn split<'s>(self, subject: &'s [u8]) -> Split<'r, 's> {
        Split::new(self, subject)
    }

    /// [`Regex::splitn`] until the stop, as [`find_iter`](Until::find_iter).
    pub fn splitn<'s>(self, subject: &'s [u8], limit: usize) -> SplitN<'r, 's> {
        SplitN::new(self, subject, limit)
    }

    /// [`Regex::replace`] until the stop.
    pub fn replace<'s>(
        self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        replace::replace(self, subject, replacement, 0)
    }

    /// [`Regex::replace_all`] until the stop.
    pub fn replace_all<'s>(
        self,
        subject: &'s [u8],
        replacement: &[u8],
    ) -> Result<Cow<'s, [u8]>, Error> {
        replace::replace(self, subject, replacement, PCRE2_SUBSTITUTE_GLOBAL)
    }

    /// [`Regex::replace_with`] until the stop.
    pub fn replace_with<'s, F, R>(
        self,
        subject: &'s [u8],
        replacement: F,
    ) -> Result<Cow<'s, [u8]>, Error>
    where
        F: FnMut(&Captures<'s>) -> R,
        R: AsRef<[u8]>,
    {
        replace::replace_with(self, subject, false, replacement)
    }

    /// [`Regex::replace_all_with`] until the stop.
    pub fn replace_all_with<'s, F, R>(
        self,
        subject: &'s [u8],
        replacement: F,
    ) -> Result<Cow<'s, [u8]>, Error>
    where
        F: FnMut(&Captures<'s>) -> R,
        R: AsRef<[u8]>,
    {
        replace::replace_with(self, subject, true, replacement)
    }

    /// [`Regex::substitute`] until the stop.
    pub fn substitute(
        self,
        subject: &[u8],
        replacement: &[u8],
        options: u32,
    ) -> Result<Vec<u8>, Error> {
        replace::substitute(self, subject, replacement, options)
    }

    /// [`Regex::work`] until the stop.
    pub fn work(self, subject: &[u8]) -> Result<u64, Error> {
        // A search counts its work only when something can stop it.
        let watch = self.watch()?.unwrap_or(Watch {
            stop: None,
            deadline: None,
        });
        let mut scan = GlobalSearch::default();
        self.regex
            .pool
            .with(|data| self.search_in(Some(watch), data, subject, 0, 0, &mut scan))?;
        Ok(scan.tally.enough())
    }

    /// Starts the time of one search, with `None` when nothing can stop it.
    /// A stop that came before is an error here, because a short search
    /// ends before its first look at it.
    #[inline]
    pub(super) fn watch(self) -> Result<Option<Watch<'r>>, Error> {
        if self.stop.is_none() && self.regex.limits.is_none() {
            return Ok(None);
        }
        self.start_watch()
    }

    /// The part of `watch()` that a plain search does without.
    #[inline(never)]
    fn start_watch(self) -> Result<Option<Watch<'r>>, Error> {
        match self.stop.map_or(0, Stop::check) {
            0 => {
                let timeout = self.regex.limits.as_deref().and_then(|l| l.timeout);
                let deadline = timeout.and_then(|time| Instant::now().checked_add(time));
                let stop = self.stop;
                let watched = stop.is_some() || deadline.is_some();
                Ok(watched.then_some(Watch { stop, deadline }))
            }
            rc => Err(Error::new(ErrorKind::Match, rc, None)),
        }
    }

    /// Calls a function with the settings of the pattern and with what can
    /// stop it.
    pub(super) fn with_settings<R>(
        self,
        watch: Option<Watch<'_>>,
        run: impl FnOnce(&MatchSettings<'_>) -> R,
    ) -> R {
        let interrupt;
        let mut settings = self
            .regex
            .limits
            .as_deref()
            .map_or_else(MatchSettings::default, |limits| limits.context.settings());
        if let Some(watch) = watch {
            interrupt = move || watch.check();
            settings.interrupt = Some(&interrupt);
        }
        run(&settings)
    }

    /// One search with `pcre2_match()` and a work limit of its own. True
    /// for a match, false for none.
    #[inline]
    pub(super) fn search(
        self,
        data: &mut MatchData,
        subject: &[u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<bool, Error> {
        scan.tally = Default::default();
        self.search_in(self.watch()?, data, subject, start, options, scan)
    }

    /// `search()` as the first part of a substitution.
    pub(super) fn search_in(
        self,
        watch: Option<Watch<'_>>,
        data: &mut MatchData,
        subject: &[u8],
        start: usize,
        options: u32,
        scan: &mut GlobalSearch,
    ) -> Result<bool, Error> {
        let code = &*self.regex.code;
        let rc = self.with_settings(watch, |settings| {
            match_scan(code, subject, start, options, settings, data, scan)
        });
        match rc {
            PCRE2_ERROR_NOMATCH => Ok(false),
            rc if rc >= 0 => Ok(true),
            rc => Err(match_error(rc, data)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::RegexBuilder;
    use super::*;
    use crate::raw::{substitute, MatchContext};

    /// A pattern and a subject whose search goes on for years.
    const SLOW: &str = "(?:a|a)+b";
    const SUBJECT: &[u8] =
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-b";

    /// The errors of every kind of search.
    fn errors(searches: Until<'_>, subject: &[u8]) -> Vec<Error> {
        let mut locs = searches.regex.capture_locations();
        let mut matches = searches.find_iter(subject);
        let mut captures = searches.captures_iter(subject);
        let mut parts = searches.split(subject);
        let mut few = searches.splitn(subject, 2);
        let errors = vec![
            searches.is_match(subject).unwrap_err(),
            searches.is_match_at(subject, 1).unwrap_err(),
            searches.find(subject).unwrap_err(),
            searches.find_at(subject, 1).unwrap_err(),
            searches.captures(subject).unwrap_err(),
            searches.captures_read(&mut locs, subject).unwrap_err(),
            searches
                .captures_read_at(&mut locs, subject, 1)
                .unwrap_err(),
            matches.next().unwrap().unwrap_err(),
            captures.next().unwrap().unwrap_err(),
            searches.replace(subject, b"").unwrap_err(),
            searches.replace_all(subject, b"").unwrap_err(),
            searches.substitute(subject, b"", 0).unwrap_err(),
            parts.next().unwrap().unwrap_err(),
            few.next().unwrap().unwrap_err(),
            searches.replace_with(subject, |_| "").unwrap_err(),
            searches.replace_all_with(subject, |_| "").unwrap_err(),
            searches.work(subject).unwrap_err(),
        ];
        assert!(matches.next().is_none() && captures.next().is_none());
        assert!(parts.next().is_none() && few.next().is_none());
        assert!(errors.iter().all(|error| error.kind() == ErrorKind::Match));
        errors
    }

    #[test]
    fn a_stop_before_the_search_ends_it() {
        let regex = Regex::new("a").unwrap();
        let stop = Stop::new();
        let found = regex.until(&stop).find(b"ba").unwrap().unwrap();
        assert_eq!(found.range(), 1..2);
        stop.clone().cancel();
        let found = errors(regex.until(&stop), b"ba");
        assert!(found.iter().all(Error::is_cancelled));
        let late = Stop::after(Duration::ZERO);
        let found = errors(regex.until(&late), b"ba");
        assert!(found.iter().all(Error::is_timeout));
        // The pattern itself and other signals go on.
        assert!(regex.is_match(b"ba").unwrap());
        assert!(regex.until(&Stop::new()).is_match(b"ba").unwrap());
        // A time without an end is no deadline.
        let long = Stop::after(Duration::MAX);
        assert!(regex.until(&long).is_match(b"ba").unwrap());
    }

    #[test]
    fn a_timeout_ends_every_kind_of_search() {
        let regex = RegexBuilder::new()
            .timeout(Duration::from_millis(1))
            .build(SLOW)
            .unwrap();
        assert!(regex.is_match(b"aab").unwrap());
        for regex in [&regex, &regex.clone()] {
            let found = errors(regex.searches(), SUBJECT);
            assert!(found.iter().all(Error::is_timeout));
        }
        // The timeout of the pattern and the signal work together.
        let found = regex.until(&Stop::new()).find(SUBJECT).unwrap_err();
        assert!(found.is_timeout());
        let long = RegexBuilder::new()
            .timeout(Duration::MAX)
            .build(SLOW)
            .unwrap();
        let stop = Stop::after(Duration::from_millis(1));
        assert!(long.until(&stop).find(SUBJECT).unwrap_err().is_timeout());
    }

    #[test]
    fn the_searches_of_an_iterator_share_the_time_of_a_stop() {
        let time = Duration::from_millis(200);
        let wait = || std::thread::sleep(2 * time);
        let regex = RegexBuilder::new().timeout(time).build("a").unwrap();
        let mut own = regex.find_iter(b"aa");
        assert!(own.next().unwrap().is_ok());
        wait();
        assert!(own.next().unwrap().is_ok());

        let stop = Stop::after(Duration::from_secs(3600));
        let mut shared = regex.until(&stop).find_iter(b"aa");
        assert!(shared.next().unwrap().is_ok());
        assert!(shared.next().unwrap().is_ok());
        let stop = Stop::after(time);
        wait();
        let mut shared = regex.until(&stop).find_iter(b"aa");
        assert!(shared.next().unwrap().unwrap_err().is_timeout());
        assert!(shared.next().is_none());
    }

    #[test]
    fn a_stop_ends_a_substitution_after_its_first_match() {
        let stop = Stop::new();
        let other = stop.clone();
        let regex = RegexBuilder::new()
            .callout(move |_| {
                other.cancel();
                0
            })
            .build(&format!("x(?C1)|{SLOW}"))
            .unwrap();
        let subject = [b"x", SUBJECT].concat();
        let until = regex.until(&stop);
        assert!(until.replace_all(&subject, b"").unwrap_err().is_cancelled());
    }

    /// The least work limit with which `run` has no error.
    fn least(run: impl Fn(u64) -> bool) -> u64 {
        let (mut low, mut high) = (0, 1 << 30);
        assert!(run(high));
        while low < high {
            let middle = (low + high) / 2;
            if run(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    #[test]
    fn a_work_limit_is_for_one_search_or_one_replacement() {
        let pattern = "(?:a|a){8}b|-";
        let subject = b"aaaaaaaa-".repeat(20);
        let limited = |limit| {
            RegexBuilder::new()
                .work_limit(limit)
                .build(pattern)
                .unwrap()
        };
        let each = least(|limit| {
            limited(limit)
                .find_iter(&subject)
                .all(|found| found.is_ok())
        });
        let all = least(|limit| limited(limit).replace_all(&subject, b"+").is_ok());
        assert!(each > 256 && all > 15 * each, "{each} {all}");
        let found = errors(limited(100).searches(), &subject);
        assert!(found.iter().all(Error::is_work_limit));
    }

    #[test]
    fn a_result_longer_than_the_first_buffer_takes_no_more_work() {
        let pattern = "(?:a|a){8}b|-";
        let subject = b"aaaaaaaa-".repeat(20);
        let replacement = b"0123456789".repeat(40);
        let grown = least(|limit| {
            let regex = RegexBuilder::new().work_limit(limit).build(pattern);
            let options = PCRE2_SUBSTITUTE_GLOBAL;
            let result = regex.unwrap().substitute(&subject, &replacement, options);
            result.is_ok_and(|text| text.len() == 20 * (8 + 400))
        });
        let regex = Regex::new(pattern).unwrap();
        let at_once = least(|limit| {
            let mut context = MatchContext::new();
            context.set_work_limit(limit);
            let mut buffer = vec![0; 10_000];
            let rc = substitute(
                regex.code(),
                &subject,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                None,
                Some(&context),
                &replacement,
                &mut buffer,
                &mut 0,
            );
            rc == 20
        });
        assert_eq!(grown, at_once);
    }
}
