// Derived from ICU 74.2 icu4c/source/i18n/translit.cpp
// (Transliterator::filteredTransliterate, createInstance, toRules),
// i18n/cpdtrans.cpp (CompoundTransliterator), i18n/casetrn.cpp,
// i18n/titletrn.cpp, i18n/nortrans.cpp, i18n/anytrans.cpp
// (AnyTransliterator, ScriptRunIterator), i18n/uni2name.cpp and
// i18n/name2uni.cpp.
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 1999-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 2001-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (c) 2002-2014, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The `Transliterator` behind PHP's: ids are read by [`super::tridpars`]
//! and looked up by [`super::transreg`]; the rule sets of ICU4X's data run
//! on [`super::rbt`], the rest here.
//!
//! A filter cuts the text into runs, and each run goes through all that the
//! filter stands before; the text around a run is not changed but seen
//! (`[Σ] Lower` makes the sigma of `ΑΣ` a final one). So every step works
//! on a run of a [`Text`]: see [`Step::apply`].
//!
//! PHP's `transliterator_transliterate($id, …)` makes the transliterator
//! anew at each call. So a thread keeps the rule sets it has used and what
//! the last ids came to, up to [`MOST_KEPT`].

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use icu_casemap::{CaseMapper, CaseMapperBorrowed};
use icu_experimental::transliterate::provider::{SimpleId, TransliteratorRulesV1};
use icu_experimental::transliterate::RuleCollection;
use icu_locale_core::{LanguageIdentifier, Locale};
use icu_provider::{
    DataIdentifierBorrowed, DataMarkerAttributes, DataPayload, DataProvider, DataRequest,
};

use super::rbt::{self, last_len, Group, Text};
use super::transreg::{self, Entry, RULE_SETS};
use super::tridpars::{self, Rules, FORWARD, REVERSE};
use super::uset::{code_point, is_white_space, push_code_point, Points, UnicodeSet};
use crate::error::UErrorCode;
use crate::ffi::UParseError;
use crate::norm::{self, Form};
use crate::uprops;
use crate::ustr;

/// How far a step looks for a cased letter or a script around a run, in
/// code units. ICU goes on to the end; there is one within a word or two.
const CONTEXT: usize = 256;

/// One executable transliteration step.
#[derive(Clone)]
pub enum Step {
    Group(Rc<Group>),
    Normalize(Form),
    Case(Case),
    Remove,
    Null,
    Hex(HexStyle),
    HexAny(HexAnyStyle),
    Name,
    NameAny,
    AnyScript(Rc<AnyScript>),
    /// A step on the runs of characters in a set.
    Filtered(Rc<(Points, Step)>),
    /// Steps run in order.
    Chain(Rc<[Step]>),
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Step")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    Title,
}

#[derive(Debug, Clone, Copy)]
pub enum HexStyle {
    /// Default / Java (`\uXXXX`, surrogate pairs for > U+FFFF).
    Java,
    /// `Hex/Unicode` (`U+XXXX`).
    Unicode,
    /// `Hex/C` (`\uXXXX` / `\UXXXXXXXX`).
    C,
    /// `Hex/XML` (`&#xXXXX;`).
    Xml,
    /// `Hex/XML10` (`&#DDDD;`).
    Xml10,
    /// `Hex/Perl` (`\x{XXXX}`).
    Perl,
}

#[derive(Debug, Clone, Copy)]
pub enum HexAnyStyle {
    Any,
    Unicode,
    Java,
    C,
    Xml,
    Xml10,
    Perl,
}

impl Step {
    /// The step in code that an id (in lower case) names.
    fn in_code(id: &str) -> Option<Self> {
        Some(match id {
            "any-null" => Self::Null,
            "any-remove" => Self::Remove,
            "any-nfc" => Self::Normalize(Form::Nfc),
            "any-nfkc" => Self::Normalize(Form::Nfkc),
            "any-nfd" => Self::Normalize(Form::Nfd),
            "any-nfkd" => Self::Normalize(Form::Nfkd),
            "any-lower" => Self::Case(Case::Lower),
            "any-upper" => Self::Case(Case::Upper),
            "any-title" => Self::Case(Case::Title),
            "any-name" => Self::Name,
            "name-any" => Self::NameAny,
            "any-hex" | "any-hex/java" => Self::Hex(HexStyle::Java),
            "any-hex/unicode" => Self::Hex(HexStyle::Unicode),
            "any-hex/c" => Self::Hex(HexStyle::C),
            "any-hex/xml" => Self::Hex(HexStyle::Xml),
            "any-hex/xml10" => Self::Hex(HexStyle::Xml10),
            "any-hex/perl" => Self::Hex(HexStyle::Perl),
            "hex-any" => Self::HexAny(HexAnyStyle::Any),
            "hex-any/unicode" => Self::HexAny(HexAnyStyle::Unicode),
            "hex-any/java" => Self::HexAny(HexAnyStyle::Java),
            "hex-any/c" => Self::HexAny(HexAnyStyle::C),
            "hex-any/xml" => Self::HexAny(HexAnyStyle::Xml),
            "hex-any/xml10" => Self::HexAny(HexAnyStyle::Xml10),
            "hex-any/perl" => Self::HexAny(HexAnyStyle::Perl),
            _ => return None,
        })
    }

    /// The step an id `S-T` or `S-T/V` names (`createBasicInstance()`). A
    /// filter before it takes the place of the one a rule set brings along.
    fn named(id: &str, filtered: bool) -> Option<Self> {
        let entry = transreg::find(id)?;
        let set = match &entry {
            Entry::Code(id) => return Self::in_code(id),
            Entry::Rules(bcp) => baked(bcp)?,
            Entry::Text(rules) => kept(rules, || {
                let step = compile_rules(rules, FORWARD, true).ok()??;
                Some(RuleSet { filter: None, step })
            })?,
            Entry::AnyScript { target, script } => kept(&format!(">{target}"), || {
                let any = AnyScript {
                    target: target.clone(),
                    script: *script,
                    by_source: RefCell::new(Vec::new()),
                };
                Some(RuleSet {
                    filter: None,
                    step: Self::AnyScript(Rc::new(any)),
                })
            })?,
        };
        Some(set.step(filtered))
    }

    /// The step a rule set calls for, by ICU4X's id.
    pub fn called(id: &SimpleId<'_>) -> Option<Self> {
        let filter = Points::of(&id.filter);
        // The data has its keys in lower case, not what rules call for.
        let name = id.id.to_ascii_lowercase();
        let ours = STEPS_OF_RULES.iter().find(|s| s.0 == name);
        let step = if let Some((_, id, _)) = ours {
            Self::named(id, filter.is_some())?
        } else if let Some(step) = Self::in_code(&name) {
            step
        } else {
            baked(&name)?.step(filter.is_some())
        };
        Some(step.filtered(filter))
    }

    fn filtered(self, filter: Option<Points>) -> Self {
        match filter {
            Some(filter) => Self::Filtered(Rc::new((filter, self))),
            None => self,
        }
    }

    /// `steps` in order.
    pub fn all(mut steps: Vec<Self>) -> Self {
        match steps.len() {
            0 => Self::Null,
            1 => steps.remove(0),
            _ => Self::Chain(steps.into()),
        }
    }

