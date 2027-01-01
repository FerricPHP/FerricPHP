// Derived from SQLite 3.45.1 ext/fts5/fts5_tokenize.c, ext/fts5/fts5_unicode2.c,
// ext/fts3/fts3_unicode.c, ext/fts3/fts3_unicode2.c, ext/fts3/fts3_tokenizer1.c and
// ext/fts3/fts3_porter.c, which are in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! How a full-text table finds the words in a text. An index that `SQLite` reads needs exactly its
//! words.

use super::unicode::{
    Condition, BLOCKS, CATEGORIES, DIACRITICS, FOLDS, LETTERS, NO_LETTERS, NO_LETTERS_ASCII,
    OFFSETS, RANGES, STEP_1B2, STEP_2, STEP_3, STEP_4,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tokenizer {
    /// FTS5's `unicode61`.
    Unicode {
        ascii: [bool; 128],
        categories: [bool; 32],
        /// Characters that are the opposite of what their category is.
        exceptions: Vec<u32>,
        diacritics: u8,
    },
    /// FTS3's `unicode61`.
    OldUnicode {
        exceptions: Vec<u32>,
        diacritics: u8,
    },
    /// FTS5's `ascii` and FTS3's `simple`.
    Ascii([bool; 128]),
    /// FTS3's `porter`.
    OldPorter,
    Trigram {
        folds: bool,
        diacritics: u8,
    },
    /// FTS5's `porter`, which goes on with the words of another one.
    Porter(Box<Tokenizer>),
}

/// The next character of `text`, as `READ_UTF8()` reads it.
fn read(text: &[u8], at: &mut usize) -> u32 {
    let first = u32::from(text[*at]);
    *at += 1;
    if first < 0xc0 {
        return first;
    }
    let mut code = match first {
        0xc0..=0xdf => first & 0x1f,
        0xe0..=0xef => first & 0x0f,
        0xf0..=0xf7 => first & 0x07,
        0xf8..=0xfb => first & 0x03,
        0xfc..=0xfd => first & 0x01,
        _ => 0,
    };
    while let Some(next) = text.get(*at).filter(|b| **b & 0xc0 == 0x80) {
        code = (code << 6).wrapping_add(u32::from(next & 0x3f));
        *at += 1;
    }
    if code < 0x80 || code & 0xffff_f800 == 0xd800 || code & 0xffff_fffe == 0xfffe {
        return 0xfffd;
    }
    code
}

/// `WRITE_UTF8()`
fn write(to: &mut Vec<u8>, code: u32) {
    let last = |shift: u32| 0x80 + (code >> shift & 0x3f) as u8;
    match code {
        ..0x80 => to.push(code as u8),
        0x80..0x800 => to.extend([0xc0 + (code >> 6 & 0x1f) as u8, last(0)]),
        0x800..0x1_0000 => to.extend([0xe0 + (code >> 12 & 0x0f) as u8, last(6), last(0)]),
        _ => to.extend([0xf0 + (code >> 18 & 0x07) as u8, last(12), last(6), last(0)]),
    }
}

/// `sqlite3Fts5UnicodeIsdiacritic()`
fn is_diacritic(code: u32) -> bool {
    match code {
        768..800 => 0x0802_9fdf_u32 >> (code - 768) & 1 != 0,
        800..818 => 0x0003_61f8_u32 >> (code - 800) & 1 != 0,
        _ => false,
    }
}

/// `sqlite3Fts5UnicodeCategory()`
fn category(code: u32) -> usize {
    if code >= 1 << 20 {
        return 0;
    }
    let plane = (code >> 16) as usize;
    let all = usize::from(BLOCKS[plane])..usize::from(BLOCKS[plane + 1]);
    let key = code as u16;
    let n = RANGES[all.clone()].partition_point(|first| *first <= key);
    let Some(at) = n.checked_sub(1).map(|n| all.start + n) else {
        return 0;
    };
    let after = key - RANGES[at];
    if after >= CATEGORIES[at] >> 5 {
        return 0;
    }
    match CATEGORIES[at] & 0x1f {
        30 if after & 1 != 0 => 5,
        30 => 9,
        category => usize::from(category),
    }
}

/// `sqlite3FtsUnicodeIsalnum()`
fn is_letter_or_digit(code: u32) -> bool {
    if code < 128 {
        return NO_LETTERS_ASCII[(code >> 5) as usize] >> (code & 31) & 1 == 0;
    }
    if code >= 1 << 22 {
        return true;
    }
    let key = code << 10 | 0x3ff;
    let n = NO_LETTERS.partition_point(|entry| *entry <= key);
    n == 0 || code >= (NO_LETTERS[n - 1] >> 10) + (NO_LETTERS[n - 1] & 0x3ff)
}

/// `sqlite3Fts5UnicodeFold()`
fn fold(code: u32, diacritics: u8) -> u32 {
    if code < 128 {
        return u32::from((code as u8).to_ascii_lowercase());
    }
    if code >= 0x1_0000 {
        return if (66560..66600).contains(&code) {
            code + 40
        } else {
            code
        };
    }
    let mut folded = code;
    let n = FOLDS.partition_point(|(first, ..)| u32::from(*first) <= code);
    if let Some((first, flags, count)) = n.checked_sub(1).map(|n| FOLDS[n]) {
        let first = u32::from(first);
        if code < first + u32::from(count) && u32::from(flags) & 1 & (first ^ code) == 0 {
            folded = (code + u32::from(OFFSETS[usize::from(flags >> 1)])) & 0xffff;
        }
    }
    if diacritics == 0 {
        return folded;
    }
    // (fts5_remove_diacritic())
    let key = folded << 3 | 7;
    let n = DIACRITICS.partition_point(|entry| u32::from(*entry) <= key);
    let at = n.saturating_sub(1);
    let entry = u32::from(DIACRITICS[at]);
    if (diacritics == 1 && LETTERS[at] & 0x80 != 0) || folded > (entry >> 3) + (entry & 7) {
        return folded;
    }
    u32::from(LETTERS[at] & 0x7f)
}

/// `sqlite3Fts5UnicodeCatParse()`
fn add_categories(names: &str, to: &mut [bool; 32]) -> Option<()> {
    const ALL: [(u8, &[u8], &[usize]); 7] = [
        (b'C', b"cfnso", &[1, 2, 3, 4, 31]),
        (b'L', b"lmotuC", &[5, 6, 7, 8, 9, 30]),
        (b'M', b"cen", &[10, 11, 12]),
        (b'N', b"dlo", &[13, 14, 15]),
        (b'P', b"cdefios", &[16, 17, 18, 19, 20, 21, 22]),
        (b'S', b"ckmo", &[23, 24, 25, 26]),
        (b'Z', b"lps", &[27, 28, 29]),
    ];
    for name in names.split([' ', '\t']).filter(|name| !name.is_empty()) {
        to[0] = true;
        let name = name.as_bytes();
        let Some((_, seconds, numbers)) = ALL.iter().find(|(first, ..)| *first == name[0]) else {
            continue;
        };
        let second = name.get(1).copied().unwrap_or(0);
        if second == b'*' {
            numbers.iter().for_each(|n| to[*n] = true);
        } else {
            let at = seconds.iter().position(|s| *s == second)?;
            to[numbers[at]] = true;
        }
    }
    Some(())
}

fn add_exceptions(chars: &str, to: &mut Vec<u32>, is_exception: impl Fn(u32) -> bool) {
    for code in chars.chars().map(u32::from) {
        if is_exception(code) && !is_diacritic(code) {
            to.push(code);
        }
    }
    to.sort_unstable();
}

fn has(exceptions: &[u32], code: u32) -> bool {
    !exceptions.is_empty() && exceptions.binary_search(&code).is_ok()
}

impl Tokenizer {
    /// The one that `tokenize=` names in a table of FTS5: its name and its options. None if it is
    /// none of `SQLite`'s own, or has options that it doesn't know.
    pub fn of_fts5(args: &[String]) -> Option<Self> {
        let (name, options) = match args.split_first() {
            Some((name, options)) => (name.as_str(), options),
            None => ("unicode61", args),
        };
        if name.eq_ignore_ascii_case("porter") {
            return Some(Self::Porter(Box::new(Self::of_fts5(options)?)));
        }
        if options.len() % 2 != 0 {
            return None;
        }
        let options = || {
            options
                .chunks_exact(2)
                .map(|o| (o[0].to_ascii_lowercase(), &o[1]))
        };
        let level = |value: &str| match value {
            "0" => Some(0),
            "1" => Some(1),
            "2" => Some(2),
            _ => None,
        };
        match name.to_ascii_lowercase().as_str() {
            "unicode61" => {
                let named = options().filter(|(name, _)| name == "categories");
                let names = named.last().map_or("L* N* Co", |(_, value)| value.as_str());
                let mut categories = [false; 32];
                add_categories(names, &mut categories)?;
                let mut ascii = [false; 128];
                for (code, is_word) in ascii.iter_mut().enumerate().skip(1) {
                    *is_word = categories[category(code as u32)];
                }
                let (mut exceptions, mut diacritics) = (Vec::new(), 1);
                for (name, value) in options() {
                    match name.as_str() {
                        "remove_diacritics" => diacritics = level(value)?,
                        "tokenchars" | "separators" => {
                            let is_word = name == "tokenchars";
                            for c in value.bytes().filter(u8::is_ascii) {
                                ascii[usize::from(c)] = is_word;
                            }
                            add_exceptions(value, &mut exceptions, |code| {
                                code >= 128 && categories[category(code)] != is_word
                            });
                        }
                        "categories" => {}
                        _ => return None,
                    }
                }
                Some(Self::Unicode {
                    ascii,
                    categories,
                    exceptions,
                    diacritics,
                })
            }
            "ascii" => {
                let mut ascii = letters_and_digits();
                for (name, value) in options() {
                    let is_word = match name.as_str() {
                        "tokenchars" => true,
                        "separators" => false,
                        _ => return None,
                    };
                    for c in value.bytes().filter(u8::is_ascii) {
                        ascii[usize::from(c)] = is_word;
                    }
                }
                Some(Self::Ascii(ascii))
            }
            "trigram" => {
                let (mut folds, mut diacritics) = (true, 0);
                for (name, value) in options() {
                    match name.as_str() {
                        "case_sensitive" => folds = level(value).filter(|n| *n < 2)? == 0,
                        "remove_diacritics" => diacritics = level(value)?.min(1) * 2,
                        _ => return None,
                    }
                }
                (folds || diacritics == 0).then_some(Self::Trigram { folds, diacritics })
            }
            _ => None,
        }
    }

    /// The one that `tokenize=` names in a table of FTS3 or FTS4.
    pub fn of_fts3(args: &[String]) -> Option<Self> {
        let (name, options) = match args.split_first() {
            Some((name, options)) => (name.as_str(), options),
            None => ("simple", args),
        };
        match name {
            "simple" => {
                let mut ascii = letters_and_digits();
                // (`SQLite` looks at the second option, and takes no notice of the first.)
                if let Some(separators) = options.get(1) {
                    if !separators.is_ascii() {
                        return None;
                    }
                    ascii = [true; 128];
                    for c in separators.bytes() {
                        ascii[usize::from(c)] = false;
                    }
                }
                Some(Self::Ascii(ascii))
            }
            "porter" => Some(Self::OldPorter),
            "unicode61" => {
                let (mut exceptions, mut diacritics) = (Vec::new(), 1);
                for option in options {
                    match option.split_once('=')? {
                        ("remove_diacritics", "0") => diacritics = 0,
                        ("remove_diacritics", "1") => diacritics = 1,
                        ("remove_diacritics", "2") => diacritics = 2,
                        ("tokenchars", chars) => {
                            add_exceptions(chars, &mut exceptions, |c| !is_letter_or_digit(c));
                        }
                        ("separators", chars) => {
                            add_exceptions(chars, &mut exceptions, is_letter_or_digit);
                        }
                        _ => return None,
                    }
                }
                Some(Self::OldUnicode {
                    exceptions,
                    diacritics,
                })
            }
            _ => None,
        }
    }

    /// Calls `each` with the words of `text`, and where each begins and ends.
    pub fn words(&self, text: &[u8], each: &mut dyn FnMut(&[u8], usize, usize)) {
        match self {
            Self::Unicode {
                ascii,
                categories,
                exceptions,
                diacritics,
            } => {
                let is_word = |code: u32| match ascii.get(code as usize) {
                    Some(is_word) => *is_word,
                    None => categories[category(code)] != has(exceptions, code),
                };
                unicode_words(text, is_word, *diacritics, each);
            }
            Self::OldUnicode {
                exceptions,
                diacritics,
            } => {
                let is_word = |code| is_letter_or_digit(code) != has(exceptions, code);
                unicode_words(text, is_word, *diacritics, each);
            }
            Self::Ascii(ascii) => {
                let is_word = |byte: u8| ascii.get(usize::from(byte)).is_none_or(|is| *is);
                byte_words(text, is_word, |word, start, end| {
                    each(&word.to_ascii_lowercase(), start, end);
                });
            }
            Self::OldPorter => {
                let is_word =
                    |byte: u8| !byte.is_ascii() || byte.is_ascii_alphanumeric() || byte == b'_';
                byte_words(text, is_word, |word, start, end| {
                    each(&old_stem(word), start, end);
                });
            }
            Self::Trigram { folds, diacritics } => trigrams(text, *folds, *diacritics, each),
            Self::Porter(of) => of.words(text, &mut |word, start, end| {
                let mut word = word.to_vec();
                if (3..=64).contains(&word.len()) {
                    stem(&mut word, false);
                }
                each(&word, start, end);
            }),
        }
    }
}

fn letters_and_digits() -> [bool; 128] {
    std::array::from_fn(|c| (c as u8).is_ascii_alphanumeric())
}

fn byte_words(
    text: &[u8],
    is_word: impl Fn(u8) -> bool,
    mut each: impl FnMut(&[u8], usize, usize),
) {
    let mut at = 0;
    while let Some(start) = text[at..].iter().position(|b| is_word(*b)) {
        let start = at + start;
        let end = text[start..].iter().position(|b| !is_word(*b));
        let end = end.map_or(text.len(), |n| start + n);
        each(&text[start..end], start, end);
        at = end;
    }
}

/// `fts5UnicodeTokenize()` and `unicodeNext()`
fn unicode_words(
    text: &[u8],
    is_word: impl Fn(u32) -> bool,
    diacritics: u8,
    each: &mut dyn FnMut(&[u8], usize, usize),
) {
    let mut word = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let start = at;
        let mut code = read(text, &mut at);
        if !is_word(code) {
            continue;
        }
        word.clear();
        let mut end;
        loop {
            let folded = fold(code, diacritics);
            if folded != 0 {
                write(&mut word, folded);
            }
            end = at;
            if at >= text.len() {
                break;
            }
            code = read(text, &mut at);
            if !is_word(code) && !is_diacritic(code) {
                break;
            }
        }
        each(&word, start, end);
    }
}

