// Derived from SQLite 3.45.1 ext/fts5/fts5_main.c and fts5_config.c, which are in the public
// domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! What a search in an FTS5 table has found, and its functions.

use super::auxiliary::{highlight, instances, snippet, Instance, Ranking, Row};
use super::expr::{Detail, Language, Search, Term};
use super::format::{get, Structure, STRUCTURE};
use super::index::{self, Config};
use super::segment::Words;
use super::walk::{self, Matches};
use super::{Memory, Result, Store, Table};
use crate::fts::search::{text_of, text_value, Call, Hits, Order, Query};
use crate::fts::Shadow;
use std::cell::RefCell;
use turso_core::Value;

/// How a table orders its rows by `rank`: a function and its arguments.
type Rank = (String, Vec<Value>);

pub(super) struct Found {
    table: Table,
    has_index: bool,
    /// None without a search.
    matches: Option<Matches>,
    /// The rows in the order of `rank`, if it was asked for.
    sorted: Option<Vec<i64>>,
    /// How many words each phrase has.
    sizes: Vec<usize>,
    /// The search, if the index doesn't have the places of the words.
    search: Option<Search>,
    ranking: Ranking,
    /// How many words each column of a row has.
    of_row: RefCell<Option<(i64, Vec<i64>)>>,
    rank: RefCell<Option<(Value, Rank)>>,
}

/// The word of `term` in the index that is best for it: its number is in front.
fn in_index(table: &Table, term: &Term) -> Term {
    let chars = term.word.iter().filter(|b| **b & 0xc0 != 0x80).count();
    let own = table.prefixes.iter().position(|length| *length == chars);
    let own = own.filter(|_| term.is_prefix);
    let mut word = vec![own.map_or(b'0', |own| b'1' + own as u8)];
    word.extend_from_slice(&term.word);
    Term {
        word,
        is_prefix: term.is_prefix && own.is_none(),
    }
}

/// `fts5SpecialMatch()`: none of them finds a row that counts.
fn special(text: &[u8]) -> Result<()> {
    let spaces = text.iter().take_while(|b| **b == b' ').count();
    let word = text[spaces..].split(|b| *b == b' ').next().unwrap_or(b"");
    if word.eq_ignore_ascii_case(b"reads") || word.eq_ignore_ascii_case(b"id") {
        return Ok(());
    }
    let word = String::from_utf8_lossy(word);
    Err(format!("unknown special query: {word}"))
}

impl Found {
    pub fn new(
        table: &Table,
        shadow: &Shadow,
        has_index: bool,
        queries: &[Query],
        order: &Order,
    ) -> Result<Self> {
        let language = Language {
            columns: &table.columns,
            tokenizer: &table.tokenizer,
            detail: table.detail,
        };
        let mut search: Option<Search> = None;
        let mut is_special = false;
        for (column, text) in queries {
            let text = text.as_deref().unwrap_or_default();
            if let Some(text) = text.strip_prefix(b"*") {
                special(text)?;
                is_special = true;
                continue;
            }
            let next = Search::read(&language, *column, text)?;
            search = Some(match search {
                None => next,
                Some(before) => before.and(next)?,
            });
        }
        let mut found = Self {
            table: table.clone(),
            has_index,
            matches: None,
            sorted: None,
            sizes: Vec::new(),
            search: None,
            ranking: Ranking::new(0, 0, &[]),
            of_row: RefCell::new(None),
            rank: RefCell::new(None),
        };
        if is_special {
            found.matches = Some(Matches::special());
        }
        let Some(search) = search.filter(|_| !is_special) else {
            return Ok(found);
        };
        let mut memory = Memory::default();
        let mut on_disk = shadow;
        let mut totals;
        let store: &mut dyn Store = if has_index {
            table.config(shadow)?;
            totals = table.totals(shadow)?;
            &mut on_disk
        } else {
            totals = vec![0; table.is_indexed.len() + 1];
            let config = Config {
                detail: table.detail,
                ..Config::default()
            };
            let empty = Structure::default();
            memory.set_block(STRUCTURE, &empty.write())?;
            let mut words = Words::new(table.detail);
            for op in shadow.content()? {
                table.add(&op, &mut words, &mut totals)?;
            }
            index::add(&mut memory, &config, words, (0, 0))?;
            &mut memory
        };
        let mut counts = Vec::new();
        let places = &mut |term: &Term| {
            let term = in_index(table, term);
            Ok((index::places(store, table.detail, &term)?, term.is_prefix))
        };
        found.matches = Some(walk::run(&search, order.descends(), places, &mut counts)?);
        found.sizes = search.phrases.iter().map(|p| p.terms.len()).collect();
        found.ranking = Ranking::new(totals[0], totals[1..].iter().sum(), &counts);
        found.search = (table.detail != Detail::Full).then_some(search);
        if let Order::Rank { rank, descends } = order {
            found.sort(shadow, rank, *descends)?;
        }
        Ok(found)
    }