    /// Whether the step leaves `run`, between `before` and `after`, as it
    /// is, by a look at each character; it may do so all the same if not.
    /// Most steps of an id have nothing to do in most texts.
    fn leaves(&self, before: &[u16], run: &[u16], after: &[u16]) -> bool {
        let ascii = |change: fn(&u8) -> bool| {
            run.iter()
                .all(|&u| u8::try_from(u).is_ok_and(|b| b.is_ascii() && !change(&b)))
        };
        match self {
            Self::Null => true,
            Self::Group(group) => group.leaves(run),
            Self::Normalize(form) => norm::is_all_plain(*form, run),
            Self::Case(Case::Lower) => ascii(u8::is_ascii_uppercase),
            Self::Case(Case::Upper) => ascii(u8::is_ascii_lowercase),
            Self::AnyScript(any) => any.leaves(before, run, after),
            Self::Filtered(it) => run_end(&it.0, run, 0, false) == run.len(),
            Self::Chain(steps) => steps.iter().all(|s| s.leaves(before, run, after)),
            _ => run.is_empty(),
        }
    }

    /// Transliterates the run that `text` is at, and goes to its end.
    pub fn apply(&self, text: &mut Text<'_>) {
        let limit = text.limit();
        if text.at == limit {
            return;
        }
        match self {
            Self::Group(group) => return group.apply(text),
            Self::AnyScript(any) => return any.apply(text),
            Self::Filtered(it) => return apply_filtered(&it.0, &it.1, text),
            Self::Chain(steps) => return apply_chain(steps, text),
            _ => {}
        }
        let (run, out) = (&text.right[text.at..limit], &mut text.left);
        match self {
            Self::Normalize(form) => norm::normalize_into(*form, run, out),
            Self::Case(case) => map_case(*case, out, run, &text.right[limit..]),
            Self::Hex(style) => encode_hex(run, *style, out),
            Self::HexAny(style) => out.extend(decode_hex_u16(run, *style)),
            Self::Name => {
                let mut i = 0;
                while let Some((c, n)) = code_point(run, i) {
                    i += n;
                    let name = uprops::char_name(c.cast_signed(), EXTENDED_CHAR_NAME);
                    out.extend("\\N{".encode_utf16());
                    out.extend(name.unwrap_or_default().iter().map(|&b| u16::from(b)));
                    out.push(u16::from(b'}'));
                }
            }
            Self::NameAny => names_to_characters(run, out),
            Self::Remove => {}
            _ => out.extend_from_slice(run),
        }
        text.at = limit;
    }
}

/// Where the characters from `text[from]` on that are in `set`, or that
/// aren't, end.
fn run_end(set: &Points, text: &[u16], from: usize, inside: bool) -> usize {
    let mut i = from;
    while let Some((c, n)) = code_point(text, i) {
        if set.contains(c) != inside {
            break;
        }
        i += n;
    }
    i
}

/// `Transliterator::filteredTransliterate()`.
fn apply_filtered(filter: &Points, step: &Step, text: &mut Text<'_>) {
    let (after, base) = (text.after, text.base);
    loop {
        let limit = text.limit();
        text.keep_to(run_end(filter, &text.right[..limit], text.at, false));
        if text.at == limit {
            break;
        }
        let end = run_end(filter, &text.right[..limit], text.at, true);
        if matches!(step, Step::Remove) {
            text.at = end;
            continue;
        }
        text.after = text.right.len() - end;
        text.base = text.left.len();
        step.apply(text);
        text.after = after;
    }
    text.base = base;
}

/// `CompoundTransliterator::handleTransliterate()`.
fn apply_chain(steps: &[Step], text: &mut Text<'_>) {
    let base = std::mem::replace(&mut text.base, text.left.len());
    // Whether the run is before the place already, done by the last step.
    let mut done = false;
    for step in steps {
        let rest = &text.right[text.at..];
        let (before, left) = text.left.split_at(text.base);
        let (run, after) = if done {
            (left, rest)
        } else {
            rest.split_at(rest.len() - text.after)
        };
        if step.leaves(before, run, after) {
            continue;
        }
        if done {
            text.back(text.left.len() - text.base);
        }
        step.apply(text);
        done = true;
    }
    if !done {
        text.keep_to(text.limit());
    }
    text.base = base;
}

/// A rule set, with the filter it brings along: `::[...];` at its start.
#[derive(Clone)]
struct RuleSet {
    filter: Option<Rc<(Points, Step)>>,
    step: Step,
}

impl RuleSet {
    /// The step it is, where another filter takes the place of its own.
    fn step(self, filtered: bool) -> Step {
        match self.filter {
            Some(own) if !filtered => Step::Filtered(own),
            _ => self.step,
        }
    }

    /// `None` when it calls for one that doesn't exist.
    fn new(data: DataPayload<TransliteratorRulesV1>, kept: bool) -> Option<Self> {
        let (filter, step) = rbt::steps(data, kept)?;
        if let Some(filter) = filter.as_ref().filter(|_| kept) {
            keeps(filter.bytes());
        }
        Some(Self {
            filter: filter.map(|f| Rc::new((f, step.clone()))),
            step,
        })
    }
}

/// What an id came to, in the direction it was read.
#[derive(Debug)]
struct Compiled {
    /// The id as shown.
    id: Vec<u16>,
    /// The ids of a compound's parts that do something, for `toRules()`.
    parts: Option<Vec<Vec<u16>>>,
    step: Step,
}

/// What a thread keeps from one request to the next: nothing in it belongs
/// to a request, and to drop it takes nothing but memory.
struct Kept {
    /// Rule sets and [`AnyScript`]s, by a name of their own.
    sets: Vec<(Box<str>, RuleSet)>,
    /// The last ids, the last one first.
    ids: Vec<(Box<[u16]>, i32, Rc<Compiled>)>,
}

/// How much memory a thread keeps, in bytes, before it starts anew. `Any-Latin;
/// Latin-ASCII` takes 14 KB for Latin, 3 more for Greek or Cyrillic, 124 for
/// Han, and 205 for all scripts.
const MOST_KEPT: usize = 512 * 1024;
/// How many ids a thread keeps, and the length of one that it keeps.
const IDS_KEPT: usize = 16;
const ID_KEPT: usize = 256;

