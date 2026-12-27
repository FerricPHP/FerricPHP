//! The memory of failures, an addition of the port. A frame that comes to a
//! place of the pattern and of the subject from which the rest failed
//! before fails at once. Without that a pattern such as `(?:a|a)+b` comes to
//! each place again and again, in a time that doubles with each character.
//!
//! The rest of a pattern has to depend on the place alone, as `allowed()`
//! tells. The matcher has no counts of repeated groups, whose code has a
//! copy for each repetition. What is left is the start of each open group,
//! which tells an empty repetition. An outer group starts no later than the
//! one inside it. So when the innermost open group starts before the
//! place, none of them matters, and otherwise the place is not noted.
//!
//! A match uses the memory after some thousands of frames at one start
//! position. From then on each frame is made by `between_views()` and each
//! return goes through `went_back()`, the paths that also look at the
//! limits. The usual paths have no test for the memory.

use super::engine::{Matcher, Rmatch, Stack};
use super::leads::depends_on_place;
use super::MATCH_NOMATCH;
use crate::code_unit::CodeUnit;
use crate::consts::PCRE2_UNSET;
use crate::context::MatchSettings;
use crate::internal::*;
use crate::match_data::{Frames, Results};
use crate::reader::{next_item, op};

/// The setting for the memory. Its alignment lets the copies of the
/// settings take it in one step.
#[derive(Clone, Copy)]
#[repr(align(8))]
pub struct FailureMemory {
    /// The limit on its size, 0 for no memory.
    pub kibibytes: u32,
    /// The frames of one start position after which a match uses it.
    pub first: u32,
}

impl FailureMemory {
    pub const NONE: FailureMemory = FailureMemory {
        kibibytes: 0,
        first: 4096,
    };
}

/// The frames that a try counts before `between_views()` makes one. With
/// the memory in use these are all that the usual paths count.
const USUAL_FRAMES: u32 = 2;

/// The positions of one page, with one bit for each.
const PAGE_POSITIONS: usize = 4096;
const PAGE_WORDS: usize = PAGE_POSITIONS / 64;
const PAGE_BYTES: usize = PAGE_WORDS * 8;

/// The times that a full memory forgets its places in one match. After them
/// it keeps what it has, since a memory that forgets at each step costs
/// more than it saves.
const MOST_CLEARS: u32 = 4;

/// The place of a frame in the pattern and in the subject.
type Place = (usize, usize);

/// A frame that was made since the match uses the memory.
struct Made {
    /// The offset of the frame and of the one that it returns to. The end of
    /// an atomic group or of an assertion makes it return to another one.
    frame: usize,
    parent: usize,
    /// Where it started, for a frame whose failure can be noted.
    place: Option<Place>,
}

/// The places that failed, a row of pages for each position in the code.
#[derive(Default)]
struct Places {
    /// The index of the row of a position in the code, plus one.
    row_of: Vec<u32>,
    rows: Vec<Vec<Option<Box<[u64; PAGE_WORDS]>>>>,
    /// The position in the code of each row.
    ecodes: Vec<usize>,
    /// The size of the index, of the rows and of their pages.
    bytes: usize,
    /// The times that the memory forgot its places.
    clears: u32,
}

impl Places {
    fn contains(&self, (ecode, eptr): Place) -> bool {
        let row = match self.row_of.get(ecode) {
            Some(&row) if row != 0 => &self.rows[row as usize - 1],
            _ => return false,
        };
        match row.get(eptr / PAGE_POSITIONS) {
            Some(Some(page)) => page[eptr % PAGE_POSITIONS / 64] >> (eptr % 64) & 1 != 0,
            _ => false,
        }
    }

    /// Adds a place. When the memory would have more than `limit` bytes, it
    /// forgets all places first.
    fn insert(&mut self, (ecode, eptr): Place, limit: usize) {
        const INDEX: usize = size_of::<u32>();
        const ENTRY: usize = size_of::<Option<Box<[u64; PAGE_WORDS]>>>();
        let at = eptr / PAGE_POSITIONS;
        let Some(&row) = self.row_of.get(ecode) else {
            return;
        };
        let length = match row {
            0 => 0,
            row => self.rows[row as usize - 1].len(),
        };
        let mut more = (at + 1).saturating_sub(length) * ENTRY;
        if at >= length || self.rows[row as usize - 1][at].is_none() {
            more += PAGE_BYTES;
        }
        if more != 0 && self.bytes + more > limit {
            if self.clears == MOST_CLEARS {
                return;
            }
            self.clears += 1;
            for &ecode in &self.ecodes {
                self.row_of[ecode] = 0;
            }
            self.rows.clear();
            self.ecodes.clear();
            self.bytes = self.row_of.len() * INDEX;
            more = (at + 1) * ENTRY + PAGE_BYTES;
            if self.bytes + more > limit {
                return;
            }
        }
        self.bytes += more;
        if self.row_of[ecode] == 0 {
            self.rows.push(Vec::new());
            self.ecodes.push(ecode);
            // The code has less than 2^32 positions with a frame.
            self.row_of[ecode] = self.rows.len() as u32;
        }
        let row = &mut self.rows[self.row_of[ecode] as usize - 1];
        if row.len() <= at {
            row.resize_with(at + 1, || None);
        }
        let page = row[at].get_or_insert_with(|| Box::new([0; PAGE_WORDS]));
        page[eptr % PAGE_POSITIONS / 64] |= 1 << (eptr % 64);
    }
}

