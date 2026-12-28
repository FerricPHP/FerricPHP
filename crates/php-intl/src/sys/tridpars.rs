// Derived from ICU 74.2 icu4c/source/i18n/tridpars.cpp
// (TransliteratorIDParser) and common/util.cpp (ICU_Utility::parseChar,
// parseUnicodeIdentifier).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (c) 2002-2014, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (c) 2001-2011, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's parser of transliterator ids: `Any-Latin; [\u0080-\u7fff] Remove`,
//! `[:Latin:]; NFD; Lower (Upper); ([:Greek:])`. It gives the parts, each
//! with its filter, and the id as the transliterator shows it; read in
//! reverse, the parts of the inverse. What the parts do is
//! [`super::transreg`]'s and [`super::utrans`]'s matter.

use super::transreg;
use super::uset::{
    code_point, push_code_point, resembles_pattern, skip_white_space, UnicodeSet, IGNORE_SPACE,
};
use crate::uprops;

/// `UTRANS_FORWARD`.
pub const FORWARD: i32 = 0;
/// `UTRANS_REVERSE`.
pub const REVERSE: i32 = 1;

const ID_DELIM: u16 = b';' as u16;
const TARGET_SEP: u16 = b'-' as u16;
const VARIANT_SEP: u16 = b'/' as u16;
const OPEN_REV: u16 = b'(' as u16;
const CLOSE_REV: u16 = b')' as u16;

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// A filter as the id writes it, and the set it is.
#[derive(Debug, Clone)]
struct Filter {
    text: Vec<u16>,
    set: UnicodeSet,
}

/// The pieces of `[filter] source-target/variant`.
#[derive(Debug)]
struct Specs {
    source: Vec<u16>,
    target: Vec<u16>,
    variant: Vec<u16>,
    saw_source: bool,
    filter: Option<Filter>,
}

/// One part of a compound id.
#[derive(Debug, Default)]
pub struct SingleId {
    /// The part as the transliterator's id shows it.
    pub canon: Vec<u16>,
    /// `Source-Target/Variant`, or empty when the part does nothing in
    /// this direction (`(Lower)` read forward).
    pub basic: String,
    pub filter: Option<UnicodeSet>,
}

/// A whole id.
#[derive(Debug, Default)]
pub struct CompoundId {
    pub canon: Vec<u16>,
    pub list: Vec<SingleId>,
    /// The filter over all parts.
    pub filter: Option<UnicodeSet>,
}

/// `ICU_Utility::parseChar()`: takes `ch` after white space, or nothing.
pub fn parse_char(id: &[u16], pos: &mut usize, ch: u16) -> bool {
    let mut p = *pos;
    skip_white_space(id, &mut p);
    if id.get(p) == Some(&ch) {
        *pos = p + 1;
        return true;
    }
    false
}

/// `ICU_Utility::parseUnicodeIdentifier()`: the identifier at `pos`, or
/// nothing.
fn parse_identifier(id: &[u16], pos: &mut usize) -> Vec<u16> {
    let start = *pos;
    while let Some((c, n)) = code_point(id, *pos) {
        let what = if *pos == start {
            "isIDStart"
        } else {
            "isIDPart"
        };
        if !uprops::predicate(what, c).unwrap_or(false) {
            break;
        }
        *pos += n;
    }
    id[start..*pos].to_vec()
}

/// `parseFilterID()`: `[filter] A`, `A-B`, `A/V`, `A-B/V` or `A/V-B`; the
/// filter may stand between the pieces too.
fn parse_filter_id(id: &[u16], pos: &mut usize) -> Option<Specs> {
    let start = *pos;
    let (mut first, mut target, mut variant) = (Vec::new(), Vec::new(), Vec::new());
    let mut filter: Option<Filter> = None;
    let (mut delimiter, mut count) = (0u16, 0);
    loop {
        skip_white_space(id, pos);
        if *pos == id.len() {
            break;
        }
        if filter.is_none() && resembles_pattern(id, *pos) {
            let from = *pos;
            let Ok(set) = UnicodeSet::parse_at(id, pos, IGNORE_SPACE) else {
                *pos = start;
                return None;
            };
            filter = Some(Filter {
                text: id[from..*pos].to_vec(),
                set,
            });
            continue;
        }
        if delimiter == 0 {
            let c = id[*pos];
            if (c == TARGET_SEP && target.is_empty()) || (c == VARIANT_SEP && variant.is_empty()) {
                delimiter = c;
                *pos += 1;
                continue;
            }
        }
        // Only the first piece has no delimiter before it.
        if delimiter == 0 && count > 0 {
            break;
        }
        let spec = parse_identifier(id, pos);
        if spec.is_empty() {
            // A trailing delimiter is taken: `Foo-` is legal.
            break;
        }
        match delimiter {
            0 => first = spec,
            TARGET_SEP => target = spec,
            _ => variant = spec,
        }
        count += 1;
        delimiter = 0;
    }
    // The first piece is the source if a target followed.
    let mut source = Vec::new();
    if !first.is_empty() {
        if target.is_empty() {
            target = first;
        } else {
            source = first;
        }
    }
    if source.is_empty() && target.is_empty() {
        *pos = start;
        return None;
    }
    let saw_source = !source.is_empty();
    if !saw_source {
        source = utf16("Any");
    }
    Some(Specs {
        source,
        target,
        variant,
        saw_source,
        filter,
    })
}