thread_local! {
    static KEPT: RefCell<Kept> = const {
        RefCell::new(Kept { sets: Vec::new(), ids: Vec::new() })
    };
    static KEPT_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// Counts what the thread keeps.
pub fn keeps(bytes: usize) {
    KEPT_BYTES.set(KEPT_BYTES.get() + bytes);
}

/// Starts anew when the thread keeps too much.
fn make_room() {
    if KEPT_BYTES.get() > MOST_KEPT {
        let old =
            KEPT.with_borrow_mut(|k| (std::mem::take(&mut k.sets), std::mem::take(&mut k.ids)));
        php_memlimit::persistent(|| drop(old));
        KEPT_BYTES.set(0);
    }
}

/// The rule set the thread keeps under `name`, or else the one that `make`
/// makes, which it then keeps.
fn kept(name: &str, make: impl FnOnce() -> Option<RuleSet>) -> Option<RuleSet> {
    let found = KEPT.with_borrow(|k| {
        let mut sets = k.sets.iter();
        sets.find(|s| *s.0 == *name).map(|s| s.1.clone())
    });
    if found.is_some() {
        return found;
    }
    php_memlimit::persistent(|| {
        let set = make()?;
        keeps(size_of::<(Box<str>, RuleSet)>() + 2 * name.len());
        KEPT.with_borrow_mut(|k| k.sets.push((name.into(), set.clone())));
        Some(set)
    })
}

/// One of CLDR's rule sets, by its BCP 47 id.
fn baked(bcp: &str) -> Option<RuleSet> {
    kept(bcp, || {
        let id = DataMarkerAttributes::try_from_str(bcp).ok()?;
        RuleSet::new(load(&icu_experimental::provider::Baked, id)?, true)
    })
}

fn load(
    from: &impl DataProvider<TransliteratorRulesV1>,
    id: &DataMarkerAttributes,
) -> Option<DataPayload<TransliteratorRulesV1>> {
    let id = DataIdentifierBorrowed::for_marker_attributes(id);
    let request = DataRequest {
        id,
        ..DataRequest::default()
    };
    Some(from.load(request).ok()?.payload)
}

/// `U_EXTENDED_CHAR_NAME`.
const EXTENDED_CHAR_NAME: i32 = 2;
/// Longer than any character's name.
const MAX_NAME: usize = 120;

/// `Name-Any`: each `\N{name}` as the character of that name.
fn names_to_characters(run: &[u16], out: &mut Vec<u16>) {
    let is = |i: usize, b: u8| run.get(i) == Some(&u16::from(b));
    let space = |mut i: usize| {
        while run.get(i).is_some_and(|&u| is_white_space(u)) {
            i += 1;
        }
        i
    };
    // How much of `run` is written, where the open `\N{` is, and the name
    // read since.
    let (mut done, mut open, mut name) = (0, None, Vec::new());
    let mut i = 0;
    while i < run.len() {
        let u = run[i];
        let Some(start) = open else {
            if is(i, b'\\') && is(i + 1, b'N') {
                let brace = space(i + 2);
                let from = space(brace + 1);
                if is(brace, b'{') && from < run.len() {
                    open = Some(i);
                    name.clear();
                    i = from;
                    continue;
                }
            }
            i += 1;
            continue;
        };
        if is_white_space(u) {
            if name.last().is_some_and(|&b| b != b' ') {
                name.push(b' ');
            }
        } else if u == u16::from(b'}') {
            open = None;
            let len = name.trim_ascii_end().len();
            if let Ok(c) = uprops::char_from_name(EXTENDED_CHAR_NAME, &name[..len]) {
                out.extend(&run[done..start]);
                push_code_point(out, c.cast_unsigned());
                i += 1;
                done = i;
            }
            continue;
        } else {
            match u8::try_from(u) {
                Ok(b) if b.is_ascii_alphanumeric() || b"-<>()".contains(&b) => name.push(b),
                _ => {
                    // Not a name: this character may open one.
                    open = None;
                    continue;
                }
            }
        }
        if name.len() > MAX_NAME {
            open = None;
        }
        i += 1;
    }
    out.extend(&run[done..]);
}

/// `UCHAR_CASED` and `UCHAR_CASE_IGNORABLE`.
const CASED: i32 = 49;
const CASE_IGNORABLE: i32 = 50;

/// `isFollowedByCasedLetter()`: whether a cased letter comes, after
/// nothing but characters that case ignores.
fn cased_letter_comes(chars: impl Iterator<Item = u32>) -> bool {
    for c in chars.take(CONTEXT) {
        if !uprops::has_binary_property(c, CASE_IGNORABLE) {
            return uprops::has_binary_property(c, CASED);
        }
    }
    false
}

/// The characters of a text from its start.
fn forward(text: &[u16]) -> impl Iterator<Item = u32> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (c, n) = code_point(text, at)?;
        at += n;
        Some(c)
    })
}

/// The characters of a text from its end.
fn backward(text: &[u16]) -> impl Iterator<Item = u32> + '_ {
    let mut at = text.len();
    std::iter::from_fn(move || {
        at -= last_len(&text[..at]);
        Some(code_point(text, at).filter(|_| at < text.len())?.0)
    })
    .take(text.len())
}

/// The characters whose upper case is not one character
/// (`SpecialCasing.txt`), and some more.
fn has_long_upper_case(c: char) -> bool {
    matches!(u32::from(c), 0xDF | 0x149 | 0x1F0 | 0x390 | 0x3B0 | 0x587 | 0x1E96..=0x1E9A
        | 0x1F50..=0x1FFC | 0xFB00..=0xFB17)
}

/// Appends a character in another case, by its full mapping in the root
/// locale.
fn push_case(mapper: CaseMapperBorrowed<'_>, case: Case, c: char, out: &mut Vec<u16>) {
    let one = match case {
        Case::Lower if c != '\u{130}' => mapper.simple_lowercase(c),
        Case::Upper if !has_long_upper_case(c) => mapper.simple_uppercase(c),
        _ => {
            let root = &LanguageIdentifier::UNKNOWN;
            let mut buf = [0u8; 4];
            let text: &str = c.encode_utf8(&mut buf);
            let result = match case {
                Case::Lower => mapper.lowercase_to_string(text, root),
                Case::Upper => mapper.uppercase_to_string(text, root),
                Case::Title => mapper.titlecase_segment_with_only_case_data_to_string(
                    text,
                    root,
                    icu_casemap::options::TitlecaseOptions::default(),
                ),
            };
            out.extend(result.encode_utf16());
            return;
        }
    };
    push_code_point(out, u32::from(one));
}

/// `Any-Lower`, `Any-Upper` and `Any-Title`: each character by its full
/// mapping in the root locale. Title maps a character to title case after
/// one that is neither cased nor ignored by case, else to lower case; ICU
/// takes an ignored one for cased, so `'abc` stays as it is.
fn map_case(case: Case, out: &mut Vec<u16>, run: &[u16], after: &[u16]) {
    let mapper = CaseMapper::new();
    let in_word = |c: u32| {
        uprops::has_binary_property(c, CASED) || uprops::has_binary_property(c, CASE_IGNORABLE)
    };
    let mut title = case == Case::Title && !backward(out).next().is_some_and(in_word);
    let mut i = 0;
    while let Some((c, n)) = code_point(run, i) {
        i += n;
        let this = match case {
            Case::Title if title => Case::Title,
            Case::Title => Case::Lower,
            case => case,
        };
        if case == Case::Title {
            title = !in_word(c);
        }
        match char::from_u32(c) {
            None => push_code_point(out, c),
            Some(c) if c.is_ascii() => {
                let c = if this == Case::Lower {
                    c.to_ascii_lowercase()
                } else {
                    c.to_ascii_uppercase()
                };
                push_code_point(out, u32::from(c));
            }
            Some('Σ') if this == Case::Lower => {
                // Final after a cased letter and before none.
                let last = cased_letter_comes(backward(out))
                    && !cased_letter_comes(forward(&run[i..]).chain(forward(after)));
                push_code_point(out, u32::from(if last { 'ς' } else { 'σ' }));
            }
            Some(c) => push_case(mapper, this, c, out),
        }
    }
}

/// `USCRIPT_COMMON`, `USCRIPT_INHERITED` and scripts that are known without
/// a look at the data.
const COMMON: i32 = 0;
const INHERITED: i32 = 1;
const CYRILLIC: i32 = 8;
const HAN: i32 = 17;
const LATIN: i32 = 25;
/// `U_SHORT_PROPERTY_NAME`.
const SHORT_NAME: i32 = 0;

fn script(c: u32) -> i32 {
    match c {
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2B8 => LATIN,
        0..=0x7F => COMMON,
        0x400..=0x481 => CYRILLIC,
        0x4E00..=0x9FA5 => HAN,
        _ => i32::from(uprops::script(c)),
    }
}

/// Whether a script is none.
fn no_script(s: i32) -> bool {
    s == COMMON || s == INHERITED
}