/// `fts5TriTokenize()`
fn trigrams(text: &[u8], folds: bool, diacritics: u8, each: &mut dyn FnMut(&[u8], usize, usize)) {
    let mut at = 0;
    // The next character that isn't nothing when it is folded, and where it begins.
    let mut next = || loop {
        let start = at;
        if at >= text.len() {
            return (start, 0);
        }
        let code = read(text, &mut at);
        if code == 0 {
            return (start, 0);
        }
        let code = if folds { fold(code, diacritics) } else { code };
        if code != 0 {
            return (start, code);
        }
    };
    let mut three = [next(), (0, 0), (0, 0)];
    for i in 1..3 {
        if three[i - 1].1 == 0 {
            return;
        }
        three[i] = next();
    }
    while three[2].1 != 0 {
        let after = next();
        let mut word = Vec::with_capacity(12);
        three.iter().for_each(|(_, code)| write(&mut word, *code));
        each(&word, three[0].0, after.0);
        three = [three[1], three[2], after];
    }
}

/// Whether each letter is a consonant: a `y` is one unless it comes after one.
fn consonants(word: &[u8]) -> Vec<bool> {
    let mut before = false;
    let is = word.iter().map(|c| {
        before = match c {
            b'a' | b'e' | b'i' | b'o' | b'u' => false,
            b'y' => !before,
            _ => true,
        };
        before
    });
    is.collect()
}

