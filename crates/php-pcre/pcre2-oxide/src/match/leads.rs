//! The branches of a pattern that start with an unbounded repeat, such as
//! the `\w+` of `\w+\d`. The original tries such a pattern at each place of
//! a run of the repeated item. The first try of a run reaches every place
//! after the item that a later start in the run can reach, so when it
//! fails, the later ones fail too, and the search goes on after the run.
//!
//! This is true while the rest of a pattern depends on its place in the
//! subject alone. A back reference, a recursion, a condition, a script run,
//! a verb and a callout depend on more or have effects of their own, and a
//! pattern with one of them is searched as in the original. A DFA match
//! has one count of its calls for all starts, so each start is tried there.

use super::engine::{Frames, Matcher};
use super::property::has_prop;
use crate::code_unit::{get_char_len, CodeUnit};
use crate::compile::RealCode;
use crate::consts::{PCRE2_FIRSTLINE, PCRE2_UTF};
use crate::internal::*;
use crate::match_data::Results;
use crate::reader::{link, next_item, op, unit};
use crate::ucd::{get_ucd, ucd_category};

/// The failed tries before a search looks for the repeats at the start of
/// its pattern, and the code units of the pattern that add one more. The
/// look then costs less than the tries did.
const TRIES: usize = 8;
const UNITS_PER_TRY: usize = 16;

/// The looks in a row that skip nothing before the search tries places one
/// by one again, and the most tries it makes then. A look for an item that
/// can be empty skips nothing in text without the item, and costs more than
/// a try there.
const MISSES: u32 = 4;
const MAX_BACKOFF: usize = 1024;

/// The longest run that the first try of a run reaches. An unlimited repeat
/// stops after this count of characters, as `UNLIMITED` in the matcher.
const MAX_RUN: usize = u32::MAX as usize;

/// The step of a search from a start that failed to the next one.
pub(super) struct Advance {
    /// The failed tries before the look at the pattern. It stays at zero
    /// when the look found a repeat, so that a search without one pays for
    /// one test.
    tries: usize,
    leads: Option<Leads>,
    /// The looks in a row that skipped nothing, and the tries before the
    /// next look after `MISSES` of them.
    misses: u32,
    backoff: usize,
}

impl Advance {
    #[inline(always)]
    pub(super) fn new<U: CodeUnit>(re: &RealCode<'_, U>) -> Advance {
        Advance {
            tries: TRIES + re.code.len() / UNITS_PER_TRY,
            leads: None,
            misses: 0,
            backoff: TRIES,
        }
    }

    /// The next start that can match after a try at `start` failed. In UTF
    /// mode it can be inside a character, like the place after `start`.
    #[inline(always)]
    pub(super) fn next_start<U: CodeUnit, D: Frames + Results<U>>(
        &mut self,
        matcher: &Matcher<'_, U, D>,
        start: usize,
    ) -> usize {
        if self.tries == 0 {
            return self.after_run(matcher, start);
        }
        self.tries -= 1;
        start + 1
    }

    /// `next_start()` after enough tries. A partial match and one in the
    /// first line need each start, and a pattern with a first code unit
    /// has no repeat at its start.
    #[cold]
    #[inline(never)]
    fn after_run<U: CodeUnit, D: Frames + Results<U>>(
        &mut self,
        matcher: &Matcher<'_, U, D>,
        start: usize,
    ) -> usize {
        let re = matcher.re;
        let skips = matcher.mb.partial == 0 && may_skip(re);
        if self.leads.is_none() && skips {
            self.leads = Leads::of(*re, matcher.utf);
        }
        if !skips {
            self.tries = usize::MAX;
            return start + 1;
        }
        self.skip(matcher.usable(), start, matcher.utf)
    }