/// The first script in some characters.
fn first_script(chars: impl Iterator<Item = u32>) -> Option<i32> {
    chars.take(CONTEXT).map(script).find(|&s| !no_script(s))
}

/// `Any-Latin` and its like: the text goes script by script through the
/// transliterator from that script, if there is one.
#[derive(Debug)]
pub struct AnyScript {
    /// The target, with its variant.
    target: String,
    /// The target's script: text in it stays.
    script: i32,
    /// The transliterators asked for so far.
    by_source: RefCell<Vec<(i32, Option<Step>)>>,
}

impl AnyScript {
    fn from(&self, script: i32) -> Option<Step> {
        if script == self.script {
            return None;
        }
        if let Some((_, step)) = self.by_source.borrow().iter().find(|s| s.0 == script) {
            return step.clone();
        }
        php_memlimit::persistent(|| {
            let step = uprops::property_value_name(uprops::prop::SCRIPT, script, SHORT_NAME)
                .and_then(|name| Step::named(&format!("{name}-{}", self.target), false));
            keeps(size_of::<(i32, Option<Step>)>());
            self.by_source.borrow_mut().push((script, step.clone()));
            step
        })
    }

    fn leaves(&self, before: &[u16], run: &[u16], after: &[u16]) -> bool {
        let ours = |s: i32| no_script(s) || s == self.script;
        forward(run).all(|c| ours(script(c)))
            && first_script(backward(before)).is_none_or(ours)
            && first_script(forward(after)).is_none_or(ours)
    }

    /// `AnyTransliterator::handleTransliterate()`. A run of a script takes
    /// in the characters of no script on both sides of it, so those between
    /// two runs go through both transliterators.
    fn apply(&self, text: &mut Text<'_>) {
        let (start, after) = (text.left.len(), text.after);
        // The script of the run that reaches in from before the text.
        let mut source = first_script(backward(&text.left));
        loop {
            let limit = text.limit();
            let mut end = text.at;
            // Whether the run goes on after the text: how far doesn't matter.
            let mut beyond = false;
            while let Some((c, n)) = code_point(&text.right, end) {
                let s = script(c);
                if !no_script(s) {
                    if *source.get_or_insert(s) != s {
                        break;
                    }
                    beyond = end >= limit;
                    if beyond {
                        break;
                    }
                }
                end += n;
            }
            if let Some(step) = source.take().and_then(|s| self.from(s)) {
                text.after = text.right.len() - end.min(limit);
                step.apply(text);
                text.after = after;
                if end >= limit {
                    break;
                }
            } else {
                text.keep_to(end.min(limit));
                if beyond || end == text.right.len() {
                    break;
                }
            }
            let mut from = text.left.len();
            while from > start {
                let to = from - last_len(&text.left[..from]);
                match code_point(&text.left, to) {
                    Some((c, _)) if no_script(script(c)) => from = to,
                    _ => break,
                }
            }
            text.back(text.left.len() - from);
            if text.at == text.limit() {
                break;
            }
        }
    }
}

/// A `utrans` handle.
#[derive(Debug, Clone)]
pub struct Transliterator {
    /// The id and what it does; for rules, the id is what the caller says.
    it: Rc<Compiled>,
    dir: i32,
    rules: Option<String>,
}

/// Rewrites simple rule strings for `UTRANS_REVERSE` so `toRules()` emits
/// forward-equivalent rules (`a <> b;` -> `b > a;`, `a < b;` -> `b > a;`).
fn invert_rules_for_export(rules: &str) -> String {
    let mut out = Vec::new();
    for raw_stmt in rules.split(';') {
        let stmt = raw_stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        if let Some((lhs, rhs)) = stmt.split_once("<>") {
            out.push(format!("{} > {};", rhs.trim(), lhs.trim()));
        } else if let Some((lhs, rhs)) = stmt.split_once('<') {
            out.push(format!("{} > {};", rhs.trim(), lhs.trim()));
        } else if stmt.contains('>') {
            // Forward-only rule does not apply in reverse direction.
        } else {
            out.push(format!("{stmt};"));
        }
    }
    out.join("\n")
}

/// The steps of ours that rules may name, under an id for ICU4X.
const STEPS_OF_RULES: [(&str, &str, &[&str]); 3] = [
    ("und-t-d0-title", "any-title", &["title", "any-title"]),
    (
        "und-t-d0-hex",
        "any-hex",
        &["hex", "any-hex", "hex/java", "any-hex/java"],
    ),
    ("und-latn-t-any", "any-latin", &["latin", "any-latin"]),
];

/// `Transliterator::createInstance()`.
fn compile_id(id: &[u16], dir: i32) -> Option<Compiled> {
    let parsed = tridpars::parse_compound_id(id, dir)?;
    let compound = parsed.list.len() > 1 || parsed.canon.contains(&u16::from(b';'));
    let (mut parts, mut steps) = (Vec::new(), Vec::new());
    for single in parsed.list {
        // `(Lower)` read forward does nothing.
        if !single.basic.is_empty() {
            let filter = single.filter.as_ref().map(UnicodeSet::points);
            let step = Step::named(&single.basic, filter.is_some())?;
            steps.push(step.filtered(filter));
            parts.push(single.canon);
        }
    }
    if steps.is_empty() {
        parts.push("Any-Null".encode_utf16().collect());
    }
    let mut step = Step::all(steps);
    if compound {
        step = step.filtered(parsed.filter.as_ref().map(UnicodeSet::points));
    }
    Some(Compiled {
        id: parsed.canon,
        parts: compound.then_some(parts),
        step,
    })
}

/// [`compile_id`], for an id that may have come before.
fn compile_id_once(id: &[u16], dir: i32) -> Option<Rc<Compiled>> {
    if id.len() > ID_KEPT {
        return compile_id(id, dir).map(Rc::new);
    }
    let found = KEPT.with_borrow_mut(|k| {
        let i = k.ids.iter().position(|e| e.1 == dir && *e.0 == *id)?;
        k.ids[..=i].rotate_right(1);
        Some(Rc::clone(&k.ids[0].2))
    });
    if found.is_some() {
        return found;
    }
    make_room();
    php_memlimit::persistent(|| {
        let made = Rc::new(compile_id(id, dir)?);
        let last = KEPT.with_borrow_mut(|k| {
            let last = (k.ids.len() == IDS_KEPT).then(|| k.ids.pop());
            k.ids.insert(0, (id.into(), dir, Rc::clone(&made)));
            last
        });
        let last = last.flatten().map_or(0, |(_, _, old)| old.bytes());
        KEPT_BYTES.set((KEPT_BYTES.get() + made.bytes()).saturating_sub(last));
        Some(made)
    })
}

impl Compiled {
    /// How much memory it takes, without the rule sets.
    fn bytes(&self) -> usize {
        fn filters(step: &Step) -> usize {
            match step {
                Step::Filtered(it) => it.0.bytes() + filters(&it.1),
                Step::Chain(steps) => steps.iter().map(|s| size_of::<Step>() + filters(s)).sum(),
                _ => 0,
            }
        }
        // The id as given and as shown, and that of each part.
        size_of::<Self>() + 6 * self.id.len() + filters(&self.step)
    }
}