    /// Puts the rows in the order of `rank`. (`fts5CursorFirstSorted()`)
    fn sort(&mut self, shadow: &Shadow, rank: &Value, descends: bool) -> Result<()> {
        let args = std::slice::from_ref(rank);
        let mut rows = Vec::new();
        for &rowid in self.rows() {
            let call = Call {
                shadow,
                function: "rank",
                rowid,
                args,
                row: &[],
                read: RefCell::new(None),
            };
            rows.push((self.call(&call)?, rowid));
        }
        rows.sort_by(|(a, _), (b, _)| {
            let order = a.cmp(b);
            if descends {
                order.reverse()
            } else {
                order
            }
        });
        self.sorted = Some(rows.into_iter().map(|(_, rowid)| rowid).collect());
        Ok(())
    }

    fn instances(&self, call: &Call<'_>) -> Vec<Instance> {
        let matches = self.matches.iter();
        let phrases: Vec<_> = matches.flat_map(|m| m.phrases_in(call.rowid)).collect();
        let Some(search) = &self.search else {
            return instances(&phrases);
        };
        // The places are those in the texts.
        let wanted: Vec<usize> = phrases.iter().map(|(number, _)| *number).collect();
        let wanted = match self.sorted {
            Some(_) => search.phrases_of_text(&|wanted| self.places(search, call, wanted)),
            None => wanted,
        };
        let places = self.places(search, call, &wanted);
        let phrases: Vec<(usize, &[i64])> = wanted
            .iter()
            .zip(&places)
            .map(|(number, places)| (*number, &places[..]))
            .collect();
        instances(&phrases)
    }

    /// Where phrases of one word are in the texts of a row. (`sqlite3Fts5ExprPopulatePoslists()`)
    fn places(&self, search: &Search, call: &Call<'_>, phrases: &[usize]) -> Vec<Vec<i64>> {
        let mut places = vec![Vec::new(); phrases.len()];
        for column in 0..self.table.columns.len() {
            let text = call.text(column).unwrap_or_default();
            let mut place = (column as i64) << 32;
            self.table.tokenizer.words(&text, &mut |word, _, _| {
                let word = &word[..word.len().min(super::LONGEST_WORD)];
                for (places, &number) in places.iter_mut().zip(phrases) {
                    if search.is_word(number, word, column) {
                        places.push(place);
                    }
                }
                place += 1;
            });
        }
        places
    }

    /// How many words each column of a row has. (`fts5ApiColumnSize()`)
    fn sizes_of(&self, call: &Call<'_>) -> Result<Vec<i64>> {
        if let Some((_, sizes)) = self
            .of_row
            .borrow()
            .as_ref()
            .filter(|(id, _)| *id == call.rowid)
        {
            return Ok(sizes.clone());
        }
        let count = self.table.columns.len();
        let mut sizes = Vec::with_capacity(count);
        if self.has_index && self.table.has_sizes {
            let sql = "SELECT sz FROM {docsize} WHERE id=?1";
            let row = call.shadow.run(sql, &[Value::from_i64(call.rowid)])?;
            let Some([Value::Blob(data)]) = row.as_deref() else {
                return super::damaged();
            };
            let mut at = 0;
            while sizes.len() < count && at < data.len() {
                sizes.push(get(data, &mut at)? as i64);
            }
            sizes.resize(count, 0);
        } else if self.table.is_contentless {
            sizes.extend(self.table.is_indexed.iter().map(|is| -i64::from(*is)));
        } else {
            for (column, is_indexed) in self.table.is_indexed.iter().enumerate() {
                let mut size = 0;
                if let Some(text) = call.text(column).filter(|_| *is_indexed) {
                    self.table.tokenizer.words(&text, &mut |_, _, _| size += 1);
                }
                sizes.push(size);
            }
        }
        self.of_row.replace(Some((call.rowid, sizes.clone())));
        Ok(sizes)
    }

