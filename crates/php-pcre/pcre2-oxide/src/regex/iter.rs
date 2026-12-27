//! The matches of a global search, one after another.

use std::fmt;
use std::iter::FusedIterator;

use super::pool::PoolGuard;
use super::{whole, Captures, Error, Match, Until};
use crate::consts::PCRE2_NO_UTF_CHECK;
use crate::match_data::MatchData;
use crate::match_next::next_match;
use crate::r#match::GlobalSearch;

/// The place of a global search in its subject.
struct Walk<'r, 's> {
    searches: Until<'r>,
    subject: &'s [u8],
    /// The start offset and the options of the next search. There is none
    /// after the last match and after an error.
    next: Option<(usize, u32)>,
    /// The check of the subject that the last search made.
    scan: GlobalSearch,
}

impl fmt::Debug for Walk<'_, '_> {
    /// The pattern, the length of the subject and the offset of the next
    /// search.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Walk")
            .field("regex", self.searches.regex)
            .field("subject_len", &self.subject.len())
            .field("next", &self.next.map(|(start, _)| start))
            .finish()
    }
}

impl<'r, 's> Walk<'r, 's> {
    fn new(searches: Until<'r>, subject: &'s [u8]) -> Walk<'r, 's> {
        Walk {
            searches,
            subject,
            next: Some((0, 0)),
            scan: GlobalSearch::default(),
        }
    }

    /// The next match, found in `data`. `pcre2_next_match()` says where the
    /// search after it starts, so the matches are the ones of
    /// pcre2_substitute.c, pcre2_substitute() with `PCRE2_SUBSTITUTE_GLOBAL`.
    fn step(&mut self, data: &mut MatchData) -> Option<Result<Match<'s>, Error>> {
        let (start, options) = self.next.take()?;
        match self
            .searches
            .search(data, self.subject, start, options, &mut self.scan)
        {
            Ok(true) => {
                // The first search starts at offset 0 and checks a UTF
                // subject to its end. The later ones skip the check, as in
                // pcre2_substitute(), "Only need to check once".
                self.next = next_match(data, &*self.searches.regex.code, self.subject)
                    .map(|(start, options)| (start, options | PCRE2_NO_UTF_CHECK));
                Some(Ok(whole(data, self.subject)))
            }
            Ok(false) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// The matches of a pattern in a subject, which
/// [`Regex::find_iter`](super::Regex::find_iter) gives. After an error the iterator ends.
pub struct Matches<'r, 's> {
    walk: Walk<'r, 's>,
    data: PoolGuard<'r>,
}

impl<'r, 's> Matches<'r, 's> {
    pub(super) fn new(searches: Until<'r>, subject: &'s [u8]) -> Matches<'r, 's> {
        Matches {
            walk: Walk::new(searches, subject),
            data: searches.regex.pool.get(),
        }
    }

    /// Where the search for the last match started.
    pub(super) fn start_offset(&mut self) -> usize {
        self.data.data().start_offset
    }
}

impl<'s> Iterator for Matches<'_, 's> {
    type Item = Result<Match<'s>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.walk.step(self.data.data())
    }
}

impl FusedIterator for Matches<'_, '_> {}

impl fmt::Debug for Matches<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Matches").field(&self.walk).finish()
    }
}

/// The matches of a pattern in a subject with their groups, which
/// [`Regex::captures_iter`](super::Regex::captures_iter) gives. After an error the iterator ends.
pub struct CaptureMatches<'r, 's> {
    walk: Walk<'r, 's>,
    data: PoolGuard<'r>,
}

impl<'r, 's> CaptureMatches<'r, 's> {
    pub(super) fn new(searches: Until<'r>, subject: &'s [u8]) -> CaptureMatches<'r, 's> {
        CaptureMatches {
            walk: Walk::new(searches, subject),
            data: searches.regex.pool.get(),
        }
    }
}

impl<'s> Iterator for CaptureMatches<'_, 's> {
    type Item = Result<Captures<'s>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let data = self.data.data();
        let found = self.walk.step(data)?;
        let regex = self.walk.searches.regex;
        Some(found.map(|whole| {
            // Each item has a copy of its offsets. The frames stay in the
            // block of the iterator.
            let mut locs = regex.capture_locations();
            locs.set(data, true);
            Captures::new(whole.subject, locs, &regex.names)
        }))
    }
}

impl FusedIterator for CaptureMatches<'_, '_> {}

impl fmt::Debug for CaptureMatches<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CaptureMatches").field(&self.walk).finish()
    }
}

// An iterator can go to another thread with its pattern and subject.
const _: () = {
    const fn sendable<T: Send>() {}
    sendable::<Matches<'_, '_>>();
    sendable::<CaptureMatches<'_, '_>>();
};