/// How often a vowel is followed by a consonant, the `m` of the stemmer.
fn measure(word: &[u8]) -> usize {
    let is = consonants(word);
    is.windows(2).filter(|w| !w[0] && w[1]).count()
}

fn has_vowel(word: &[u8]) -> bool {
    consonants(word).contains(&false)
}

/// Whether it ends with a consonant, a vowel and a consonant that isn't w, x or y.
fn ends_short(word: &[u8]) -> bool {
    consonants(word).ends_with(&[true, false, true])
        && !matches!(word.last(), Some(b'w' | b'x' | b'y'))
}

/// Replaces the first ending of `rules` that the word has, if its condition is met.
fn replace(word: &mut Vec<u8>, rules: &[(&str, &str, Condition)]) -> bool {
    let found = rules
        .iter()
        .find(|(end, ..)| word.len() > end.len() && word.ends_with(end.as_bytes()));
    let Some((end, by, condition)) = found else {
        return false;
    };
    let rest = word.len() - end.len();
    let stem = &word[..rest];
    let is_met = match condition {
        Condition::None => true,
        Condition::More0 => measure(stem) > 0,
        Condition::More1 => measure(stem) > 1,
        Condition::More1AfterSOrT => matches!(stem.last(), Some(b's' | b't')) && measure(stem) > 1,
    };
    if is_met {
        word.truncate(rest);
        word.extend_from_slice(by.as_bytes());
    }
    is_met
}

