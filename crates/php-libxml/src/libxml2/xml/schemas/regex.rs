// Derived from libxml2 2.15.3 xmlregexp.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The regular expressions of the `pattern` facet (XML Schema part 2, appendix F).
//!
//! libxml2 refuses a schema with an expression it can't read. Here such an expression is no
//! [`Regex`], and the caller lets every value through. Likewise a character whose category isn't
//! known here is taken as one that fits.

use super::value::{is_name_char, is_name_start_char};
use crate::libxml2::xml::unicode_tables::{xmlIsCombining_srng, xmlIsDigit_srng};

/// Longer programs aren't run (they come from counts such as `{0,100000}`).
const MAX_OPS: usize = 100_000;

#[derive(Debug)]
pub(super) struct Regex {
    ops: Vec<Op>,
    sets: Vec<Set>,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Set(usize),
    Split(usize, usize),
    Jump(usize),
    Match,
}

/// A set of characters.
#[derive(Debug, Clone)]
enum Set {
    /// `.`
    Dot,
    Range(char, char),
    Space,
    NameStart,
    NameChar,
    /// `\p{..}`: a category such as `L` or `Lu`.
    Category(String),
    /// `\w`
    Word,
    /// One of the blocks (`\p{IsGreek}`) or an unknown category.
    Unknown,
    Not(Box<Set>),
    Any(Vec<Set>),
    Minus(Box<Set>, Box<Set>),
}

#[derive(Debug)]
enum Ast {
    Set(usize),
    Sequence(Vec<Ast>),
    Choice(Vec<Ast>),
    Repeat(Box<Ast>, u32, Option<u32>),
}

impl Set {
    /// Whether `c` is in the set; `None` where that isn't known.
    fn has(&self, c: char) -> Option<bool> {
        match self {
            Self::Dot => Some(c != '\n' && c != '\r'),
            Self::Range(from, to) => Some((*from..=*to).contains(&c)),
            Self::Space => Some(matches!(c, ' ' | '\t' | '\n' | '\r')),
            Self::NameStart => Some(is_name_start_char(c)),
            Self::NameChar => Some(is_name_char(c)),
            Self::Category(name) => in_category(name, c),
            Self::Word => {
                let mut known = true;
                for class in ["P", "Z", "C"] {
                    match in_category(class, c) {
                        Some(true) => return Some(false),
                        Some(false) => {}
                        None => known = false,
                    }
                }
                known.then_some(true)
            }
            Self::Unknown => None,
            Self::Not(set) => set.has(c).map(|has| !has),
            Self::Any(sets) => {
                let mut result = Some(false);
                for set in sets {
                    match set.has(c) {
                        Some(true) => return Some(true),
                        Some(false) => {}
                        None => result = None,
                    }
                }
                result
            }
            Self::Minus(from, set) => match (from.has(c), set.has(c)) {
                (Some(false), _) | (_, Some(true)) => Some(false),
                (Some(true), Some(false)) => Some(true),
                _ => None,
            },
        }
    }
}