/// `specsToID()`: the id of the pieces, or, in reverse, of source and
/// target swapped.
fn specs_to_id(specs: Option<&Specs>, dir: i32) -> SingleId {
    let Some(specs) = specs else {
        return SingleId::default();
    };
    let mut body = Vec::new();
    let mut prefix = Vec::new();
    if dir == FORWARD {
        if specs.saw_source {
            body.extend(&specs.source);
            body.push(TARGET_SEP);
        } else {
            prefix.extend(&specs.source);
            prefix.push(TARGET_SEP);
        }
        body.extend(&specs.target);
    } else {
        body.extend(&specs.target);
        body.push(TARGET_SEP);
        body.extend(&specs.source);
    }
    push_variant(&mut body, &specs.variant);
    prefix.extend(&body);
    SingleId {
        canon: with_filter(specs, &body),
        basic: String::from_utf16_lossy(&prefix),
        filter: None,
    }
}

fn push_variant(id: &mut Vec<u16>, variant: &[u16]) {
    if !variant.is_empty() {
        id.push(VARIANT_SEP);
        id.extend(variant);
    }
}

/// An id after the text of the filter of `specs`.
fn with_filter(specs: &Specs, body: &[u16]) -> Vec<u16> {
    let mut canon = specs.filter.as_ref().map_or(Vec::new(), |f| f.text.clone());
    canon.extend(body);
    canon
}

/// `specsToSpecialInverse()`: the inverse that isn't source and target
/// swapped (`Any-NFC` and `Any-NFD`, `Any-Latin` and `Any-Null`).
fn specs_to_special_inverse(specs: &Specs) -> Option<SingleId> {
    if !String::from_utf16_lossy(&specs.source).eq_ignore_ascii_case("any") {
        return None;
    }
    let inverse = transreg::special_inverse(&String::from_utf16_lossy(&specs.target))?;
    let mut target = utf16(inverse);
    push_variant(&mut target, &specs.variant);
    let mut basic = utf16("Any-");
    basic.extend(&target);
    Some(SingleId {
        canon: with_filter(specs, if specs.saw_source { &basic } else { &target }),
        basic: String::from_utf16_lossy(&basic),
        filter: None,
    })
}

/// `parseSingleID()`: `A`, `A()`, `A(B)` or `(B)`, where A is what is done
/// forward and B in reverse.
pub fn parse_single_id(id: &[u16], pos: &mut usize, dir: i32) -> Option<SingleId> {
    let start = *pos;
    let (mut a, mut b) = (None, None);
    let mut saw_paren = false;
    // First `(B)` or `()`, then `A` with or without them.
    for pass in 1..=2 {
        if pass == 2 {
            a = parse_filter_id(id, pos);
            if a.is_none() {
                *pos = start;
                return None;
            }
        }
        if parse_char(id, pos, OPEN_REV) {
            saw_paren = true;
            if !parse_char(id, pos, CLOSE_REV) {
                b = parse_filter_id(id, pos);
                if b.is_none() || !parse_char(id, pos, CLOSE_REV) {
                    *pos = start;
                    return None;
                }
            }
            break;
        }
    }
    if saw_paren {
        let (this, other) = if dir == FORWARD { (a, b) } else { (b, a) };
        let mut single = specs_to_id(this.as_ref(), FORWARD);
        single.canon.push(OPEN_REV);
        single
            .canon
            .extend(specs_to_id(other.as_ref(), FORWARD).canon);
        single.canon.push(CLOSE_REV);
        single.filter = this.and_then(|s| s.filter).map(|f| f.set);
        return Some(single);
    }
    let a = a?;
    let mut single = if dir == FORWARD {
        specs_to_id(Some(&a), FORWARD)
    } else {
        specs_to_special_inverse(&a).unwrap_or_else(|| specs_to_id(Some(&a), REVERSE))
    };
    single.filter = a.filter.map(|f| f.set);
    Some(single)
}

