//! The captured groups of a match.

use std::fmt;
use std::sync::Arc;

use super::Match;
use crate::compile::Code;
use crate::consts::PCRE2_UNSET;
use crate::match_data::MatchData;
use crate::name_table::NameTable;
use crate::substring::substring_nametable_scan;

/// The names of the groups from the name table of the pattern, with a slot
/// for each group and one for the whole match, which has no name. Groups
/// that share a name each have it.
pub(super) fn capture_names(code: &Code) -> Arc<[Option<String>]> {
    let real = code.real_code();
    let mut names = vec![None; usize::from(real.top_bracket) + 1];
    let table = NameTable::of(real);
    for index in 0..table.len() {
        if let Some(slot) = names.get_mut(table.number(index) as usize) {
            *slot = Some(String::from_utf8_lossy(table.name(index)).into_owned());
        }
    }
    names.into()
}

/// The names of the groups of a pattern, which
/// [`Regex::capture_names`](super::Regex::capture_names) gives. The first is
/// the whole match, which has no name.
#[derive(Clone, Debug)]
pub struct CaptureNames<'r>(std::slice::Iter<'r, Option<String>>);

impl<'r> CaptureNames<'r> {
    pub(super) fn new(names: &'r [Option<String>]) -> CaptureNames<'r> {
        CaptureNames(names.iter())
    }
}

impl<'r> Iterator for CaptureNames<'r> {
    type Item = Option<&'r str>;

    fn next(&mut self) -> Option<Option<&'r str>> {
        self.0.next().map(Option::as_deref)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for CaptureNames<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(Option::as_deref)
    }
}

impl ExactSizeIterator for CaptureNames<'_> {}

impl std::iter::FusedIterator for CaptureNames<'_> {}

/// The offsets of the groups of a search, which
/// [`Regex::captures_read`](super::Regex::captures_read) fills. One set can
/// serve many searches of its pattern. Before a search and after one
/// without a match no group is set.
///
/// A set has a copy of the offsets alone. The frames of the matcher stay in
/// the pattern for its next search.
#[derive(Clone)]
pub struct CaptureLocations {
    pub(super) code: Arc<Code>,
    offsets: Box<[usize]>,
    matched: bool,
}

impl CaptureLocations {
    pub(super) fn new(code: &Arc<Code>) -> CaptureLocations {
        let pairs = usize::from(code.real_code().top_bracket) + 1;
        CaptureLocations {
            code: Arc::clone(code),
            offsets: vec![PCRE2_UNSET; 2 * pairs].into(),
            matched: false,
        }
    }

    /// Takes the offsets of the last search in `data`, or none of them
    /// when it found no match.
    pub(super) fn set(&mut self, data: &MatchData, matched: bool) {
        self.matched = matched;
        if matched {
            let ovector = data.ovector();
            let length = self.offsets.len().min(ovector.len());
            self.offsets[..length].copy_from_slice(&ovector[..length]);
        }
    }

    /// The start and end of group `i`, if it took part in the match. Group 0
    /// is the whole match.
    pub fn get(&self, i: usize) -> Option<(usize, usize)> {
        if !self.matched {
            return None;
        }
        let at = i.checked_mul(2)?;
        match self.offsets.get(at..at.checked_add(2)?)? {
            &[start, end] if start != PCRE2_UNSET && end != PCRE2_UNSET => Some((start, end)),
            _ => None,
        }
    }

    /// The number of groups with the whole match, so at least 1.
    pub fn len(&self) -> usize {
        self.offsets.len() / 2
    }

    /// Whether there are no groups, which is never so, since the whole match
    /// counts.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The number of the group named `name` that took part in the match.
    /// When several groups share the name it is the first of them that is
    /// set, as in pcre2_substring.c, pcre2_substring_get_byname().
    pub(super) fn number(&self, name: &str) -> Option<usize> {
        let (first, last) = substring_nametable_scan(&*self.code, name.as_bytes()).ok()?;
        let table = NameTable::of(self.code.real_code());
        table
            .numbers(first, last - first + 1)
            .map(|number| number as usize)
            .find(|&number| self.get(number).is_some())
    }
}

impl fmt::Debug for CaptureLocations {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offsets = (0..self.len()).map(|i| self.get(i));
        f.debug_tuple("CaptureLocations")
            .field(&offsets.collect::<Vec<_>>())
            .finish()
    }
}

/// The groups of one match. A group can be taken by number or by name, and
/// indexing with `[]` gives its bytes.
#[derive(Clone)]
pub struct Captures<'s> {
    subject: &'s [u8],
    locs: CaptureLocations,
    names: Arc<[Option<String>]>,
}

impl<'s> Captures<'s> {
    pub(super) fn new(
        subject: &'s [u8],
        locs: CaptureLocations,
        names: &Arc<[Option<String>]>,
    ) -> Captures<'s> {
        Captures {
            subject,
            locs,
            names: Arc::clone(names),
        }
    }

    /// Group `i`, if it took part in the match. Group 0 is the whole match.
    pub fn get(&self, i: usize) -> Option<Match<'s>> {
        let (start, end) = self.locs.get(i)?;
        Some(Match::new(self.subject, start, end))
    }

    /// The group named `name`, if it took part in the match. When several
    /// groups share the name it is the first of them that is set.
    pub fn name(&self, name: &str) -> Option<Match<'s>> {
        self.get(self.locs.number(name)?)
    }

    /// The number of groups with the whole match, so at least 1.
    pub fn len(&self) -> usize {
        self.locs.len()
    }

    /// Whether there are no groups, which is never so, since the whole match
    /// counts.
    pub fn is_empty(&self) -> bool {
        self.locs.is_empty()
    }
}

impl fmt::Debug for Captures<'_> {
    /// A map from the name or number of each group to its bytes, with the
    /// bytes outside printable ASCII escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Groups<'c, 's>(&'c Captures<'s>);
        impl fmt::Debug for Groups<'_, '_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let mut map = f.debug_map();
                for slot in 0..self.0.len() {
                    let text = self
                        .0
                        .get(slot)
                        .map(|m| m.as_bytes().escape_ascii().to_string());
                    match self.0.names.get(slot).and_then(Option::as_ref) {
                        Some(name) => map.entry(name, &text),
                        None => map.entry(&slot, &text),
                    };
                }
                map.finish()
            }
        }
        f.debug_tuple("Captures").field(&Groups(self)).finish()
    }
}

impl std::ops::Index<usize> for Captures<'_> {
    type Output = [u8];

    /// The bytes of group `i`.
    ///
    /// # Panics
    ///
    /// When group `i` does not exist or took no part in the match. `get`
    /// gives `None` instead.
    fn index(&self, i: usize) -> &[u8] {
        self.get(i)
            .map(|m| m.as_bytes())
            .unwrap_or_else(|| panic!("no group at index '{i}'"))
    }
}

impl std::ops::Index<&str> for Captures<'_> {
    type Output = [u8];

    /// The bytes of the group with the name.
    ///
    /// # Panics
    ///
    /// When no group has the name or the group took no part in the match.
    /// `name` gives `None` instead.
    fn index(&self, name: &str) -> &[u8] {
        self.name(name)
            .map(|m| m.as_bytes())
            .unwrap_or_else(|| panic!("no group named '{name}'"))
    }
}