/// Whether the general category of `c` is `name` (`Lu`) or begins with it (`L`).
fn in_category(name: &str, c: char) -> Option<bool> {
    let in_table = |table: &[crate::libxml2::abi::structs::xmlChSRange]| {
        u16::try_from(u32::from(c))
            .is_ok_and(|c| table.iter().any(|r| (r.low..=r.high).contains(&c)))
    };
    let actual = if c.is_ascii() {
        match c {
            'a'..='z' => "Ll",
            'A'..='Z' => "Lu",
            '0'..='9' => "Nd",
            ' ' => "Zs",
            '_' => "Pc",
            '-' => "Pd",
            '(' | '[' | '{' => "Ps",
            ')' | ']' | '}' => "Pe",
            '+' | '<' | '=' | '>' | '|' | '~' => "Sm",
            '$' => "Sc",
            '^' | '`' => "Sk",
            c if c.is_ascii_control() => "Cc",
            _ => "Po",
        }
    } else if in_table(&xmlIsCombining_srng) {
        // Mn or Mc.
        return if name == "M" {
            Some(true)
        } else {
            (!name.starts_with('M')).then_some(false)
        };
    } else if in_table(&xmlIsDigit_srng) {
        "Nd"
    } else if c.is_numeric() {
        return match name {
            "N" => Some(true),
            "Nd" | "Nl" | "No" => None,
            _ => Some(false),
        };
    } else if c.is_uppercase() && c.is_alphabetic() {
        "Lu"
    } else if c.is_lowercase() && c.is_alphabetic() {
        "Ll"
    } else if c.is_alphabetic() {
        // Lt, Lm or Lo, or a mark the table doesn't have.
        return match name {
            "L" => Some(true),
            "Lt" | "Lm" | "Lo" => None,
            _ if name.starts_with('M') => None,
            _ => Some(false),
        };
    } else {
        match c {
            '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => "Zs",
            '\u{2028}' => "Zl",
            '\u{2029}' => "Zp",
            '\u{80}'..='\u{9f}' => "Cc",
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{feff}' => "Cf",
            '\u{e000}'..='\u{f8ff}' => "Co",
            '¡' | '§' | '¶' | '·' | '¿' => "Po",
            '«' | '\u{2018}' | '\u{201c}' => "Pi",
            '»' | '\u{2019}' | '\u{201d}' => "Pf",
            '\u{2010}'..='\u{2015}' => "Pd",
            '¢'..='¥' | '\u{20a0}'..='\u{20bf}' => "Sc",
            '¬' | '±' | '×' | '÷' => "Sm",
            '¨' | '¯' | '´' | '¸' => "Sk",
            '¦' | '©' | '®' | '°' => "So",
            _ => {
                return if name.starts_with(['L', 'N']) {
                    Some(false)
                } else {
                    None
                }
            }
        }
    };
    Some(actual.starts_with(name))
}