    /// php-pcre: the step of the direct way of a match with native code,
    /// which has no matcher, for a pattern whose leads it worked out
    /// before. `subject` ends where the match ends.
    pub(super) fn direct(leads: Leads, code_len: usize) -> Advance {
        Advance {
            tries: TRIES + code_len / UNITS_PER_TRY,
            leads: Some(leads),
            misses: 0,
            backoff: TRIES,
        }
    }

    /// `next_start()` of the direct way.
    #[inline(always)]
    pub(super) fn next_start_in<U: CodeUnit>(
        &mut self,
        subject: &[U],
        start: usize,
        utf: bool,
    ) -> usize {
        if self.tries == 0 {
            return self.skip(subject, start, utf);
        }
        self.tries -= 1;
        start + 1
    }

    /// The start after the run of one of the leads at `start`, which comes
    /// by turns with tries at each place while the looks skip nothing.
    #[cold]
    #[inline(never)]
    fn skip<U: CodeUnit>(&mut self, subject: &[U], start: usize, utf: bool) -> usize {
        let Some(leads) = self.leads.as_ref() else {
            self.tries = usize::MAX;
            return start + 1;
        };
        let next = leads.next_start(subject, start, utf);
        if next > start + 1 {
            self.misses = 0;
            self.backoff = TRIES;
        } else {
            self.misses += 1;
            if self.misses == MISSES {
                self.misses = 0;
                self.tries = self.backoff;
                self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
            }
        }
        next
    }
}

/// The most branches of a pattern that are looked at.
const MAX_BRANCHES: usize = 16;

/// A set of code units below 256. In UTF mode it has those below 128
/// alone, which are whole characters in every width. A run of them is a
/// part of the run of the item, and that is enough for a skip.
type Map = [u8; 32];

/// Whether a search that is not partial may skip runs at the start of the
/// pattern. The ones in the first line are each a start, and a pattern with
/// a first code unit has no repeat at its start.
pub(super) fn may_skip<U: CodeUnit>(re: &RealCode<'_, U>) -> bool {
    re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0
        && re.flags & PCRE2_FIRSTSET == 0
        && re.overall_options & PCRE2_FIRSTLINE == 0
}

/// The runs that the native code of a pattern skips by itself after a
/// failed try. Gives the maps of their items and whether a start right
/// after a run fails too, or `Err` for a run of a property, which the
/// search skips.
///
/// php-pcre: in UTF mode the maps have the code units below 128 alone,
/// which the native code reads as whole characters.
pub(super) fn native_runs<U: CodeUnit>(re: &RealCode<'_, U>) -> Result<(Vec<Map>, bool), ()> {
    let utf = re.overall_options & PCRE2_UTF != 0;
    match Leads::of(*re, utf).filter(|_| may_skip(re)) {
        None => Ok((Vec::new(), false)),
        Some(leads) if leads.prop.is_some() => Err(()),
        Some(leads) => Ok((leads.maps[..leads.count].to_vec(), leads.single)),
    }
}

/// The items that repeat at the start of the branches of a pattern.
#[derive(Clone, Copy, Debug)]
pub(super) struct Leads {
    /// The items, none of which has a code unit in common with the start
    /// of another branch.
    maps: [Map; 2],
    count: usize,
    /// The pattern has one branch, so a start right after the run fails as
    /// well.
    single: bool,
    /// The property that the item of the one branch repeats. Its run goes
    /// on over the characters that the map does not have.
    prop: Option<Prop>,
    /// The item needs one character at least, so a start at a character
    /// without the property fails too.
    needs_one: bool,
}