/// The Porter stemmer, for a word of 3 letters or more: FTS5's or FTS3's, which differ in a few
/// short words.
fn stem(word: &mut Vec<u8>, is_old: bool) {
    let shortest = usize::from(!is_old);
    // Step 1a
    if word.ends_with(b"s") && !word.ends_with(b"ss") {
        let has = |end: &[u8]| word.len() >= end.len() + shortest && word.ends_with(end);
        let less = if has(b"sses") || has(b"ies") { 2 } else { 1 };
        word.truncate(word.len() - less);
    }
    // Step 1b
    if word.len() >= 3 + shortest && word.ends_with(b"eed") {
        if measure(&word[..word.len() - 3]) > 0 {
            word.pop();
        }
    } else {
        let ends = [&b"ing"[..], b"ed"];
        let end = ends.iter().find(|end| word.ends_with(end));
        let rest = end.map(|end| word.len() - end.len());
        if let Some(rest) = rest.filter(|rest| has_vowel(&word[..*rest])) {
            word.truncate(rest);
            if !replace(word, &STEP_1B2) {
                let is = consonants(word);
                let last = word[rest - 1];
                let is_consonant = if is_old {
                    is[rest - 1]
                } else {
                    !matches!(last, b'a' | b'e' | b'i' | b'o' | b'u')
                };
                let is_double = rest > 1 && is_consonant && last == word[rest - 2];
                if is_double && !matches!(last, b'l' | b's' | b'z') {
                    word.pop();
                } else if measure(word) == 1 && ends_short(word) {
                    word.push(b'e');
                }
            }
        }
    }
    // Step 1c
    if word.ends_with(b"y") && has_vowel(&word[..word.len() - 1]) {
        word.pop();
        word.push(b'i');
    }
    replace(word, &STEP_2);
    replace(word, &STEP_3);
    replace(word, &STEP_4);
    // Step 5
    if let Some(rest) = word.strip_suffix(b"e") {
        let m = measure(rest);
        if m > 1 || (m == 1 && !ends_short(rest)) {
            word.pop();
        }
    }
    if word.ends_with(b"ll") && measure(&word[..word.len() - 1]) > 1 {
        word.pop();
    }
}