/// `parseGlobalFilter()`: `[filter]`, or `([filter])` when `parens`. The
/// filter goes into `canon` too: after what is there, or before it in
/// reverse, where one with parentheses loses them and one without gets
/// them.
pub fn parse_global_filter(
    id: &[u16],
    pos: &mut usize,
    dir: i32,
    parens: bool,
    canon: &mut Vec<u16>,
) -> Option<UnicodeSet> {
    let start = *pos;
    if parens && !parse_char(id, pos, OPEN_REV) {
        return None;
    }
    skip_white_space(id, pos);
    if !resembles_pattern(id, *pos) {
        // `Upper;(` is an id: the parenthesis is taken all the same.
        return None;
    }
    let from = *pos;
    let set = UnicodeSet::parse_at(id, pos, IGNORE_SPACE).ok();
    let mut pattern = id[from..*pos].to_vec();
    if set.is_none() || (parens && !parse_char(id, pos, CLOSE_REV)) {
        *pos = start;
        return None;
    }
    if parens == (dir == FORWARD) {
        pattern.insert(0, OPEN_REV);
        pattern.push(CLOSE_REV);
    }
    pattern.push(ID_DELIM);
    if dir == FORWARD {
        canon.extend(pattern);
    } else {
        canon.splice(0..0, pattern);
    }
    set
}

/// `parseCompoundID()`: a filter over all parts, the parts, and a filter
/// over all parts of the inverse. `None` when the text isn't an id.
pub fn parse_compound_id(id: &[u16], dir: i32) -> Option<CompoundId> {
    let mut out = CompoundId::default();
    let mut pos = 0;
    if let Some(filter) = parse_global_filter(id, &mut pos, dir, false, &mut out.canon) {
        if !parse_char(id, &mut pos, ID_DELIM) {
            // The filter of the first part. ICU keeps it over the whole id
            // all the same: `[a-c] Upper; [d] Remove` never removes a d.
            out.canon.clear();
            pos = 0;
        }
        if dir == FORWARD {
            out.filter = Some(filter);
        }
    }
    let mut saw_delimiter = true;
    while let Some(single) = parse_single_id(id, &mut pos, dir) {
        out.list.push(single);
        if !parse_char(id, &mut pos, ID_DELIM) {
            saw_delimiter = false;
            break;
        }
    }
    if out.list.is_empty() {
        return None;
    }
    if dir == REVERSE {
        out.list.reverse();
    }
    for (i, single) in out.list.iter().enumerate() {
        if i > 0 {
            out.canon.push(ID_DELIM);
        }
        out.canon.extend(&single.canon);
    }
    if saw_delimiter {
        if let Some(filter) = parse_global_filter(id, &mut pos, dir, true, &mut out.canon) {
            parse_char(id, &mut pos, ID_DELIM);
            if dir == REVERSE {
                out.filter = Some(filter);
            }
        }
    }
    skip_white_space(id, &mut pos);
    (pos == id.len()).then_some(out)
}

/// What rules come to.
#[derive(Debug, PartialEq, Eq)]
pub enum Rules {
    /// Nothing that does anything.
    Nothing,
    /// `::id;` statements only: one id of them all.
    Ids(Vec<u16>),
    /// Others too: the statements that count in the direction asked for,
    /// and whether one that would count for ICU4X was left out.
    Mixed(String, bool),
}