fn unescape_icu_escapes(s: &str) -> String {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut out = String::with_capacity(n);
    while i < n {
        if bytes[i] == b'\\' && i + 1 < n {
            if bytes[i + 1] == b'U' && i + 10 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 10]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                            i += 10;
                            continue;
                        }
                    }
                }
            } else if bytes[i + 1] == b'u' && i + 6 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 6]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                            i += 6;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn unescape_non_ascii_icu_escapes(s: &str) -> String {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut out = String::with_capacity(n);
    while i < n {
        if bytes[i] == b'\\' && i + 1 < n {
            if bytes[i + 1] == b'U' && i + 10 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 10]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if cp >= 0x80 {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                                i += 10;
                                continue;
                            }
                        }
                    }
                }
            } else if bytes[i + 1] == b'u' && i + 6 <= n {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 6]) {
                    if let Ok(cp) = u32::from_str_radix(hex, 16) {
                        if cp >= 0x80 {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                                i += 6;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_matching_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn make_parse_error(line: i32, offset: i32, pre: &str, post: &str) -> UParseError {
    let mut pe = UParseError {
        line,
        offset,
        preContext: [0; 16],
        postContext: [0; 16],
    };
    for (dst, u) in pe.preContext[..15].iter_mut().zip(pre.encode_utf16()) {
        *dst = u;
    }
    for (dst, u) in pe.postContext[..15].iter_mut().zip(post.encode_utf16()) {
        *dst = u;
    }
    pe
}

/// Formats a literal string segment as ICU's `TransliterationRule::toRule()` does:
/// wraps runs of non-alphanumeric ASCII syntax chars in single quotes.
fn format_rule_segment(raw: &str) -> String {
    let mut unescaped = String::new();
    let mut chars = raw.chars().peekable();
    let mut in_quote = false;
    while let Some(c) = chars.next() {
        if in_quote {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    unescaped.push('\'');
                } else {
                    in_quote = false;
                }
            } else {
                unescaped.push(c);
            }
        } else if c == '\'' {
            in_quote = true;
        } else if c == '\\' {
            if let Some(next) = chars.next() {
                unescaped.push(next);
            }
        } else if !c.is_whitespace() {
            unescaped.push(c);
        }
    }
    // Quote non-alphanumeric ASCII characters like `` ` `` in single quotes.
    let mut out = String::new();
    let mut quoting = false;
    for ch in unescaped.chars() {
        let needs_quote = ch.is_ascii() && !ch.is_ascii_alphanumeric();
        if needs_quote && !quoting {
            out.push('\'');
            quoting = true;
        } else if !needs_quote && quoting {
            out.push('\'');
            quoting = false;
        }
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    if quoting {
        out.push('\'');
    }
    out
}

/// Validates rule syntax for `U_MISSING_OPERATOR` (65547) and rule masking
/// (`U_RULE_MASK_ERROR`, 65557) with ICU-compatible `UParseError` context.
fn validate_rules(rules: &str, dir: i32) -> Result<(), (UErrorCode, UParseError)> {
    const U_MISSING_OPERATOR: UErrorCode = UErrorCode(65547);
    const U_RULE_MASK_ERROR: UErrorCode = UErrorCode(65557);

    // Split into statements while tracking 0-based line and column of each statement start.
    let mut stmts: Vec<(i32, i32, String)> = Vec::new();
    let mut cur = String::new();
    let mut cur_line: i32 = 0;
    let mut cur_col: i32 = 0;
    let mut have_start = false;
    let mut line: i32 = 0;
    let mut col: i32 = 0;
    let mut in_quote = false;
    let mut bracket_depth = 0usize;
    let mut escaped = false;
    let mut in_comment = false;

    let mut chars = rules.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_comment {
            if ch == '\n' {
                in_comment = false;
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
            continue;
        }
        if ch == '\n' {
            if !in_quote && !escaped {
                if !cur.trim().is_empty() && bracket_depth == 0 {
                    // Unterminated statement (Wait: conversion/variable rules can span lines if not `;`,
                    // so only accumulate; we check at EOF or `;`).
                }
            }
            cur.push(ch);
            line += 1;
            col = 0;
            escaped = false;
            continue;
        }
        if escaped {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col.saturating_sub(1);
            }
            cur.push(ch);
            escaped = false;
            col += 1;
            continue;
        }
        if !in_quote && bracket_depth == 0 && ch == '#' {
            in_comment = true;
            col += 1;
            continue;
        }
        if ch == '\'' && bracket_depth == 0 {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col;
            }
            in_quote = !in_quote;
            cur.push(ch);
            col += 1;
            continue;
        }
        if !in_quote && ch == '\\' {
            if !have_start {
                have_start = true;
                cur_line = line;
                cur_col = col;
            }
            escaped = true;
            cur.push(ch);
            col += 1;
            continue;
        }
        if !in_quote {
            if ch == '[' {
                bracket_depth += 1;
            } else if ch == ']' {
                bracket_depth = bracket_depth.saturating_sub(1);
            } else if ch == ';' && bracket_depth == 0 {
                if have_start {
                    stmts.push((cur_line, cur_col, std::mem::take(&mut cur)));
                    have_start = false;
                } else {
                    cur.clear();
                }
                col += 1;
                continue;
            }
        }
        if !have_start && !ch.is_whitespace() {
            have_start = true;
            cur_line = line;
            cur_col = col;
        }
        if have_start {
            cur.push(ch);
        }
        col += 1;
    }
    if have_start && !cur.trim().is_empty() {
        stmts.push((cur_line, cur_col, cur));
    }

    // Track (normalized_lhs_key, canonical_rule_text) within the current rule block.
    let mut block_rules: Vec<(String, String)> = Vec::new();
    for (s_line, s_col, raw_stmt) in stmts {
        let stmt = raw_stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        if stmt.starts_with("::") {
            // Compound ID directive starts a new rule block.
            block_rules.clear();
            continue;
        }
        if stmt.starts_with('[') && find_matching_bracket(stmt) == Some(stmt.len() - 1) {
            continue;
        }
        // Find top-level operator (`<>`, `>`, `<`, `=`) outside quotes, brackets, and escapes.
        let mut op_info: Option<(usize, &'static str)> = None;
        let mut in_q = false;
        let mut bdepth = 0usize;
        let mut esc = false;
        let bytes = stmt.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if esc {
                esc = false;
                i += 1;
                continue;
            }
            if b == b'\'' && bdepth == 0 {
                in_q = !in_q;
                i += 1;
                continue;
            }
            if !in_q {
                if b == b'\\' {
                    esc = true;
                    i += 1;
                    continue;
                }
                if b == b'[' {
                    bdepth += 1;
                } else if b == b']' {
                    bdepth = bdepth.saturating_sub(1);
                } else if bdepth == 0 {
                    if b == b'<' && bytes.get(i + 1) == Some(&b'>') {
                        op_info = Some((i, "<>"));
                        break;
                    } else if b == b'>' {
                        op_info = Some((i, ">"));
                        break;
                    } else if b == b'<' {
                        op_info = Some((i, "<"));
                        break;
                    } else if b == b'=' {
                        op_info = Some((i, "="));
                        break;
                    }
                }
            }
            i += 1;
        }
        let Some((op_pos, op)) = op_info else {
            return Err((
                U_MISSING_OPERATOR,
                make_parse_error(s_line, s_col, "", stmt),
            ));
        };
        if op == "=" {
            continue;
        }
        let active = (dir == 0 && (op == ">" || op == "<>"))
            || (dir == REVERSE && (op == "<" || op == "<>"));
        if !active {
            continue;
        }
        let (lhs_raw, rhs_raw) = if dir == 0 {
            (stmt[..op_pos].trim(), stmt[op_pos + op.len()..].trim())
        } else {
            (stmt[op_pos + op.len()..].trim(), stmt[..op_pos].trim())
        };
        // Split LHS into ante } key { post (respecting escapes/quotes).
        let (ante, rest) = if let Some(p) = lhs_raw.find('}') {
            (lhs_raw[..p].trim(), lhs_raw[p + 1..].trim())
        } else {
            ("", lhs_raw)
        };
        let (key, post) = if let Some(p) = rest.find('{') {
            (rest[..p].trim(), rest[p + 1..].trim())
        } else {
            (rest, "")
        };
        // Skip variable/set/regex-style rules for conservative masking detection.
        if ante.contains('[')
            || key.contains('[')
            || post.contains('[')
            || ante.contains('$')
            || key.contains('$')
            || post.contains('$')
            || key.contains('(')
        {
            continue;
        }
        let ante_fmt = format_rule_segment(ante);
        let key_fmt = format_rule_segment(key);
        let post_fmt = format_rule_segment(post);
        let rhs_fmt = format_rule_segment(rhs_raw);
        let match_key = format!("{ante_fmt}\x00{key_fmt}\x00{post_fmt}");
        let mut canonical = String::new();
        if !ante_fmt.is_empty() {
            canonical.push('{');
            canonical.push_str(&ante_fmt);
            canonical.push('}');
        }
        canonical.push_str(&key_fmt);
        if !post_fmt.is_empty() {
            canonical.push('{');
            canonical.push_str(&post_fmt);
            canonical.push('}');
        }
        canonical.push_str(" > ");
        canonical.push_str(&rhs_fmt);
        canonical.push(';');
        if let Some((_, prev_canon)) = block_rules.iter().find(|(k, _)| *k == match_key) {
            return Err((
                U_RULE_MASK_ERROR,
                make_parse_error(-1, -1, prev_canon, &canonical),
            ));
        }
        block_rules.push((match_key, canonical));
    }
    Ok(())
}