    /// The function that `rank` stands for: what the search says, or the table, or `bm25()`.
    /// (`fts5CursorParseRank()`)
    fn rank(&self, call: &Call<'_>) -> Result<Rank> {
        let given = call.args.first().unwrap_or(&Value::Null);
        if let Some((_, rank)) = self.rank.borrow().as_ref().filter(|(of, _)| of == given) {
            return Ok(rank.clone());
        }
        let mut text = text_of(given);
        if text.is_none() && self.has_index {
            let sql = "SELECT v FROM {config} WHERE k='rank'";
            let row = call.shadow.run(sql, &[])?;
            text = row.and_then(|row| text_of(row.first()?));
        }
        let rank = match text {
            None => ("bm25".to_string(), Vec::new()),
            Some(text) => {
                let text = String::from_utf8_lossy(&text).into_owned();
                let Some((name, args)) = read_rank(&text) else {
                    return Err(format!("parse error in rank function: {text}"));
                };
                let args = if args.is_empty() {
                    Vec::new()
                } else {
                    call.shadow.values(args)?
                };
                (name.to_string(), args)
            }
        };
        self.rank.replace(Some((given.clone(), rank.clone())));
        Ok(rank)
    }

    fn function(&self, call: &Call<'_>, name: &str, args: &[Value]) -> Result<Value> {
        let instances = self.instances(call);
        let row = Row {
            instances: &instances,
            sizes: &self.sizes,
            tokenizer: &self.table.tokenizer,
            columns: self.table.columns.len(),
            text: &|column| call.text(column),
            size: &|column| Ok(self.sizes_of(call)?[column]),
        };
        let text = |at: usize| text_of(&args[at]).unwrap_or_default();
        let number = |at: usize| i64::from(int_of(&args[at]));
        let wrong = |name: &str| Err(format!("wrong number of arguments to function {name}()"));
        if name.eq_ignore_ascii_case("bm25") {
            let weights: Vec<f64> = args.iter().map(real_of).collect();
            let size = self.sizes_of(call)?.iter().sum();
            return Ok(Value::from_f64(
                self.ranking.bm25(&instances, &weights, size),
            ));
        }
        if name.eq_ignore_ascii_case("highlight") {
            if args.len() != 3 {
                return wrong("highlight");
            }
            return Ok(text_value(highlight(&row, number(0), &text(1), &text(2))));
        }
        if name.eq_ignore_ascii_case("snippet") {
            if args.len() != 5 {
                return wrong("snippet");
            }
            let marks = [text(1), text(2), text(3)];
            let marks = [&marks[0][..], &marks[1][..], &marks[2][..]];
            return Ok(text_value(snippet(&row, number(0), marks, number(4))?));
        }
        Err(format!("no such function: {name}"))
    }
}

/// `sqlite3_value_int()`
fn int_of(value: &Value) -> i32 {
    crate::fts::search::integer_of(value) as i32
}

/// `sqlite3_value_double()`
fn real_of(value: &Value) -> f64 {
    crate::fts::search::real_of(value)
}

/// The name of a function and its arguments in `name(arguments)`.
/// (`sqlite3Fts5ConfigParseRank()`)
fn read_rank(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches(' ');
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() || c == '\x1a';
    let end = text.find(|c| !is_word(c)).unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    let args = rest.trim_start_matches(' ').strip_prefix('(')?;
    if name.is_empty() {
        return None;
    }
    let args = args.trim_start_matches(' ');
    if args.starts_with(')') {
        return Some((name, ""));
    }
    // (Literals with commas between them, up to the parenthesis.)
    let mut is_quoted = false;
    let end = args.find(|c| {
        is_quoted ^= c == '\'';
        c == ')' && !is_quoted
    })?;
    Some((name, &args[..end]))
}

impl Hits for Found {
    fn rows(&self) -> &[i64] {
        match (&self.sorted, &self.matches) {
            (Some(sorted), _) => sorted,
            (None, Some(found)) => &found.rows,
            _ => &[],
        }
    }

    fn call(&self, call: &Call<'_>) -> Result<Value> {
        if call.function != "rank" {
            return self.function(call, call.function, call.args);
        }
        if self.matches.is_none() {
            return Ok(Value::Null);
        }
        let (name, args) = self.rank(call)?;
        self.function(call, &name, &args)
    }
}