/// `TransliteratorParser::parseRules()`, as far as ids and filters go;
/// `None` when they are refused.
pub fn read_rules(rules: &str, dir: i32) -> Option<Rules> {
    let text = utf16(rules);
    let (mut pos, mut count, mut mixed) = (0, 0, false);
    let (mut ids, mut out) = (Vec::new(), Vec::new());
    let mut filter: Option<(i32, Vec<u16>)> = None;
    loop {
        skip_white_space(&text, &mut pos);
        match text.get(pos) {
            None => break,
            Some(&u) if u == u16::from(b'#') => {
                while text
                    .get(pos)
                    .is_some_and(|u| !matches!(u, 0xA | 0xD | 0x85 | 0x2028 | 0x2029))
                {
                    pos += 1;
                }
                continue;
            }
            Some(_) => {}
        }
        if parse_char(&text, &mut pos, ID_DELIM) {
            continue;
        }
        count += 1;
        if !text[pos..].starts_with(&[u16::from(b':'); 2]) {
            mixed = true;
            out.extend(&text[pos..end_of_rule(&text, pos)]);
            out.push(ID_DELIM);
            pos = end_of_rule(&text, pos) + 1;
            continue;
        }
        let start = pos + 2;
        pos = start;
        if let Some(single) = parse_single_id(&text, &mut pos, dir) {
            let end = pos;
            if parse_char(&text, &mut pos, ID_DELIM) {
                if !ids.is_empty() {
                    ids.push(ID_DELIM);
                }
                ids.extend(&text[start..end]);
                if dir == FORWARD {
                    out.extend(utf16("::"));
                    out.extend(&text[start..end]);
                    out.push(ID_DELIM);
                } else {
                    // ICU4X knows fewer inverses.
                    let set = single.filter.map(|f| f.explicit_pattern());
                    let id = Some(single.basic.as_str()).filter(|b| !b.is_empty());
                    out.extend(utf16(&format!(
                        "::Null ({} {});",
                        set.unwrap_or_default(),
                        id.unwrap_or("Null")
                    )));
                }
                continue;
            }
        }
        pos = start;
        let parens = parse_char(&text, &mut pos.clone(), OPEN_REV);
        parse_global_filter(&text, &mut pos, FORWARD, parens, &mut Vec::new())?;
        let end = pos;
        // The filter of the other direction is passed over.
        if parse_char(&text, &mut pos, ID_DELIM) && (dir == FORWARD) != parens {
            if filter.is_some() {
                return None;
            }
            filter = Some((count, text[start..end].to_vec()));
        }
    }
    // It comes first, in reverse last.
    let place = if dir == FORWARD { 1 } else { count };
    if filter.as_ref().is_some_and(|f| f.0 != place) {
        return None;
    }
    if !mixed && ids.is_empty() {
        return Some(Rules::Nothing);
    }
    // Without an id among the rules ICU forgets the filter.
    let forgotten = filter.is_some() && ids.is_empty();
    if let Some((_, filter)) = filter.filter(|_| !forgotten) {
        let sign = if mixed { utf16("::") } else { Vec::new() };
        let all = if mixed { &mut out } else { &mut ids };
        if dir == FORWARD {
            all.splice(..0, [sign, filter, vec![ID_DELIM]].concat());
        } else {
            if !mixed {
                all.push(ID_DELIM);
            }
            all.extend([sign, filter, vec![ID_DELIM]].concat());
        }
    }
    Some(if mixed {
        Rules::Mixed(String::from_utf16_lossy(&out), forgotten)
    } else {
        Rules::Ids(ids)
    })
}

/// Where the `;` of the rule at `pos` is, or the end of the text.
fn end_of_rule(text: &[u16], mut pos: usize) -> usize {
    let mut quoted = false;
    while pos < text.len() {
        if !quoted && resembles_pattern(text, pos) {
            let mut end = pos;
            if UnicodeSet::parse_at(text, &mut end, IGNORE_SPACE).is_ok() {
                pos = end;
                continue;
            }
        }
        match u8::try_from(text[pos]) {
            Ok(b'\\') => pos += 1,
            Ok(b'\'') => quoted = !quoted,
            Ok(b';') if !quoted => return pos,
            _ => {}
        }
        pos += 1;
    }
    text.len()
}