impl Leads {
    /// Looks for the branches that start with a repeat. Gives nothing when
    /// there are none or when the rest of the pattern does not allow a skip.
    pub(super) fn of<U: CodeUnit>(re: RealCode<'_, U>, utf: bool) -> Option<Leads> {
        let code = re.code;
        if !depends_on_place(code, utf) {
            return None;
        }

        let mut starts = [0; MAX_BRANCHES];
        let mut branches = 0;
        let mut branch = 0;
        loop {
            *starts.get_mut(branches)? = branch + 1 + U::LINK_SIZE;
            branches += 1;
            let next = branch + link(code, branch + 1);
            if next == branch || op(code, next) != OP_ALT {
                break;
            }
            branch = next;
        }
        // One branch needs no map of a property, which takes 256 tests.
        let mut firsts = [const { None::<First> }; MAX_BRANCHES];
        for (first, &at) in firsts.iter_mut().zip(&starts[..branches]) {
            *first = Some(First::of(re, at, utf, branches > 1)?);
        }

        let mut leads = Leads {
            maps: [[0; 32]; 2],
            count: 0,
            single: branches == 1,
            prop: None,
            needs_one: false,
        };
        for (i, first) in firsts.iter().flatten().enumerate() {
            let apart = firsts.iter().flatten().enumerate().all(|(k, other)| {
                let common = first.map.iter().zip(&other.map).any(|(a, b)| a & b != 0);
                k == i || !other.empty && !common
            });
            if first.repeats && apart {
                if let Some(map) = leads.maps.get_mut(leads.count) {
                    *map = first.map;
                    leads.count += 1;
                }
                // Another branch may start with a character outside the
                // map, so the run of a property has the map alone then.
                if leads.single {
                    leads.prop = first.prop;
                    leads.needs_one = !first.empty;
                }
            }
        }
        (leads.count != 0).then_some(leads)
    }

    /// The next start after a run of one of the items at `start`, or the
    /// next code unit.
    fn next_start<U: CodeUnit>(&self, subject: &[U], start: usize, utf: bool) -> usize {
        if let Some(prop) = &self.prop {
            let mut end = prop.run_end(subject, start, utf, true);
            if self.needs_one {
                end = prop.run_end(subject, end, utf, false);
            }
            // The run stops at a character that UTF mode does not allow,
            // which a match without the check of the subject reads as some
            // other character. A try starts there.
            return if end == start { start + 1 } else { end };
        }
        let has = |map: &Map, unit: &U| {
            let c = unit.to_u32();
            c < 256 && map[(c / 8) as usize] & (1 << (c & 7)) != 0
        };
        let rest = subject.get(start..).unwrap_or_default();
        for map in &self.maps[..self.count] {
            let run = rest.iter().take_while(|unit| has(map, unit)).count();
            if run > MAX_RUN {
                return start + 1;
            }
            if run != 0 {
                return start + run + usize::from(self.single);
            }
        }
        start + 1
    }
}

/// Tells whether a try of the pattern has no effect but its result, and
/// whether what follows its first item depends on the place alone.
pub(super) fn depends_on_place<U: CodeUnit>(code: &[U], utf: bool) -> bool {
    let mut at = 0;
    loop {
        match op(code, at) {
            OP_END => return true,
            OP_CALLOUT | OP_CALLOUT_STR | OP_REF | OP_REFI | OP_DNREF | OP_DNREFI | OP_RECURSE
            | OP_COND | OP_SCOND | OP_SCRIPT_RUN | OP_ASSERT_SCS => return false,
            OP_MARK..=OP_CLOSE => return false,
            _ => {}
        }
        // Damaged code can have an item without a length.
        let next = next_item(code, at, utf);
        if next <= at {
            return false;
        }
        at = next;
    }
}

/// A Unicode property of `OP_PROP` or `OP_NOTPROP`.
#[derive(Clone, Copy, Debug)]
struct Prop {
    ptype: u8,
    value: u8,
    not: bool,
}

impl Prop {
    /// Reads the item at an index. Gives the property and the code units
    /// below 256 that have it, which are left out unless `map` is set, or
    /// nothing for a type that `has_prop()` does not know.
    fn of<U: CodeUnit>(code: &[U], at: usize, map: bool) -> Option<(Map, Prop)> {
        let not = match op(code, at) {
            OP_PROP => false,
            OP_NOTPROP => true,
            _ => return None,
        };
        let prop = Prop {
            ptype: op(code, at + 1),
            value: op(code, at + 2),
            not,
        };
        prop.has(0)?;
        let mut units = [0; 32];
        for c in (0..256u32).filter(|_| map) {
            if prop.has(c)? {
                units[(c / 8) as usize] |= 1 << (c & 7);
            }
        }
        Some((units, prop))
    }