struct Parser<'a> {
    rest: std::iter::Peekable<std::str::Chars<'a>>,
    sets: Vec<Set>,
    depth: usize,
}

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest.next_if_eq(&c).is_some()
    }

    fn choice(&mut self) -> Option<Ast> {
        self.depth += 1;
        if self.depth > 200 {
            return None;
        }
        let mut branches = vec![self.sequence()?];
        while self.eat('|') {
            branches.push(self.sequence()?);
        }
        self.depth -= 1;
        Some(if branches.len() == 1 {
            branches.pop()?
        } else {
            Ast::Choice(branches)
        })
    }

    fn sequence(&mut self) -> Option<Ast> {
        let mut pieces = Vec::new();
        while let Some(&c) = self.rest.peek() {
            if c == '|' || c == ')' {
                break;
            }
            self.rest.next();
            let atom = match c {
                '(' => {
                    let inner = self.choice()?;
                    if !self.eat(')') {
                        return None;
                    }
                    inner
                }
                '[' => {
                    let set = self.class()?;
                    self.set(set)
                }
                '\\' => {
                    let set = self.escape()?;
                    self.set(set)
                }
                '.' => self.set(Set::Dot),
                '?' | '*' | '+' | '{' | '}' | ']' => return None,
                c => self.set(Set::Range(c, c)),
            };
            pieces.push(self.quantified(atom)?);
        }
        Some(Ast::Sequence(pieces))
    }

    fn set(&mut self, set: Set) -> Ast {
        self.sets.push(set);
        Ast::Set(self.sets.len() - 1)
    }

    fn quantified(&mut self, atom: Ast) -> Option<Ast> {
        let (min, max) = match self.rest.peek() {
            Some('?') => (0, Some(1)),
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('{') => {
                self.rest.next();
                let min = self.number()?;
                let max = if self.eat(',') {
                    if self.rest.peek() == Some(&'}') {
                        None
                    } else {
                        Some(self.number()?)
                    }
                } else {
                    Some(min)
                };
                if self.rest.peek() != Some(&'}') || max.is_some_and(|max| max < min) {
                    return None;
                }
                (min, max)
            }
            _ => return Some(atom),
        };
        self.rest.next();
        Some(Ast::Repeat(Box::new(atom), min, max))
    }

    fn number(&mut self) -> Option<u32> {
        let mut digits = String::new();
        while let Some(d) = self.rest.next_if(char::is_ascii_digit) {
            digits.push(d);
        }
        digits.parse().ok()
    }

    /// What follows a backslash.
    fn escape(&mut self) -> Option<Set> {
        let not = |set| Set::Not(Box::new(set));
        Some(match self.rest.next()? {
            'n' => Set::Range('\n', '\n'),
            'r' => Set::Range('\r', '\r'),
            't' => Set::Range('\t', '\t'),
            's' => Set::Space,
            'S' => not(Set::Space),
            'i' => Set::NameStart,
            'I' => not(Set::NameStart),
            'c' => Set::NameChar,
            'C' => not(Set::NameChar),
            'd' => Set::Category("Nd".to_string()),
            'D' => not(Set::Category("Nd".to_string())),
            'w' => Set::Word,
            'W' => not(Set::Word),
            p @ ('p' | 'P') => {
                if !self.eat('{') {
                    return None;
                }
                let mut name = String::new();
                while let Some(c) = self.rest.next_if(|&c| c != '}') {
                    name.push(c);
                }
                self.rest.next()?;
                let known =
                    name.len() <= 2 && name.starts_with(['L', 'M', 'N', 'P', 'Z', 'S', 'C']);
                let set = if known {
                    Set::Category(name)
                } else {
                    Set::Unknown
                };
                if p == 'P' {
                    not(set)
                } else {
                    set
                }
            }
            c => Set::Range(c, c),
        })
    }

    /// The rest of `[...]`.
    fn class(&mut self) -> Option<Set> {
        self.depth += 1;
        if self.depth > 200 {
            return None;
        }
        let negated = self.eat('^');
        let mut sets = Vec::new();
        let mut minus = None;
        loop {
            let c = self.rest.next()?;
            let from = match c {
                ']' if !sets.is_empty() => break,
                '-' if !sets.is_empty() && self.rest.peek() == Some(&'[') => {
                    self.rest.next();
                    minus = Some(self.class()?);
                    if !self.eat(']') {
                        return None;
                    }
                    break;
                }
                '\\' => match self.escape()? {
                    Set::Range(c, _) => c,
                    set => {
                        sets.push(set);
                        continue;
                    }
                },
                '[' | ']' => return None,
                c => c,
            };
            // A range, unless the dash is the last character or begins a subtraction.
            let mut ahead = self.rest.clone();
            let to = if ahead.next() == Some('-') && !matches!(ahead.peek(), Some('[' | ']') | None)
            {
                self.rest.next();
                match self.rest.next()? {
                    '\\' => match self.escape()? {
                        Set::Range(c, _) => c,
                        _ => return None,
                    },
                    c => c,
                }
            } else {
                from
            };
            sets.push(Set::Range(from, to));
        }
        self.depth -= 1;
        let mut set = Set::Any(sets);
        if negated {
            set = Set::Not(Box::new(set));
        }
        Some(match minus {
            Some(minus) => Set::Minus(Box::new(set), Box::new(minus)),
            None => set,
        })
    }
}

impl Regex {
    pub(super) fn new(pattern: &str) -> Option<Self> {
        let mut parser = Parser {
            rest: pattern.chars().peekable(),
            sets: Vec::new(),
            depth: 0,
        };
        let ast = parser.choice()?;
        if parser.rest.next().is_some() {
            return None;
        }
        let mut regex = Self {
            ops: Vec::new(),
            sets: parser.sets,
        };
        regex.emit(&ast)?;
        regex.ops.push(Op::Match);
        Some(regex)
    }