/// `porter_stemmer()`
fn old_stem(word: &[u8]) -> Vec<u8> {
    let mut lower = word.to_ascii_lowercase();
    if (3..21).contains(&word.len()) && word.iter().all(u8::is_ascii_alphabetic) {
        stem(&mut lower, true);
        return lower;
    }
    // (copy_stemmer())
    let most = if word.iter().any(u8::is_ascii_digit) {
        3
    } else {
        10
    };
    if word.len() > 2 * most {
        lower.drain(most..word.len() - most);
    }
    lower
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(of: &Tokenizer, text: &str) -> String {
        let mut all = Vec::new();
        of.words(text.as_bytes(), &mut |word, start, end| {
            all.push(format!("{}@{start}-{end}", String::from_utf8_lossy(word)));
        });
        all.join(" ")
    }

    fn args(of: &[&str]) -> Vec<String> {
        of.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn words_are_those_of_sqlite() {
        let unicode = Tokenizer::of_fts5(&[]).expect("known");
        assert_eq!(words(&unicode, "Élan, x_y!"), "elan@0-5 x@7-8 y@9-10");
        let more = args(&["unicode61", "tokenchars", "_é", "remove_diacritics", "0"]);
        let more = Tokenizer::of_fts5(&more).expect("known");
        assert_eq!(words(&more, "É x_y"), "é@0-2 x_y@3-6");
        let three = Tokenizer::of_fts5(&args(&["trigram"])).expect("known");
        assert_eq!(words(&three, "ABcd"), "abc@0-3 bcd@1-4");
        assert_eq!(words(&three, "ab"), "");
        let porter = Tokenizer::of_fts5(&args(&["porter"])).expect("known");
        assert_eq!(words(&porter, "Running"), "run@0-7");
        let old = Tokenizer::of_fts3(&args(&["porter"])).expect("known");
        assert_eq!(words(&old, "ab1234567 ponies"), "ab1567@0-9 poni@10-16");
        let simple = Tokenizer::of_fts3(&[]).expect("known");
        assert_eq!(words(&simple, "ÉlaN x_y"), "Élan@0-5 x@6-7 y@8-9");
        assert_eq!(Tokenizer::of_fts5(&args(&["icu"])), None);
    }
}