/// The step of rules, or `None` when they do nothing. `kept` says that the
/// thread keeps it.
fn compile_rules(
    rules: &str,
    dir: i32,
    kept: bool,
) -> Result<Option<Step>, (UErrorCode, UParseError)> {
    /// ICU4X's name for them.
    const ID: &str = "und-t-d0-custom";
    validate_rules(rules, dir)?;
    let refused = || (UErrorCode(65548), UParseError::default());
    let read = match tridpars::read_rules(rules, dir) {
        Some(Rules::Nothing) => return Ok(None),
        Some(Rules::Ids(id)) => {
            let made = compile_id(&id, dir)
                .ok_or_else(|| (UErrorCode::INVALID_ID, UParseError::default()))?;
            return Ok(Some(made.step));
        }
        Some(Rules::Mixed(rules, forgotten)) => Some((rules, forgotten)),
        None => None,
    };
    let compile = |rules: &str| {
        let mut collection = RuleCollection::default();
        // Ids are in `::id;` and `&id(...)`.
        if rules.contains("::") || rules.contains('&') {
            for &(alias, bcp) in RULE_SETS {
                if let Ok(loc) = bcp.parse::<Locale>() {
                    collection.register_aliases(&loc, [alias]);
                }
            }
            for (id, _, aliases) in STEPS_OF_RULES {
                if let Ok(loc) = id.parse::<Locale>() {
                    collection.register_aliases(&loc, aliases.iter().copied());
                }
            }
        }
        let id: Locale = ID.parse().ok()?;
        collection.register_source(&id, rules, [], dir == REVERSE, true);
        let id = DataMarkerAttributes::try_from_str(ID).ok()?;
        let set = RuleSet::new(load(&collection.as_provider(), id)?, kept)?;
        Some(set.step(false))
    };
    let rules = unescape_non_ascii_icu_escapes(match &read {
        Some((read, true)) => read,
        _ => rules,
    });
    compile(&rules)
        // ICU4X reads fewer ways to write a set than ICU.
        .or_else(|| {
            let read = unescape_non_ascii_icu_escapes(&read.as_ref()?.0);
            compile(&tridpars::with_explicit_sets(&read))
        })
        .map(Some)
        .ok_or_else(refused)
}

/// `Any-Hex`.
fn encode_hex(run: &[u16], style: HexStyle, out: &mut Vec<u16>) {
    let mut i = 0;
    while let Some((cp, n)) = code_point(run, i) {
        let escaped = match style {
            HexStyle::Java if n == 2 => format!("\\u{:04X}\\u{:04X}", run[i], run[i + 1]),
            HexStyle::C if cp > 0xFFFF => format!("\\U{cp:08X}"),
            HexStyle::Java | HexStyle::C => format!("\\u{cp:04X}"),
            HexStyle::Unicode => format!("U+{cp:04X}"),
            HexStyle::Xml => format!("&#x{cp:X};"),
            HexStyle::Xml10 => format!("&#{cp};"),
            HexStyle::Perl => format!("\\x{{{cp:X}}}"),
        };
        out.extend(escaped.encode_utf16());
        i += n;
    }
}

