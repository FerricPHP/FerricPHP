//! Searches of one subject from offsets that the caller picks.

use std::fmt;

use super::pool::PoolGuard;
use super::{whole, Error, Match, Until};
use crate::r#match::GlobalSearch;

/// Searches of one subject from any offsets, made by [`Regex::searcher`].
///
/// [`Regex::searcher`]: super::Regex::searcher
pub struct Searcher<'r, 's> {
    searches: Until<'r>,
    subject: &'s [u8],
    /// The check of the subject that the last search made. It is known by
    /// the address of the subject, which the borrow keeps in place.
    scan: GlobalSearch,
    data: PoolGuard<'r>,
}

impl<'r, 's> Searcher<'r, 's> {
    pub(super) fn new(searches: Until<'r>, subject: &'s [u8]) -> Searcher<'r, 's> {
        Searcher {
            searches,
            subject,
            scan: GlobalSearch::default(),
            data: searches.regex.pool.get(),
        }
    }

    /// The first match from the offset `start`, the same one that
    /// [`Regex::find_at`](super::Regex::find_at) gives. The offsets can
    /// come in any order, and a search can follow an error.
    pub fn find_at(&mut self, start: usize) -> Result<Option<Match<'s>>, Error> {
        let data = self.data.data();
        let matched = self
            .searches
            .search(data, self.subject, start, 0, &mut self.scan)?;
        Ok(matched.then(|| whole(data, self.subject)))
    }
}

impl fmt::Debug for Searcher<'_, '_> {
    /// The pattern and the length of the subject.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Searcher")
            .field("regex", self.searches.regex)
            .field("subject_len", &self.subject.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Regex, RegexBuilder};
    use crate::consts::*;

    fn build(pattern: &str, options: u32) -> Regex {
        RegexBuilder::new().options(options).build(pattern).unwrap()
    }

    /// The offsets of a match or the code of an error.
    type Answer = Result<Option<(usize, usize)>, (i32, Option<usize>)>;

    #[test]
    fn a_searcher_gives_the_matches_of_find_at_in_any_order() {
        let subjects: [&[u8]; 7] = [
            b"",
            b"ab ab",
            "a\u{e9}b \u{20ac}\u{1f98a}a".as_bytes(),
            b"a\xffb\xc3",
            b"\xe2\x82 a\xe2\x82\xacb\xff\xffab",
            b"\xff\xff",
            b"caf\xe9",
        ];
        let patterns = [r"\w+", r"(?<=a).", r"\b", "x*", "b|$", r"(?<!\w)a", r".*\z"];
        for options in [
            0,
            PCRE2_UTF,
            PCRE2_UTF | PCRE2_UCP | PCRE2_MATCH_INVALID_UTF,
        ] {
            for pattern in patterns {
                let regex = build(pattern, options);
                for subject in subjects {
                    let mut searcher = regex.searcher(subject);
                    let end = subject.len() + 1;
                    let offsets = (0..=end)
                        .chain((0..=end).rev())
                        .chain([end / 2, 0, end / 2]);
                    for start in offsets {
                        let answer = |found: Result<Option<super::Match<'_>>, _>| -> Answer {
                            found
                                .map(|m| m.map(|m| (m.start(), m.end())))
                                .map_err(|e: super::Error| (e.code(), e.offset()))
                        };
                        assert_eq!(
                            answer(searcher.find_at(start)),
                            answer(regex.find_at(subject, start)),
                            "{pattern} {options:#x} {subject:?} from {start}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_searcher_checks_the_subject_once() {
        let subject = "\u{e9}a ".repeat(4_000);
        for options in [PCRE2_UTF, PCRE2_UTF | PCRE2_MATCH_INVALID_UTF] {
            let regex = build("a", options);
            let mut searcher = regex.searcher(subject.as_bytes());
            let (mut start, mut count, mut work) = (0, 0u64, 0);
            while let Some(found) = searcher.find_at(start).unwrap() {
                start = found.end();
                count += 1;
                work += searcher.scan.tally.enough();
            }
            assert_eq!(count, 4_000);
            // A check at each match would pass 32 million bytes.
            assert!(work < 100 * count, "{work}");
        }
    }

    #[test]
    fn a_stop_ends_the_searches_of_a_searcher() {
        let regex = build("a", 0);
        let stop = super::super::Stop::new();
        let mut searcher = regex.until(&stop).searcher(b"a a");
        assert!(searcher.find_at(1).unwrap().is_some());
        stop.cancel();
        assert!(searcher.find_at(0).unwrap_err().is_cancelled());
    }
}