    /// Tells whether a character passes the test, as for the repeat in
    /// the matcher. The categories, the most common types, are read here
    /// without a call.
    #[inline(always)]
    fn has(&self, c: u32) -> Option<bool> {
        let has = match self.ptype {
            PT_GC => ucd_category(c) == self.value,
            PT_PC => get_ucd(c).chartype == self.value,
            _ => has_prop(c, self.ptype, self.value)?,
        };
        Some(has != self.not)
    }

    /// The end of the run at `start` of the characters that have the
    /// property, or of those that do not. In UTF mode the run takes the
    /// characters whose code units after the first are the ones that a
    /// start skips. A try from a later start in the run then reads the same
    /// characters as the first try, even in text that is not valid UTF.
    /// A run of the property that is longer than a repeat reaches gives
    /// `start`.
    fn run_end<U: CodeUnit>(&self, subject: &[U], start: usize, utf: bool, has: bool) -> usize {
        let mut at = start;
        let mut count = 0;
        while let Some(&first) = subject.get(at) {
            count += 1;
            if has && count > MAX_RUN {
                return start;
            }
            let (c, len) = get_char_len(subject, at, utf);
            let Some(units) = subject.get(at..at + len) else {
                break;
            };
            let whole = !utf
                || !U::not_first_cu(first)
                    && units.iter().skip(1).all(|&unit| U::not_first_cu(unit));
            if len == 0 || !whole || self.has(c) != Some(has) {
                break;
            }
            at += len;
        }
        at
    }
}

/// The first item of a branch.
struct First {
    /// The code units that it can start with.
    map: Map,
    /// The property of the item, when it is one.
    prop: Option<Prop>,
    /// It is an unbounded repeat of one item.
    repeats: bool,
    /// It can be empty, so that a match can start with another code unit.
    empty: bool,
}

impl First {
    /// Reads the item at an index, which may be inside groups of one
    /// branch that do not repeat. Gives nothing for an item whose code
    /// units are not known here.
    fn of<U: CodeUnit>(re: RealCode<'_, U>, mut at: usize, utf: bool, map: bool) -> Option<First> {
        let code = re.code;
        while matches!(op(code, at), OP_BRA | OP_CBRA) {
            if op(code, at + link(code, at + 1)) != OP_KET {
                return None;
            }
            at += U::OP_LENGTHS[usize::from(op(code, at))];
        }

        let c = op(code, at);
        let mut prop = None;
        let mut type_item = |item: usize| match op(code, item) {
            OP_PROP | OP_NOTPROP => {
                let (units, found) = Prop::of(code, item, map)?;
                prop = Some(found);
                Some(units)
            }
            other => type_map(re, other),
        };
        let (mut map, repeat) = match c {
            OP_CHAR => {
                let mut map = [0; 32];
                if let Some(byte) = map.get_mut((unit(code, at + 1) / 8) as usize) {
                    *byte |= 1 << (unit(code, at + 1) & 7);
                }
                (map, Repeat::None)
            }
            OP_TYPEEXACT => (type_item(at + 1 + U::IMM2_SIZE)?, Repeat::None),
            OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPOSSTAR => (type_item(at + 1)?, Repeat::Star),
            OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEPOSPLUS => (type_item(at + 1)?, Repeat::Plus),
            OP_CLASS | OP_NCLASS => {
                let after = at + 1 + U::CLASS_MAP_SIZE;
                let units = code.get(at + 1..after)?;
                let mut map = [0; 32];
                for (k, byte) in map.iter_mut().enumerate() {
                    *byte = U::byte_of(units, k)?;
                }
                let repeat = match op(code, after) {
                    OP_CRSTAR | OP_CRMINSTAR | OP_CRPOSSTAR => Repeat::Star,
                    OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => Repeat::Plus,
                    OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSQUERY => Repeat::Optional,
                    OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => Repeat::Optional,
                    _ => Repeat::None,
                };
                (map, repeat)
            }
            _ => (type_item(at)?, Repeat::None),
        };
        if utf {
            map[16..].fill(0);
        }
        let repeats = matches!(repeat, Repeat::Star | Repeat::Plus);
        Some(First {
            map,
            prop: prop.filter(|_| repeats),
            repeats,
            empty: matches!(repeat, Repeat::Star | Repeat::Optional),
        })
    }
}