fn decode_hex_u16(input: &[u16], style: HexAnyStyle) -> Vec<u16> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    let n = input.len();
    let hex_val = |u: u16| -> Option<u32> {
        match u {
            0x30..=0x39 => Some(u32::from(u - 0x30)),
            0x41..=0x46 => Some(u32::from(u - 0x41 + 10)),
            0x61..=0x66 => Some(u32::from(u - 0x61 + 10)),
            _ => None,
        }
    };
    let push_cp = |out: &mut Vec<u16>, cp: u32| {
        if cp <= 0xFFFF {
            // Preserve unpaired surrogates (e.g. \uD800) just as ICU does!
            #[allow(clippy::cast_possible_truncation)]
            out.push(cp as u16);
        } else if let Some(ch) = char::from_u32(cp) {
            let mut buf = [0u16; 2];
            out.extend_from_slice(ch.encode_utf16(&mut buf));
        }
    };
    let allow_u_esc = matches!(style, HexAnyStyle::Any | HexAnyStyle::Java | HexAnyStyle::C);
    let allow_big_u = matches!(style, HexAnyStyle::Any | HexAnyStyle::C);
    let allow_unicode = matches!(style, HexAnyStyle::Any | HexAnyStyle::Unicode);
    let allow_xml = matches!(style, HexAnyStyle::Any | HexAnyStyle::Xml);
    let allow_xml10 = matches!(style, HexAnyStyle::Any | HexAnyStyle::Xml10);
    let allow_perl = matches!(style, HexAnyStyle::Any | HexAnyStyle::Perl);

    let mut last = 0;
    while i < n {
        // ICU goes on after the code point at the character written. When
        // that completes a pair, the unit after the escape is passed over.
        if out.len() == last + 1
            && matches!(out[..], [.., 0xD800..=0xDBFF, 0xDC00..=0xDFFF])
            && !matches!(input[i - 1], 0xDC00..=0xDFFF)
        {
            out.push(input[i]);
            i += 1;
        }
        last = out.len();
        if i == n {
            break;
        }
        // \uXXXX
        if allow_u_esc
            && i + 5 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'u')
        {
            if let (Some(a), Some(b), Some(c), Some(d)) = (
                hex_val(input[i + 2]),
                hex_val(input[i + 3]),
                hex_val(input[i + 4]),
                hex_val(input[i + 5]),
            ) {
                let cp = (a << 12) | (b << 8) | (c << 4) | d;
                push_cp(&mut out, cp);
                i += 6;
                continue;
            }
        }
        // \UXXXXXXXX
        if allow_big_u
            && i + 9 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'U')
        {
            let mut cp = 0u32;
            let mut ok = true;
            for k in 0..8 {
                if let Some(v) = hex_val(input[i + 2 + k]) {
                    cp = (cp << 4) | v;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i += 10;
                continue;
            }
        }
        // U+XXXX..XXXXXX
        if allow_unicode
            && i + 5 < n
            && input[i] == u16::from(b'U')
            && input[i + 1] == u16::from(b'+')
        {
            let mut j = i + 2;
            let mut cp = 0u32;
            while j < n && j < i + 8 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j >= i + 6 && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j;
                continue;
            }
        }
        // &#xXXXX;
        if allow_xml
            && i + 4 < n
            && input[i] == u16::from(b'&')
            && input[i + 1] == u16::from(b'#')
            && input[i + 2] == u16::from(b'x')
        {
            let mut j = i + 3;
            let mut cp = 0u32;
            while j < n && j < i + 9 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j > i + 3 && j < n && input[j] == u16::from(b';') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        // &#DDDD;
        if allow_xml10
            && i + 3 < n
            && input[i] == u16::from(b'&')
            && input[i + 1] == u16::from(b'#')
        {
            let mut j = i + 2;
            let mut cp = 0u32;
            while j < n && j < i + 9 && (0x30..=0x39).contains(&input[j]) {
                cp = cp * 10 + u32::from(input[j] - 0x30);
                j += 1;
            }
            if j > i + 2 && j < n && input[j] == u16::from(b';') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        // \x{XXXX}
        if allow_perl
            && i + 4 < n
            && input[i] == u16::from(b'\\')
            && input[i + 1] == u16::from(b'x')
            && input[i + 2] == u16::from(b'{')
        {
            let mut j = i + 3;
            let mut cp = 0u32;
            while j < n && j < i + 9 {
                if let Some(v) = hex_val(input[j]) {
                    cp = (cp << 4) | v;
                    j += 1;
                } else {
                    break;
                }
            }
            if j > i + 3 && j < n && input[j] == u16::from(b'}') && cp <= 0x10_FFFF {
                push_cp(&mut out, cp);
                i = j + 1;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

impl Transliterator {
    /// `utrans_openU(id, dir, rules)`.
    pub fn open(
        id: &[u16],
        dir: i32,
        rules: Option<&[u16]>,
    ) -> Result<Self, (UErrorCode, UParseError)> {
        if let Some(rules) = rules {
            let rules = ustr::from_u16(rules).map_err(|c| (c, UParseError::default()))?;
            let Some(step) = compile_rules(&rules, dir, false)? else {
                return Self::open(&ustr::str_u16("Any-Null"), FORWARD, None);
            };
            let it = Compiled {
                id: id.to_vec(),
                parts: None,
                step,
            };
            return Ok(Self {
                it: Rc::new(it),
                dir,
                rules: Some(rules),
            });
        }
        let it = compile_id_once(id, dir)
            .ok_or_else(|| (UErrorCode::INVALID_ID, UParseError::default()))?;
        Ok(Self {
            it,
            dir,
            rules: None,
        })
    }

    /// `utrans_openInverse()`: the id read in reverse. One made from rules
    /// has an id that names nothing, so it has no inverse.
    pub fn inverse(&self) -> Result<Self, UErrorCode> {
        Self::open(&self.it.id, REVERSE, None).map_err(|(c, _)| c)
    }

    /// `utrans_clone()`.
    pub fn try_clone(&self) -> Result<Self, UErrorCode> {
        Ok(self.clone())
    }

    /// `utrans_getUnicodeID()`.
    pub fn id(&self) -> &[u16] {
        &self.it.id
    }

    /// `utrans_toRules()`.
    pub fn to_rules(&self, escape_unprintable: bool) -> Result<Vec<u16>, UErrorCode> {
        let raw = if let Some(r) = &self.rules {
            let unesc = unescape_icu_escapes(r);
            if self.dir == REVERSE {
                invert_rules_for_export(&unesc)
            } else {
                unesc
            }
        } else {
            let one = std::slice::from_ref(&self.it.id);
            let ids = self.it.parts.as_deref().unwrap_or(one).iter();
            ids.map(|id| ustr::from_u16(id).map(|id| format!("::{id};")))
                .collect::<Result<Vec<_>, _>>()?
                .join("\n")
        };
        if !escape_unprintable {
            return Ok(raw.encode_utf16().collect());
        }
        let mut escaped = String::with_capacity(raw.len());
        for ch in raw.chars() {
            let cp = ch as u32;
            if cp < 0x20 || cp >= 0x7F {
                use std::fmt::Write;
                if cp <= 0xFFFF {
                    let _ = write!(escaped, "\\u{cp:04X}");
                } else {
                    let _ = write!(escaped, "\\U{cp:08X}");
                }
            } else {
                escaped.push(ch);
            }
        }
        Ok(escaped.encode_utf16().collect())
    }

    /// `utrans_transUChars()` over `text[start..limit]`.
    pub fn trans(&self, text: &[u16], start: i32, limit: i32) -> Result<Vec<u16>, UErrorCode> {
        let n = text.len();
        let s = usize::try_from(start).unwrap_or(0).min(n);
        let e = if limit < 0 {
            n
        } else {
            usize::try_from(limit).unwrap_or(n).min(n)
        };
        if s > e {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        let mut run = Text::new(&text[s..e]);
        self.it.step.apply(&mut run);
        if e - s == n {
            return Ok(run.left);
        }
        Ok([&text[..s], &run.left, &text[e..]].concat())
    }
}

/// The rest of the ids `listIDs()` gives, in lower case.
const OLD_ALIASES: [&str; 44] = [
    "latin-ascii",
    "any-ascii",
    "ascii-latin",
    "de-ascii",
    "katakana-latin",
    "latin-katakana",
    "hiragana-latin",
    "latin-hiragana",
    "hiragana-katakana",
    "katakana-hiragana",
    "halfwidth-fullwidth",
    "fullwidth-halfwidth",
    "any-accents",
    "accents-any",
    "any-publishing",
    "publishing-any",
    "greek-latin",
    "latin-greek",
    "cyrillic-latin",
    "latin-cyrillic",
    "hebrew-latin",
    "latin-hebrew",
    "arabic-latin",
    "latin-arabic",
    "devanagari-latin",
    "latin-devanagari",
    "bengali-latin",
    "hangul-latin",
    "latin-hangul",
    "han-latin",
    "armenian-latin",
    "georgian-latin",
    "thai-latin",
    "gujarati-latin",
    "gurmukhi-latin",
    "kannada-latin",
    "malayalam-latin",
    "oriya-latin",
    "tamil-latin",
    "telugu-latin",
    "russian-latin/bgn",
    "el-latin",
    "bg-latin",
    "uk-latin",
];

/// `utrans_openIDs()`.
pub fn ids() -> Result<Vec<Vec<u16>>, UErrorCode> {
    let mut list: Vec<&str> = vec![
        "Any-Null",
        "Any-Remove",
        "Any-NFC",
        "Any-NFD",
        "Any-NFKC",
        "Any-NFKD",
        "Any-Lower",
        "Any-Upper",
        "Any-Title",
        "Any-Hex",
        "Any-Hex/Unicode",
        "Any-Hex/Java",
        "Any-Hex/C",
        "Any-Hex/XML",
        "Any-Hex/XML10",
        "Any-Hex/Perl",
        "Any-Hex/Plain",
        "Hex-Any",
        "Hex-Any/Unicode",
        "Hex-Any/Java",
        "Hex-Any/C",
        "Hex-Any/XML",
        "Hex-Any/XML10",
        "Hex-Any/Perl",
        "Any-Latin",
        "Any-Accents",
        "Accents-Any",
        "Any-Publishing",
        "Publishing-Any",
        "Any-Name",
        "Name-Any",
        "Latin-ASCII",
        "ASCII-Latin",
        "Latin-Greek",
        "Greek-Latin",
        "Greek-Latin/UNGEGN",
        "Greek-Latin/BGN",
        "Latin-Cyrillic",
        "Cyrillic-Latin",
        "Russian-Latin/BGN",
        "Ukrainian-Latin/BGN",
        "Belarusian-Latin/BGN",
        "Bulgarian-Latin/BGN",
        "Serbian-Latin/BGN",
        "Macedonian-Latin/BGN",
        "Kazakh-Latin/BGN",
        "Kirghiz-Latin/BGN",
        "Mongolian-Latin/BGN",
        "Uzbek-Latin/BGN",
        "Latin-Arabic",
        "Arabic-Latin",
        "Arabic-Latin/BGN",
        "Persian-Latin/BGN",
        "Pashto-Latin/BGN",
        "Maldivian-Latin/BGN",
        "Latin-Hebrew",
        "Hebrew-Latin",
        "Hebrew-Latin/BGN",
        "Syriac-Latin",
        "Latin-Syriac",
        "Thaana-Latin",
        "Latin-Thaana",
        "Armenian-Latin",
        "Latin-Armenian",
        "Armenian-Latin/BGN",
        "Georgian-Latin",
        "Latin-Georgian",
        "Georgian-Latin/BGN",
        "Ethiopic-Latin/BGN",
        "Amharic-Latin/BGN",
        "Devanagari-Latin",
        "Latin-Devanagari",
        "Bengali-Latin",
        "Latin-Bengali",
        "Gurmukhi-Latin",
        "Latin-Gurmukhi",
        "Gujarati-Latin",
        "Latin-Gujarati",
        "Oriya-Latin",
        "Latin-Oriya",
        "Tamil-Latin",
        "Latin-Tamil",
        "Telugu-Latin",
        "Latin-Telugu",
        "Kannada-Latin",
        "Latin-Kannada",
        "Malayalam-Latin",
        "Latin-Malayalam",
        "Sinhala-Latin",
        "Latin-Sinhala",
        "Thai-Latin",
        "Latin-Thai",
        "Lao-Latin",
        "Latin-Lao",
        "Myanmar-Latin",
        "Latin-Myanmar",
        "Khmer-Latin",
        "Latin-Khmer",
        "Tibetan-Latin",
        "Latin-Tibetan",
        "Han-Latin",
        "Han-Latin/Names",
        "Simplified-Traditional",
        "Traditional-Simplified",
        "Hiragana-Katakana",
        "Katakana-Hiragana",
        "Hiragana-Latin",
        "Latin-Hiragana",
        "Katakana-Latin",
        "Latin-Katakana",
        "Katakana-Latin/BGN",
        "Hangul-Latin",
        "Latin-Hangul",
        "Korean-Latin/BGN",
        "Jamo-Latin",
        "Latin-Jamo",
        "Fullwidth-Halfwidth",
        "Halfwidth-Fullwidth",
        "Latin-NumericPinyin",
        "NumericPinyin-Latin",
        "Latin-Bopomofo",
        "Bopomofo-Latin",
        "CanadianAboriginal-Latin",
        "Cherokee-Latin",
        "Coptic-Latin",
        "Devanagari-Bengali",
        "Devanagari-Gujarati",
        "Devanagari-Gurmukhi",
        "Devanagari-Kannada",
        "Devanagari-Malayalam",
        "Devanagari-Oriya",
        "Devanagari-Tamil",
        "Devanagari-Telugu",
        "Bengali-Devanagari",
        "Gujarati-Devanagari",
        "Gurmukhi-Devanagari",
        "Kannada-Devanagari",
        "Malayalam-Devanagari",
        "Oriya-Devanagari",
        "Tamil-Devanagari",
        "Telugu-Devanagari",
        "Latin-ConjoiningJamo",
        "ConjoiningJamo-Latin",
        "InterIndic-Latin",
        "Latin-InterIndic",
    ];
    for alias in OLD_ALIASES {
        if !list.iter().any(|s| s.eq_ignore_ascii_case(alias)) {
            list.push(alias);
        }
    }
    Ok(list
        .into_iter()
        .map(|s| s.encode_utf16().collect())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn made(id: &str) -> Transliterator {
        Transliterator::open(&utf16(id), FORWARD, None).expect(id)
    }

    fn done(t: &Transliterator, text: &str) -> String {
        String::from_utf16_lossy(&t.trans(&utf16(text), 0, -1).expect("a text"))
    }

    /// The scripts and the case mappings known without a look at the data,
    /// or by a shorter way.
    #[test]
    fn shortcuts() {
        let (mapper, root) = (CaseMapper::new(), &LanguageIdentifier::UNKNOWN);
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            let n = u32::from(c);
            assert_eq!(script(n), i32::from(uprops::script(n)), "U+{n:04X}");
            // ICU4X knows the case of some characters that are newer than
            // our data.
            if uprops::char_type(n) == 0 {
                continue;
            }
            let one = c.to_string();
            for (case, want) in [
                (Case::Lower, mapper.lowercase_to_string(&one, root)),
                (Case::Upper, mapper.uppercase_to_string(&one, root)),
            ] {
                let mut out = Vec::new();
                push_case(mapper, case, c, &mut out);
                assert_eq!(out, utf16(&want), "{case:?} U+{n:04X}");
            }
        }
    }

    /// Every rule set of the table is there, with all that it calls for,
    /// and runs. What a thread keeps has a bound.
    #[test]
    fn all_rule_sets() {
        let text =
            "Hello, Wörld! Ψυχή Привет 東京 カガ 서울 مرحبا שלום नमस्ते ไทย x1 ab\u{301}\u{302}";
        for (id, _) in RULE_SETS {
            assert!(!done(&made(id), text).is_empty(), "{id}");
            assert!(KEPT_BYTES.get() < MOST_KEPT + 256 * 1024);
        }
        for i in 0..100 {
            made(&format!("[a{i}] Remove"));
        }
        assert_eq!(KEPT.with_borrow(|k| k.ids.len()), IDS_KEPT);
    }

    /// Rules that match nothing, or what they write, end as in C: after 16
    /// times the length of the text. Expected: `/usr/bin/php8.5`.
    #[test]
    fn rules_without_an_end() {
        for (rules, text, len, start, end) in [
            ("> b;", "a", 18, "bbbb", "bbba"),
            ("> b;", "x y", 52, "bbbb", "bx y"),
            ("a > b | a;", "xay", 51, "xbbb", "bbay"),
            ("a > | a;", "xay", 3, "xay", "xay"),
            ("[a-z]* > x;", "ab 12", 84, "xxxx", "x 12"),
            ("[a-z]* > x;", "", 0, "", ""),
            ("{} b > c;", "abab", 68, "accc", "cbab"),
            ("x > b; > c;", "xx", 2, "bb", "bb"),
        ] {
            let t = Transliterator::open(&[], FORWARD, Some(&utf16(rules))).expect(rules);
            let got = done(&t, text);
            assert_eq!(got.len(), len, "{rules} {text}");
            assert!(
                got.starts_with(start) && got.ends_with(end),
                "{rules} {got}"
            );
        }
    }
}