/// `rules` with each set written out as ranges, for a parser that takes
/// fewer ways to write one than ICU's. Sets with a variable stay, but not
/// the sets inside them.
pub fn with_explicit_sets(rules: &str) -> String {
    let text = utf16(rules);
    let mut out = Vec::with_capacity(text.len());
    let (mut i, mut depth, mut quoted) = (0, 0usize, false);
    while i < text.len() {
        if !quoted && resembles_pattern(&text, i) {
            let mut end = i;
            if let Ok(set) = UnicodeSet::parse_at(&text, &mut end, IGNORE_SPACE) {
                if !text[i..end].contains(&u16::from(b'$')) {
                    out.extend(set.explicit_pattern().encode_utf16());
                    i = end;
                    continue;
                }
            }
        }
        let Some((c, n)) = code_point(&text, i) else {
            break;
        };
        match u8::try_from(c) {
            Ok(b'\\') => {
                out.push(text[i]);
                i += 1;
                if let Some((c, n)) = code_point(&text, i) {
                    push_code_point(&mut out, c);
                    i += n;
                }
                continue;
            }
            Ok(b'\'') if depth == 0 => quoted = !quoted,
            Ok(b'[') if !quoted => depth += 1,
            Ok(b']') if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        push_code_point(&mut out, c);
        i += n;
    }
    String::from_utf16_lossy(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(id: &str, dir: i32) -> Option<String> {
        parse_compound_id(&utf16(id), dir).map(|c| String::from_utf16_lossy(&c.canon))
    }

    /// The ids `php8.5` shows, forward and in reverse.
    #[test]
    fn canonical_ids() {
        for (id, forward, reverse) in [
            (
                "any-latin ; latin-ascii",
                "any-latin;latin-ascii",
                "ascii-latin;Any-Null",
            ),
            ("[a] ;Upper", "[a] ;Upper", "([a] );Lower"),
            (
                "[a-c] Upper ([A-C] Lower)",
                "[a-c] Upper([A-C] Lower)",
                "[A-C] Lower([a-c] Upper)",
            ),
            (
                "[aeiou] Upper; ([AEIOU])",
                "[aeiou] Upper([AEIOU]);",
                "[AEIOU];[aeiou] Lower",
            ),
            (
                "[a];[b]Upper;([c]);",
                "[a];[b]Upper([c]);",
                "[c];([a]);[b]Lower",
            ),
            ("Any [a] - Upper", "[a] Any-Upper", "[a] Any-Lower"),
            (
                "Greek/UNGEGN-Latin",
                "Greek-Latin/UNGEGN",
                "Latin-Greek/UNGEGN",
            ),
            ("Upper ( ) ; Lower", "Upper();Lower", "Upper;(Upper)"),
            ("(Lower[a])", "([a]Lower)", "[a]Lower()"),
            ("[^\\p{L}]Remove", "[^\\p{L}]Remove", "[^\\p{L}]Null"),
            ("()", "()", "()"),
            ("Greek-", "Greek", "Null"),
        ] {
            assert_eq!(canon(id, FORWARD).as_deref(), Some(forward), "{id}");
            assert_eq!(canon(id, REVERSE).as_deref(), Some(reverse), "{id}");
        }
    }

    /// Ids `php8.5` refuses for their form.
    #[test]
    fn not_an_id() {
        for id in [
            "",
            ";",
            "Upper;;",
            "Upper;[a]",
            "[a]",
            "[a];",
            "([a]);Upper",
            "Upper ([a])",
            "Upper()Lower",
            "[a][b]Upper",
            "[a](Lower)",
            "(Lower)Upper",
            "::Upper",
            "Up-per-x",
            "Latin ASCII",
            "1Latin",
            "[z-a] Upper",
            "[a",
            "\u{a0}Upper",
            "Upper;([a]);;",
        ] {
            assert_eq!(canon(id, FORWARD), None, "{id}");
            assert_eq!(canon(id, REVERSE), None, "{id}");
        }
    }

    #[test]
    fn rules() {
        let read = |r: &str, dir| match read_rules(r, dir) {
            None => "refused".to_owned(),
            Some(Rules::Nothing) => "nothing".to_owned(),
            Some(Rules::Ids(ids)) => String::from_utf16_lossy(&ids),
            Some(Rules::Mixed(rules, _)) => format!("rules {rules}"),
        };
        for (rules, forward, reverse) in [
            (
                "# c;\n ::[;a] Upper; ::NFD ;",
                "[;a] Upper;NFD ",
                "[;a] Upper;NFD ",
            ),
            ("::[a-z]; ::Upper; ::([b]);", "[a-z];Upper", "Upper;([b]);"),
            ("", "nothing", "nothing"),
            ("::[a]; b > c;", "rules b > c;", "rules b > c;"),
            ("; ;", "nothing", "nothing"),
            ("::[a];::[b];", "refused", "nothing"),
            ("::Upper; ::[a];", "refused", "Upper"),
            ("::Upper", "refused", "refused"),
            (
                "a > ';'; ::[a-b] Any-Latin; [;] > b",
                "rules a > ';';::[a-b] Any-Latin;[;] > b;",
                "rules a > ';';::Null ([\\u{61}-\\u{62}] Any-Null);[;] > b;",
            ),
        ] {
            assert_eq!(read(rules, FORWARD), forward, "{rules}");
            assert_eq!(read(rules, REVERSE), reverse, "{rules}");
        }
        assert_eq!(
            with_explicit_sets(r"$x = [\141-c]; '[' [$x [:ASCII:]] > \[;"),
            r"$x = [\u{61}-\u{63}]; '[' [$x [\u{0}-\u{7F}]] > \[;"
        );
    }
}