    fn emit(&mut self, ast: &Ast) -> Option<()> {
        if self.ops.len() > MAX_OPS {
            return None;
        }
        match ast {
            Ast::Set(set) => self.ops.push(Op::Set(*set)),
            Ast::Sequence(parts) => {
                for part in parts {
                    self.emit(part)?;
                }
            }
            Ast::Choice(branches) => {
                let mut ends = Vec::new();
                for (i, branch) in branches.iter().enumerate() {
                    let split = self.ops.len();
                    if i + 1 < branches.len() {
                        self.ops.push(Op::Match);
                    }
                    self.emit(branch)?;
                    if i + 1 < branches.len() {
                        ends.push(self.ops.len());
                        self.ops.push(Op::Match);
                        self.ops[split] = Op::Split(split + 1, self.ops.len());
                    }
                }
                for end in ends {
                    self.ops[end] = Op::Jump(self.ops.len());
                }
            }
            Ast::Repeat(inner, min, max) => {
                for _ in 0..*min {
                    self.emit(inner)?;
                }
                if let Some(max) = max {
                    let mut splits = Vec::new();
                    for _ in *min..*max {
                        splits.push(self.ops.len());
                        self.ops.push(Op::Match);
                        self.emit(inner)?;
                    }
                    for split in splits {
                        self.ops[split] = Op::Split(split + 1, self.ops.len());
                    }
                } else {
                    let split = self.ops.len();
                    self.ops.push(Op::Match);
                    self.emit(inner)?;
                    self.ops.push(Op::Jump(split));
                    self.ops[split] = Op::Split(split + 1, self.ops.len());
                }
            }
        }
        Some(())
    }

    /// Whether the expression matches all of `value`.
    pub(super) fn matches(&self, value: &str) -> bool {
        let mut seen = vec![0usize; self.ops.len()];
        let (mut now, mut next, mut stack) = (Vec::new(), Vec::new(), Vec::new());
        self.follow(0, 1, &mut seen, &mut now, &mut stack);
        for (step, c) in value.chars().enumerate() {
            next.clear();
            for &at in &now {
                if let Op::Set(set) = self.ops[at] {
                    if self.sets[set].has(c) != Some(false) {
                        self.follow(at + 1, step + 2, &mut seen, &mut next, &mut stack);
                    }
                }
            }
            std::mem::swap(&mut now, &mut next);
            if now.is_empty() {
                return false;
            }
        }
        now.iter().any(|&at| matches!(self.ops[at], Op::Match))
    }

    fn follow(
        &self,
        at: usize,
        step: usize,
        seen: &mut [usize],
        out: &mut Vec<usize>,
        stack: &mut Vec<usize>,
    ) {
        stack.push(at);
        while let Some(at) = stack.pop() {
            if std::mem::replace(&mut seen[at], step) == step {
                continue;
            }
            match self.ops[at] {
                Op::Split(a, b) => stack.extend([b, a]),
                Op::Jump(to) => stack.push(to),
                Op::Set(_) | Op::Match => out.push(at),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Regex;

    /// The answers are libxml2's (`xs:pattern` through PHP 8.5).
    #[test]
    fn patterns() {
        for (pattern, yes, no) in [
            (
                r"[A-Z]{2}\d{3,5}",
                &["AB123", "XY12345"][..],
                &["AB12", "ab123", "AB123456"][..],
            ),
            (r"a|b*|(cd)+", &["", "a", "bbb", "cdcd"], &["ab", "cdc"]),
            (r"[a-z-[aeiou]]+", &["xyz"], &["xaz"]),
            (r"[^a-c.]", &["d", "-"], &["a", ".", "dd"]),
            (
                r"[\w.\-]+@x\.org",
                &["a.b-c@x.org"],
                &["a_b@x.org", "a@xyorg"],
            ),
            (r"\i\c*", &["xs:a-1"], &["1a", ""]),
            (r"\p{Lu}\p{L}*", &["Éa"], &["éa"]),
            (r"^a$", &["^a$"], &["a"]),
            (r".{0,3}", &["", "äöü"], &["abcd", "\n"]),
            (r"[+\-]?[0-9]+", &["-1", "+22"], &["--1"]),
        ] {
            let regex = Regex::new(pattern).expect(pattern);
            for value in yes {
                assert!(regex.matches(value), "{pattern} {value:?}");
            }
            for value in no {
                assert!(!regex.matches(value), "{pattern} {value:?}");
            }
        }
        for broken in ["(", "a{2,1}", "[a", "*a", "a)"] {
            assert!(Regex::new(broken).is_none(), "{broken}");
        }
    }
}
