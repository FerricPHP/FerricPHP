//! The parts of a subject between the matches of a global search.

use std::fmt;
use std::iter::FusedIterator;

use super::replace::part;
use super::{Error, Matches, Until};

/// The parts of a subject between the matches of a pattern, which
/// [`Regex::split`](super::Regex::split) gives. After an error the iterator
/// ends.
pub struct Split<'r, 's> {
    matches: Matches<'r, 's>,
    subject: &'s [u8],
    /// The end of the last match, where the next part starts. There is none
    /// after the last part and after an error.
    last: Option<usize>,
    /// Whether a match came before.
    matched: bool,
}

impl<'r, 's> Split<'r, 's> {
    pub(super) fn new(searches: Until<'r>, subject: &'s [u8]) -> Split<'r, 's> {
        Split {
            matches: searches.find_iter(subject),
            subject,
            last: Some(0),
            matched: false,
        }
    }

    /// The rest of the subject after the last match.
    fn rest(&mut self) -> Option<&'s [u8]> {
        self.subject.get(self.last.take()?..)
    }

    /// The part before the next match, or the rest without one.
    fn part(&mut self, last: usize) -> Result<Option<&'s [u8]>, Error> {
        while let Some(found) = self.matches.next().transpose()? {
            if self.matched && found.start() == last && found.end() == last {
                continue;
            }
            let part = part(self.subject, last, self.matches.start_offset(), found)?;
            self.matched = true;
            self.last = Some(found.end());
            return Ok(Some(part));
        }
        Ok(self.rest())
    }
}

impl<'s> Iterator for Split<'_, 's> {
    type Item = Result<&'s [u8], Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let found = self.part(self.last?);
        if found.is_err() {
            self.last = None;
        }
        found.transpose()
    }
}

impl FusedIterator for Split<'_, '_> {}

impl fmt::Debug for Split<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Split")
            .field("matches", &self.matches)
            .field("last", &self.last)
            .finish()
    }
}

/// At most a given number of parts of a subject, which
/// [`Regex::splitn`](super::Regex::splitn) gives. After an error the iterator
/// ends.
#[derive(Debug)]
pub struct SplitN<'r, 's> {
    parts: Split<'r, 's>,
    /// How many parts can still come.
    limit: usize,
}

impl<'r, 's> SplitN<'r, 's> {
    pub(super) fn new(searches: Until<'r>, subject: &'s [u8], limit: usize) -> SplitN<'r, 's> {
        SplitN {
            parts: Split::new(searches, subject),
            limit,
        }
    }
}

impl<'s> Iterator for SplitN<'_, 's> {
    type Item = Result<&'s [u8], Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.limit = self.limit.checked_sub(1)?;
        if self.limit == 0 {
            return self.parts.rest().map(Ok);
        }
        self.parts.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.limit))
    }
}

impl FusedIterator for SplitN<'_, '_> {}