/// How often the first item of a branch can match.
enum Repeat {
    None,
    Star,
    Plus,
    /// A number of times with a limit, which may be zero times.
    Optional,
}

/// The code units below 256 of a type of characters, from the tables of the
/// pattern.
fn type_map<U: CodeUnit>(re: RealCode<'_, U>, item: u8) -> Option<Map> {
    let (bits, inverted) = match item {
        OP_DIGIT | OP_NOT_DIGIT => (CBIT_DIGIT, item == OP_NOT_DIGIT),
        OP_WHITESPACE | OP_NOT_WHITESPACE => (CBIT_SPACE, item == OP_NOT_WHITESPACE),
        OP_WORDCHAR | OP_NOT_WORDCHAR => (CBIT_WORD, item == OP_NOT_WORDCHAR),
        _ => return None,
    };
    let at = CBITS_OFFSET + bits;
    let mut map: Map = re.tables.get(at..at + 32)?.try_into().ok()?;
    if inverted {
        map.iter_mut().for_each(|byte| *byte = !*byte);
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;
    use crate::raw::{compile, match_pattern, Code, MatchContext, MatchData};

    fn leads(pattern: &[u8], options: u32) -> Option<Leads> {
        let code = compile(pattern, options, None).unwrap();
        let leads = Leads::of(code.real_code(), options & PCRE2_UTF != 0);
        leads
    }

    fn run<U: CodeUnit>(
        code: &Code<U>,
        subject: &[U],
        start: usize,
        options: u32,
    ) -> (i32, Vec<usize>) {
        let mut data = MatchData::from_pattern(code);
        let rc = match_pattern(code, subject, start, options, &mut data, None);
        let pairs = usize::try_from(rc).unwrap_or(0);
        (rc, data.ovector()[..2 * pairs].to_vec())
    }

    #[test]
    fn finds_the_repeats_that_allow_a_skip() {
        let found = |pattern: &[u8], options| {
            leads(pattern, options).map(|leads| (leads.count, leads.single))
        };
        for (pattern, wanted) in [
            (&br"\w+!"[..], (1, true)),
            (br"\s*!", (1, true)),
            (br"([a-c]+?)!", (1, true)),
            (br"(?:(\d+)-)\d", (1, true)),
            (br"\d+!|[a-c]*!", (1, false)),
            (br"\d+!|[a-c]+!", (2, false)),
            (br"\d+!|[a-c]+!|\s+!", (2, false)),
            (br"\d+!|x", (1, false)),
            (br"\d+!|[x-z]!", (1, false)),
            (br"\d+!|\D+-", (2, false)),
            (br"\p{L}+!", (1, true)),
            (br"\P{Nd}*?!", (1, true)),
            (br"\p{L}+!|\d+=", (2, false)),
            (br"\d+!|\pL", (1, false)),
        ] {
            let name = String::from_utf8_lossy(pattern);
            assert_eq!(found(pattern, 0), Some(wanted), "{name}");
            assert_eq!(found(pattern, PCRE2_UTF), Some(wanted), "{name}");
        }
        for pattern in [
            // Another branch can start inside the run, or anywhere.
            &br"\w+!|a"[..],
            br"\d+!|[12]?-",
            br"\d+!|[x-z]?5",
            // A repeat with a limit counts as one that can be empty.
            br"\d+!|[x-z]{2,3}!",
            br"\w+!|\w+-",
            br"\d+!|.",
            br"\d+!|",
            // No repeat without a limit at the start.
            br"\d{2,}!",
            br"[a-c]{1,9}!",
            br"\d!",
            br"(?:\d+|a)!",
            br"(\w+!)+",
            br"\b\w+!",
            // The rest depends on more than the place, or has effects.
            br"(\w+)-\1",
            br"(\w+)(?(1)!|-)",
            br"\w+(a|(?1)b)",
            br"\w+(*SKIP)!",
            br"\w+(*ACCEPT)",
            br"\w+(?C1)!",
            br"\w+(*sr:!)",
        ] {
            let name = String::from_utf8_lossy(pattern);
            assert_eq!(found(pattern, 0), None, "{name}");
        }
        let many = [br"\d+!".to_vec(), b"|x".repeat(MAX_BRANCHES)].concat();
        assert_eq!(found(&many, 0), None);
        assert_eq!(found(&many[..many.len() - 2], 0), Some((1, false)));
    }

    #[test]
    fn goes_on_after_a_run() {
        let next = |pattern: &[u8], options, subject: &[u8], start| {
            leads(pattern, options)
                .unwrap()
                .next_start(subject, start, options & PCRE2_UTF != 0)
        };
        assert_eq!(next(br"\w+!", 0, b"abc-", 0), 4);
        assert_eq!(next(br"\w+!", 0, b"abc-", 1), 4);
        assert_eq!(next(br"\w+!", 0, b"abc-", 3), 4);
        assert_eq!(next(br"\d+!|[a-c]+!", 0, b"abc12-", 0), 3);
        assert_eq!(next(br"\d+!|[a-c]+!", 0, b"abc12-", 3), 5);
        assert_eq!(next(br"\d+!|[a-c]+!", 0, b"abc12-", 5), 6);
        assert_eq!(next(br"\d+!|[a-c]+!", 0, b"ab", 2), 3);
        // A character of two code units ends the known part of a run.
        assert_eq!(next(br"[^xy]+!", 0, b"ab\xc3\xa9x", 0), 5);
        assert_eq!(next(br"[^xy]+!", PCRE2_UTF, b"ab\xc3\xa9x", 0), 3);

        let wide = compile(&b"[a-c]+!".map(u32::from), 0, None).unwrap();
        let leads = Leads::of(wide.real_code(), false).unwrap();
        assert_eq!(leads.next_start(&[97u32, 98, 0x161, 97], 0, false), 3);
        assert_eq!(leads.next_start(&[97u32, 0x100, 97], 0, false), 2);

        // A run of a property goes over characters of several code units,
        // but not over one that UTF mode does not allow.
        let text = "Καλή μέρα".as_bytes();
        assert_eq!(next(r"\p{L}+ες".as_bytes(), PCRE2_UTF, text, 0), 9);
        assert_eq!(next(r"\p{L}+ες".as_bytes(), PCRE2_UTF, text, 4), 9);
        assert_eq!(next(r"\p{L}+ες".as_bytes(), PCRE2_UTF, text, 9), 17);
        // A repeat that needs a character also passes the ones without
        // the property.
        assert_eq!(next(br"\p{L}+?!", PCRE2_UTF, "ab, -é".as_bytes(), 0), 5);
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, "ab, -".as_bytes(), 0), 5);
        assert_eq!(next(br"\P{N}*!", PCRE2_UTF, "ab é1".as_bytes(), 0), 5);
        assert_eq!(next(br"\P{N}*!", PCRE2_UTF, "1ab".as_bytes(), 0), 1);
        // An invalid character is read as the matcher reads it, unless one
        // of its code units can be a start.
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, b"ab\xc0\x81cd", 0), 4);
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, b"ab\xed\xa0\x80cd", 0), 5);
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, b"ab\xd0x", 0), 2);
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, b"\x81ab", 0), 1);
        assert_eq!(next(br"\p{L}+!", PCRE2_UTF, b"\xc3", 0), 1);
        // Without UTF each code unit is a character, and ª is a letter.
        assert_eq!(next(br"\p{L}+!", 0, b"ab\xc3\xaa1-a", 0), 6);
        let wide = compile(&br"\pL+!".map(u32::from), 0, None).unwrap();
        let leads = Leads::of(wide.real_code(), false).unwrap();
        assert_eq!(
            leads.next_start(&[97u32, 0x161, 97, 0x2c, 0x2c, 97], 0, false),
            5
        );
        // With another branch the map alone counts.
        assert_eq!(next(br"\p{L}+!|\d+=", PCRE2_UTF, "abé!".as_bytes(), 0), 2);
    }

    /// Compares a search with one of the same pattern that tries each place.
    /// The options of the pattern can have UTF and UCP.
    fn same_as_each_start<U: CodeUnit>(units: impl Fn(&str) -> Vec<U>, utf: u32) {
        let long = ["abc".repeat(9), "12".repeat(9), " \t".repeat(9)];
        let [letters, digits, spaces] = &long;
        let subjects = [
            format!("{letters}!"),
            format!("{letters}{digits}!"),
            format!("{digits}{letters}-{digits}!{letters}"),
            format!("{spaces}{letters}{spaces}x{digits}="),
            format!("{letters}é{letters}é!{digits}é"),
            format!("{spaces}\r\n{spaces}\r\n!{digits}\r\n!"),
            format!("{letters}{spaces}{digits}"),
            "Καλή μέρα, καλές μέρες! Ωμέγα Καλημέρα κόσμε=12 Grüße!".to_string(),
            format!("ες{letters}ες!é1ς"),
            // Characters outside the first plane and the Kelvin sign.
            format!("{letters}𝔘𝔫😀𝔦!{digits}𝐀𝐁=kK\u{212a}k!"),
            // Long text without the item, then a run of it.
            format!(
                "{}{letters}!{spaces}{spaces}{spaces}{letters}=",
                ", ".repeat(30)
            ),
        ];
        let mut matches = 0;
        for pattern in [
            r"\w+!",
            r"\w*!",
            r"\d+?!",
            r"([a-c]+)=|(\d+)!",
            r"\s*\d",
            r"\s+!|x",
            r"[^!?]+=",
            r"[^xy]*$",
            r"\D+!",
            r"\w+(?<=2)!",
            r"\w+é!",
            r"\w+\b-",
            r"(?:\w+)(?=-)\K",
            r"\d+=|[a-c]+!",
            r"\d+=|é",
            r"(*CRLF)\s+\w!",
            r"(*CRLF)[^!?]+\R!",
            r"(*ANY)\s*!",
            r"\S+(*napla:!)",
            r"\p{L}+!",
            r"\p{L}+ες",
            r"\p{L}*?é!",
            r"\P{L}+\d",
            r"\p{Greek}+\s",
            r"\p{L}+=|\d+!",
            r"\pL++!",
            r"(?i)\p{Lu}+!",
            r"(?i)k+!",
            r"\p{L}*\d",
        ] {
            let name = pattern;
            let pattern = units(pattern);
            let fast = compile(&pattern, utf, None).unwrap();
            let each = compile(&pattern, utf | PCRE2_NO_START_OPTIMIZE, None).unwrap();
            let is_utf = utf & PCRE2_UTF != 0;
            // A caseless character is a property of its case set in UTF
            // mode alone.
            let found = Leads::of(fast.real_code(), is_utf).is_some();
            assert!(found || !is_utf && name == r"(?i)k+!", "{name}");
            for text in &subjects {
                let subject = units(text);
                for mut start in [0, 1, 5, 20] {
                    // A start inside a character is an error in UTF mode.
                    while is_utf && subject.get(start).is_some_and(|&u| U::not_first_cu(u)) {
                        start += 1;
                    }
                    for options in [
                        0,
                        PCRE2_NOTEMPTY,
                        PCRE2_NOTEMPTY_ATSTART,
                        PCRE2_NOTEOL,
                        PCRE2_NOTBOL,
                    ] {
                        let wanted = run(&each, &subject, start, options);
                        let result = run(&fast, &subject, start, options);
                        assert_eq!(result, wanted, "{name} {text:?} {start} {options}");
                        matches += usize::from(wanted.0 > 0);
                    }
                }
            }
        }
        assert!(matches > 400, "{matches}");
    }

    #[test]
    fn a_skip_keeps_the_result_of_a_search() {
        for utf in [0, PCRE2_UTF, PCRE2_UCP, PCRE2_UTF | PCRE2_UCP] {
            same_as_each_start(|text| text.as_bytes().to_vec(), utf);
            same_as_each_start(|text| text.encode_utf16().collect::<Vec<_>>(), utf);
            same_as_each_start(|text| text.chars().map(u32::from).collect::<Vec<_>>(), utf);
        }
    }

    #[test]
    fn a_long_run_is_tried_once() {
        // A try of each place would take the square of the length.
        let subject = [b"a".repeat(20_000), b"-!".to_vec()].concat();
        let mut context = MatchContext::new();
        context.set_work_limit(400_000);
        let search = |pattern: &[u8], options| {
            let code = compile(pattern, 0, None).unwrap();
            let mut data = MatchData::from_pattern(&code);
            match_pattern(&code, &subject, 0, options, &mut data, Some(&context))
        };
        for pattern in [&br"\w+!"[..], br"[a-c]+(?:!)", br"(\w+)\d|!\w"] {
            assert_eq!(search(pattern, 0), PCRE2_ERROR_NOMATCH);
        }
        // A pattern that needs each place keeps its cost.
        assert_eq!(search(br"(\w+)(?:!|\d\1)", 0), PCRE2_ERROR_WORKLIMIT);

        let greek = ["δ".repeat(10_000), "-!".to_string()].concat();
        let code = compile(r"\p{L}+!".as_bytes(), PCRE2_UTF, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, greek.as_bytes(), 0, 0, &mut data, Some(&context));
        assert_eq!(rc, PCRE2_ERROR_NOMATCH);
    }

    #[test]
    fn a_run_of_a_property_stops_at_invalid_utf() {
        // The failed tries before the first look at the pattern come first.
        let prefix = b"a-".repeat(TRIES);
        let subjects: [&[u8]; 4] = [
            b"ab\xc0\x81cd!",
            b"\xd0\xb4\xd0\xb4\xed\xa0\x80\xd0\xb4!",
            b"ab\xd0\xb4\xd0x!",
            b"\xff\xd0\xb4\xd0\xb4!\xd0",
        ];
        for pattern in [r"\p{L}+!", r"\P{N}*!", r"\p{L}+\xd0"] {
            let fast = compile(
                pattern.as_bytes(),
                PCRE2_UTF | PCRE2_MATCH_INVALID_UTF,
                None,
            )
            .unwrap();
            assert!(Leads::of(fast.real_code(), true).is_some(), "{pattern}");
            let warm_up = TRIES + fast.real_code().code.len() / UNITS_PER_TRY;
            assert!(prefix.len() > warm_up, "{pattern}");
            let options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF | PCRE2_NO_START_OPTIMIZE;
            let each = compile(pattern.as_bytes(), options, None).unwrap();
            for tail in subjects {
                let subject = &[&prefix[..], tail].concat()[..];
                for start in 0..subject.len() {
                    let wanted = run(&each, subject, start, 0);
                    assert_eq!(
                        run(&fast, subject, start, 0),
                        wanted,
                        "{pattern} {subject:?} {start}"
                    );
                }
            }
        }
    }
}