/// The memory of one match.
pub(crate) struct Failures {
    /// The most bytes for the places.
    limit: usize,
    /// The frames of a start position after which the memory is used, until
    /// it is.
    first: u32,
    in_use: bool,
    places: Places,
    /// The frames that the match can return from, the innermost one last.
    made: Vec<Made>,
    /// `MatchBlock::look_below` of a match that looks at its work.
    look_below: usize,
}

impl Failures {
    /// The memory for a match. It is in a box, so that the matches without
    /// it have only a pointer to set and to look at.
    #[cold]
    pub fn new<U: CodeUnit>(settings: &MatchSettings<'_, U>) -> Box<Failures> {
        Box::new(Failures {
            limit: (settings.failure_memory.kibibytes as usize).saturating_mul(1024),
            first: settings.failure_memory.first.max(USUAL_FRAMES),
            in_use: false,
            places: Places::default(),
            made: Vec::new(),
            look_below: 0,
        })
    }

    /// The count of frames at which the match has to look at the memory.
    pub fn stop(&self) -> u32 {
        match self.in_use {
            true => USUAL_FRAMES,
            false => self.first,
        }
    }
}

/// Tells whether the rest of the pattern depends on the place alone.
/// `\K` changes the start of the match, after which an empty match may be
/// refused. A lookahead that is not atomic goes back to its start, and a
/// lookbehind of varying length has to end at it.
fn allowed<U: CodeUnit>(code: &[U], utf: bool) -> bool {
    if !depends_on_place(code, utf) {
        return false;
    }
    // The walk of `depends_on_place()` came to the end with the same steps.
    let mut at = 0;
    loop {
        match op(code, at) {
            OP_END => return true,
            OP_SET_SOM | OP_VREVERSE | OP_ASSERT_NA | OP_ASSERTBACK_NA => return false,
            _ => at = next_item(code, at, utf),
        }
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Uses the memory from the next frame on, when the match came to the
    /// count of frames for that. Forgets the setting when the pattern
    /// cannot use it.
    pub(super) fn use_failures(&mut self) {
        let Some(failures) = &mut self.failures else {
            return;
        };
        if failures.in_use || self.mb.match_call_count < failures.first {
            return;
        }
        // The index of the rows counts in the limit, which has to leave
        // room for some pages too.
        let index = self.code.len() * size_of::<u32>();
        if index + 4 * PAGE_BYTES > failures.limit || !allowed(self.code, self.utf) {
            self.failures = None;
            return;
        }
        failures.in_use = true;
        failures.places.row_of = vec![0; self.code.len()];
        failures.places.bytes = index;
        failures.look_below = self.mb.look_below;
        self.mb.look_below = usize::MAX;
    }

    /// Sets the offset of a frame below which a return looks at the work.
    pub(super) fn set_look_below(&mut self, offset: usize) {
        match &mut self.failures {
            Some(failures) if failures.in_use => failures.look_below = offset,
            _ => self.mb.look_below = offset,
        }
    }

    /// Tells whether a return to the frame at `f` has to look at the work.
    pub(super) fn looks_below(&self, f: usize) -> bool {
        match &self.failures {
            Some(failures) if failures.in_use => f < failures.look_below,
            _ => true,
        }
    }

    /// Notes the new frame at the offset `n` that the current one asks for.
    /// True when the frame would fail, as another one at its place did.
    /// The frame is not made then.
    pub(super) fn failed_before(&mut self, st: &Stack<'_>, n: usize, args: Rmatch) -> bool {
        if !self.failures.as_ref().is_some_and(|it| it.in_use) {
            return false;
        }
        let place = self.place_of(st, args);
        let Some(failures) = &mut self.failures else {
            return false;
        };
        // The frames of an earlier try can still be there.
        if self.mb.match_call_count <= USUAL_FRAMES {
            failures.made.clear();
        }
        if place.is_some_and(|place| failures.places.contains(place)) {
            return true;
        }
        while failures.made.last().is_some_and(|made| made.frame >= n) {
            failures.made.pop();
        }
        failures.made.push(Made {
            frame: n,
            parent: st.f(),
            place,
        });
        false
    }

    /// The place of a new frame, unless its result depends on the start of
    /// an open group. A frame that opens a group starts where the group
    /// does.
    fn place_of(&self, st: &Stack<'_>, args: Rmatch) -> Option<Place> {
        if args.group != 0 {
            return None;
        }
        let frame = st.fr();
        let eptr = match args.eptr {
            PCRE2_UNSET => frame.eptr(),
            eptr => eptr,
        };
        let group = frame.last_group_offset();
        if group != PCRE2_UNSET {
            let start = self.group_start(st, group).ok()?;
            if st.frame(start).eptr() >= eptr {
                return None;
            }
        }
        Some((args.ecode, eptr))
    }

    /// Notes the place of the frame at the offset `from` when it returned
    /// to the frame at `to` without a match.
    pub(super) fn returned(&mut self, from: usize, to: usize, rrc: i32) {
        let new_try = self.mb.match_call_count <= USUAL_FRAMES;
        let Some(failures) = &mut self.failures else {
            return;
        };
        if new_try {
            failures.made.clear();
        }
        while let Some(made) = failures.made.pop_if(|made| made.frame > to) {
            // A frame that ended an atomic group returns to the frame
            // before the group. The group did not fail then, and another
            // of its branches must not be tried.
            if made.frame == from && made.parent == to && rrc == MATCH_NOMATCH {
                if let Some(place) = made.place {
                    failures.places.insert(place, failures.limit);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::consts::*;
    use crate::raw::{compile, match_pattern, MatchContext, MatchData};

    /// The result of a match with its offsets.
    fn run(
        pattern: &[u8],
        options: u32,
        subject: &[u8],
        context: &MatchContext,
    ) -> (i32, Vec<usize>) {
        let code = compile(pattern, options, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, subject, 0, 0, &mut data, Some(context));
        let pairs = usize::try_from(rc).unwrap_or(0);
        (rc, data.ovector()[..2 * pairs].to_vec())
    }

    /// Settings that use the memory from the first frame that can.
    fn at_once(kibibytes: u32) -> MatchContext {
        let mut context = MatchContext::new();
        context.set_failure_memory(kibibytes);
        context.set_failure_memory_start(0);
        context
    }

    #[test]
    fn a_pattern_that_doubles_its_time_comes_to_an_end() {
        let subject = [&b"a".repeat(500)[..], b"-b"].concat();
        let mut context = MatchContext::new();
        context.set_match_limit(200_000);
        for pattern in [
            &br"(?:a|a)+b"[..],
            br"(a+)+b",
            br"^(?:a?)*?(?:a|aa)+b",
            br"(?=((?:a|a)+b))a",
            br"(?>(?:a|aa)+b)",
            br"a((a|a)*)*b",
            br"(?:(a|b|ab)*+x|a)+b",
        ] {
            let text = String::from_utf8_lossy(pattern);
            context.set_failure_memory(0);
            let plain = run(pattern, 0, &subject, &context).0;
            context.set_failure_memory(1024);
            let with = run(pattern, 0, &subject, &context).0;
            assert_eq!(with, PCRE2_ERROR_NOMATCH, "{text}");
            assert!([PCRE2_ERROR_MATCHLIMIT, with].contains(&plain), "{text}");
        }
        // The memory does not apply, so the limit does.
        for pattern in [&br"(a|a)+\1b"[..], br"(*MARK:x)(?:a|a)+b", br"\K(?:a|a)+b"] {
            assert_eq!(
                run(pattern, 0, &subject, &context).0,
                PCRE2_ERROR_MATCHLIMIT
            );
        }
    }

    #[test]
    fn a_small_memory_gives_the_same_result() {
        let subject = [&b"a".repeat(40)[..], b"-", &b"a".repeat(9_000), b"c"].concat();
        for kibibytes in [3, 4, 5, 1024] {
            let found = run(br"(?:a|a)+c", 0, &subject, &at_once(kibibytes));
            assert_eq!(found, (1, vec![41, 9_042]), "{kibibytes}");
        }
    }

    /// The end of an atomic group is no failure of the group, after which
    /// its next branch would be tried.
    #[test]
    fn an_atomic_group_keeps_its_first_way() {
        for (pattern, subject) in [
            (&br"(?:x|(?=x))*(?:(?>a(?:b|bc)))d"[..], &b"xabcd"[..]),
            (br"(?:(?>a|ab)c|(?>a|ab)d)", b"abc"),
            (br"(?:a|a)(?>b(?:c|cd))e", b"abcde"),
            (br"(?:x??(?>(?:a|ab)(?:c|bcd))d|y)+", b"xabcdd"),
        ] {
            assert_eq!(
                run(pattern, 0, subject, &at_once(64)),
                run(pattern, 0, subject, &MatchContext::new()),
            );
        }
    }

    /// Patterns of random groups, repeats and assertions give the result of
    /// a match without the memory.
    #[test]
    fn random_patterns_give_the_same_result() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) as usize % below
        };
        fn item(next: &mut impl FnMut(usize) -> usize, depth: usize, out: &mut String) {
            const ATOMS: [&str; 12] = [
                "a", "b", "c", ".", "[ab]", "\\w", "\\b", "^", "$", "(?<=a)", "(?<!b)", "",
            ];
            const OPENS: [&str; 10] = [
                "(", "(", "(?:", "(?:", "(?>", "(?=", "(?!", "(?<=a|", "(?*", "(?<*a|",
            ];
            const REPEATS: [&str; 14] = [
                "", "", "", "*", "+", "?", "*?", "+?", "??", "*+", "++", "{2}", "{1,3}", "{0,2}?",
            ];
            if depth == 0 || next(3) == 0 {
                let atom = ATOMS[next(ATOMS.len())];
                out.push_str(atom);
                if !atom.is_empty() && !"^$".contains(atom) && atom != "\\b" {
                    out.push_str(REPEATS[next(REPEATS.len())]);
                }
                return;
            }
            let open = OPENS[next(OPENS.len())];
            out.push_str(open);
            if open.starts_with("(?<") {
                out.push_str(["b)", "cb)", "(b|c))"][next(3)]);
                return;
            }
            for branch in 0..1 + next(3) {
                if branch != 0 {
                    out.push('|');
                }
                for _ in 0..1 + next(3) {
                    item(next, depth - 1, out);
                }
            }
            out.push(')');
            out.push_str(REPEATS[next(REPEATS.len())]);
        }
        let (mut compared, mut found) = (0, 0);
        let rounds = if cfg!(miri) { 20 } else { ROUNDS };
        for _ in 0..rounds {
            let mut pattern = String::new();
            for _ in 0..1 + next(3) {
                item(&mut next, 3, &mut pattern);
            }
            let options = [0, PCRE2_UTF, PCRE2_NO_AUTO_POSSESS, PCRE2_ENDANCHORED][next(4)]
                | [0, PCRE2_NO_START_OPTIMIZE][next(2)];
            // Some texts are long enough for a small memory to be full.
            let length = match next(8) {
                0 => 200 + next(3_000),
                _ => 1 + next(14),
            };
            let subject: Vec<u8> = (0..length).map(|_| b"aaabbc"[next(6)]).collect();
            let offset = next(4).min(length);
            let notempty = [0, 0, PCRE2_NOTEMPTY, PCRE2_NOTEMPTY_ATSTART][next(4)]
                | [0, 0, PCRE2_NOTBOL, PCRE2_NOTEOL][next(4)];
            let kibibytes = [3, 4, 64][next(3)];
            let Ok(code) = compile(pattern.as_bytes(), options, None) else {
                continue;
            };
            let result = |context: &MatchContext| {
                let mut data = MatchData::from_pattern(&code);
                let rc = match_pattern(&code, &subject, offset, notempty, &mut data, Some(context));
                let pairs = usize::try_from(rc).unwrap_or(0);
                (rc, data.ovector()[..2 * pairs].to_vec())
            };
            let mut plain = MatchContext::new();
            plain.set_match_limit(10_000);
            let wanted = result(&plain);
            if wanted.0 == PCRE2_ERROR_MATCHLIMIT {
                continue;
            }
            let text = String::from_utf8_lossy(&subject);
            assert_eq!(
                result(&at_once(kibibytes)),
                wanted,
                "{pattern} {options:#x} {offset} {notempty:#x} {kibibytes} {text}"
            );
            compared += 1;
            found += usize::from(wanted.0 > 0);
        }
        assert!(
            cfg!(miri) || compared > ROUNDS / 2 && found > ROUNDS / 8,
            "{compared} {found}"
        );
    }

    /// The patterns that the test of random ones makes.
    const ROUNDS: usize = 3_000;

    /// The memory starts after the frames that its setting tells, and only
    /// when its limit has room for the index of the code and four pages.
    #[test]
    fn the_memory_starts_when_its_settings_let_it() {
        let subject = [&b"a".repeat(500)[..], b"-b"].concat();
        // About 600 code units, whose index is 2.4 KiB.
        let pattern = [&b"(?:a|a)+b"[..], &[b'c'; 300]].concat();
        let result = |kibibytes: u32, first: u32| {
            let mut context = at_once(kibibytes);
            context.set_failure_memory_start(first);
            context.set_match_limit(200_000);
            run(&pattern, PCRE2_NO_START_OPTIMIZE, &subject, &context).0
        };
        assert_eq!(result(5, 0), PCRE2_ERROR_NOMATCH);
        assert_eq!(result(4, 0), PCRE2_ERROR_MATCHLIMIT);
        assert_eq!(result(5, 1_000), PCRE2_ERROR_NOMATCH);
        assert_eq!(result(5, 1_000_000), PCRE2_ERROR_MATCHLIMIT);
    }

    /// The memory counts the index, each entry of a row and each page in
    /// its size. A place that needs more than the limit makes it forget
    /// all places, a few times in one match at most.
    #[test]
    fn places_count_their_bytes_against_the_limit() {
        use super::{Places, MOST_CLEARS, PAGE_BYTES, PAGE_POSITIONS};
        // An entry is a pointer to a page, 4 bytes on 32-bit targets.
        const ENTRY: usize = size_of::<usize>();
        const INDEX: usize = 10 * 4;
        assert_eq!(PAGE_BYTES, 512);
        let mut places = Places {
            row_of: vec![0; 10],
            bytes: INDEX,
            ..Places::default()
        };
        let far = usize::MAX;
        // A new row with its first page.
        places.insert((3, 5), far);
        assert_eq!(places.bytes, INDEX + ENTRY + PAGE_BYTES);
        assert!(places.contains((3, 5)));
        assert!(!places.contains((3, 6)) && !places.contains((4, 5)));
        // The same page.
        places.insert((3, 6), far);
        assert_eq!(places.bytes, INDEX + ENTRY + PAGE_BYTES);
        // A longer row with a page at its end, then one in a gap.
        places.insert((3, 2 * PAGE_POSITIONS + 1), far);
        assert_eq!(places.bytes, INDEX + 3 * ENTRY + 2 * PAGE_BYTES);
        places.insert((3, PAGE_POSITIONS), far);
        let full = INDEX + 3 * ENTRY + 3 * PAGE_BYTES;
        assert_eq!(places.bytes, full);
        assert!(places.contains((3, PAGE_POSITIONS)));
        // A limit that the new place just fits in.
        places.insert((5, 0), full + ENTRY + PAGE_BYTES);
        assert_eq!(
            (places.bytes, places.clears),
            (full + ENTRY + PAGE_BYTES, 0)
        );
        // One byte less forgets the others first.
        let limit = full + 2 * ENTRY + 2 * PAGE_BYTES - 1;
        places.insert((7, 0), limit);
        assert_eq!(
            (places.bytes, places.clears),
            (INDEX + ENTRY + PAGE_BYTES, 1)
        );
        assert!(places.contains((7, 0)) && !places.contains((3, 5)));
        // A place that just fits in an empty memory.
        let two = INDEX + 2 * ENTRY + PAGE_BYTES;
        places.insert((8, PAGE_POSITIONS), two);
        assert_eq!((places.bytes, places.clears), (two, 2));
        assert!(places.contains((8, PAGE_POSITIONS)));
        // A place too far for the limit even in an empty memory is left.
        places.insert((8, 1000 * PAGE_POSITIONS), limit);
        assert_eq!((places.bytes, places.clears), (INDEX, 3));
        assert!(!places.contains((8, 1000 * PAGE_POSITIONS)) && !places.contains((7, 0)));
        // After the last time it forgets, the memory keeps what it has.
        for clears in 4..=MOST_CLEARS {
            places.insert((9, 0), INDEX + ENTRY + PAGE_BYTES);
            places.insert((9, PAGE_POSITIONS), INDEX + ENTRY + PAGE_BYTES);
            assert_eq!(places.clears, clears);
        }
        places.insert((9, 0), INDEX + ENTRY + PAGE_BYTES);
        places.insert((9, PAGE_POSITIONS), INDEX + ENTRY + PAGE_BYTES);
        assert_eq!(
            (places.bytes, places.clears),
            (INDEX + ENTRY + PAGE_BYTES, MOST_CLEARS)
        );
        assert!(places.contains((9, 0)) && !places.contains((9, PAGE_POSITIONS)));
    }
}
