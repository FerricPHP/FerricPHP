// Derived from SQLite 3.45.1 ext/fts3/fts3.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! What a search in an FTS3 or FTS4 table has found, and its functions.

use super::expr::{Language, Search, Token};
use super::segment::{self, get, rows_of, Root};
use super::snippet::{matchinfo, offsets, snippet, Row, Sizes};
use super::walk::Walk;
use super::{damaged, Result, Table, LEVELS};
use crate::fts::search::{integer_of, text_of, text_value, Call, Hits, Query};
use crate::fts::{FtsIndex, Shadow};
use crate::fts5::expr::{Gathered, Places};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use turso_core::Value;

/// Where the lists of the words are.
enum Source<'a> {
    /// In the database: the language, and the segments of each index that was read.
    Segments(&'a Shadow, i64, HashMap<usize, Vec<Root>>),
    /// The words of each index, each with its list.
    Words(Vec<BTreeMap<Vec<u8>, Vec<u8>>>),
}

pub(super) struct Answer {
    table: Table,
    has_index: bool,
    /// None without a search.
    walk: Option<RefCell<Walk>>,
    rows: Vec<i64>,
    /// The number of rows and of words, if they are not in the database.
    totals: Vec<u32>,
}

/// Adds the places that the bytes `list` have to `to`: those that count for `token`.
/// (`fts3ColumnFilter()`, `fts3FirstFilter()`)
fn read_places(list: &[u8], column: Option<usize>, token: &Token, to: &mut Places) -> Result<()> {
    let (mut at, mut here, mut position) = (0, 0i64, 0);
    while at < list.len() {
        let number = get(list, &mut at)?;
        if number == 1 {
            (here, position) = (get(list, &mut at)?, 0);
            continue;
        }
        position += number - 2;
        let is_in = column.is_none_or(|column| column as i64 == here);
        if is_in && (!token.is_first || position == 0) {
            to.push((here << 32) + position);
        }
    }
    Ok(())
}

/// The rows that have a token. (`fts3TermSelect()`)
fn places(
    table: &Table,
    source: &mut Source<'_>,
    token: &Token,
    column: Option<usize>,
) -> Result<Places> {
    let size = token.word.len();
    let of_size = |length: &usize| *length == size && size > 0;
    let own = table.prefixes.iter().position(of_size);
    let own = own.filter(|_| token.is_prefix);
    let what = (&token.word[..], token.is_prefix && own.is_none());
    let index = own.unwrap_or(0);
    let mut gathered = Gathered::new();
    let mut add = |age: usize, word: &[u8], list: &[u8]| -> Result<()> {
        for (rowid, places) in rows_of(list, table.descends)? {
            gathered.add(rowid, if what.1 { word } else { &[] }, age, &places);
        }
        Ok(())
    };
    match source {
        Source::Segments(shadow, language, known) => {
            if let std::collections::hash_map::Entry::Vacant(free) = known.entry(index) {
                let first = table.level(*language, index);
                free.insert(Table::segments(shadow, first, first + LEVELS - 1)?);
            }
            let mut store = *shadow;
            for (age, root) in known[&index].iter().enumerate() {
                let each = &mut |word: &[u8], list: &[u8]| add(age, word, list);
                segment::find(&mut store, root, what, each)?;
            }
        }
        Source::Words(all) => {
            for (word, list) in all[index].range(token.word.clone()..) {
                let is_it = if what.1 {
                    word.starts_with(what.0)
                } else {
                    word == what.0
                };
                if !is_it {
                    break;
                }
                add(0, word, list)?;
            }
        }
    }
    gathered.places(|list, to| read_places(list, column, token, to))
}

impl Answer {
    pub fn new(
        table: &Table,
        shadow: &Shadow,
        has_index: bool,
        queries: &[Query],
        (descends, in_language): (bool, i64),
    ) -> Result<Self> {
        let mut answer = Self {
            table: table.clone(),
            has_index,
            walk: None,
            rows: Vec::new(),
            totals: Vec::new(),
        };
        let (column, text) = match queries {
            [(column, Some(text))] => (*column, text),
            [] | [(_, None)] => return Ok(answer),
            _ => {
                let why = "unable to use function MATCH in the requested context";
                return Err(why.to_string());
            }
        };
        let language = Language {
            columns: &table.columns,
            tokenizer: &table.tokenizer,
            is_fts4: table.is_fts4,
            column,
        };
        let search = Search::read(&language, text)?;
        let mut source = if has_index {
            Source::Segments(shadow, in_language, HashMap::new())
        } else {
            let mut words = table.no_words();
            let mut totals = vec![0u32; table.columns.len() + 2];
            for op in shadow.content()? {
                totals[0] += 1;
                let sizes = if table.language_of(&op) == in_language {
                    table.add(&op, &mut words)
                } else {
                    table.add(&op, &mut table.no_words())
                };
                totals[1..].iter_mut().zip(sizes).for_each(|(t, n)| *t += n);
            }
            answer.totals = totals;
            let words = words.into_iter();
            Source::Words(words.map(|w| w.lists(table.descends).collect()).collect())
        };
        let of_token = &mut |token: &Token, column| places(table, &mut source, token, column);
        let lists = search.places(of_token)?;
        let is_looked_up =
            |token: &Token| !token.is_prefix || table.prefixes[1..].contains(&token.word.len());
        let walk = Walk::new(search, lists, descends, table.descends, is_looked_up);
        let mut first = walk.restarted();
        while let Some(rowid) = first.advance() {
            answer.rows.push(rowid);
        }
        answer.walk = Some(RefCell::new(walk));
        Ok(answer)
    }

    fn sizes_of(&self, call: &Call<'_>) -> Result<Vec<u32>> {
        let mut sizes = Vec::with_capacity(self.table.columns.len());
        if self.has_index {
            let sql = "SELECT size FROM {docsize} WHERE docid=?1";
            let row = call.shadow.run(sql, &[Value::from_i64(call.rowid)])?;
            let Some([Value::Blob(data)]) = row.as_deref() else {
                return damaged();
            };
            let mut at = 0;
            for _ in &self.table.columns {
                sizes.push(get(data, &mut at)? as u32);
            }
        } else {
            for (column, is_indexed) in self.table.is_indexed.iter().enumerate() {
                let mut size = 0;
                if let Some(text) = call.text(column).filter(|_| *is_indexed) {
                    self.table.tokenizer.words(&text, &mut |_, _, _| size += 1);
                }
                sizes.push(size);
            }
        }
        Ok(sizes)
    }

    /// Goes to the row `rowid`.
    fn go_to(walk: &RefCell<Walk>, rowid: i64) {
        let mut walk = walk.borrow_mut();
        if walk.rowid() == Some(rowid) {
            return;
        }
        for _ in 0..2 {
            while let Some(here) = walk.advance() {
                if here == rowid {
                    return;
                }
            }
            // (It is a row before.)
            let again = walk.restarted();
            *walk = again;
        }
    }
}

impl Hits for Answer {
    fn rows(&self) -> &[i64] {
        &self.rows
    }

    fn call(&self, call: &Call<'_>) -> Result<Value> {
        let args = call.args;
        let most = match call.function {
            "snippet" => 5,
            "matchinfo" => 1,
            _ => 0,
        };
        if args.len() > most {
            let name = call.function;
            return Err(format!("wrong number of arguments to function {name}()"));
        }
        if call.function == "optimize" {
            // (`sqlite3Fts3Optimize()`)
            let sql = "SELECT count(*) FROM {segdir}";
            let count = || super::number(call.shadow.run(sql, &[]).ok().flatten());
            let before = count();
            let is_changed = if !self.has_index {
                false
            } else if call.shadow.can_write() {
                self.table.command(call.shadow, "optimize", &Value::Null)?;
                before != count()
            } else {
                // (The statement only reads. The index is written when it has ended.)
                call.shadow.optimize_later();
                self.table.can_be_optimized(call.shadow)?
            };
            return Ok(Value::build_text(if is_changed {
                "Index optimized"
            } else {
                "Index already optimal"
            }));
        }
        let Some(walk) = &self.walk else {
            return Ok(match call.function {
                "matchinfo" => Value::Blob(Vec::new()),
                _ => Value::build_text(""),
            });
        };
        Self::go_to(walk, call.rowid);
        let row = Row {
            walk,
            tokenizer: &self.table.tokenizer,
            columns: self.table.columns.len(),
            text: &|column| call.text(column),
        };
        match call.function {
            "snippet" => {
                let mut marks = Vec::with_capacity(3);
                for (at, usual) in ["<b>", "</b>", "<b>...</b>"].into_iter().enumerate() {
                    marks.push(match args.get(at) {
                        None => usual.as_bytes().to_vec(),
                        Some(value) => text_of(value).ok_or("out of memory")?,
                    });
                }
                let marks = [&marks[0][..], &marks[1][..], &marks[2][..]];
                let number = |at: usize, usual: i64| {
                    args.get(at)
                        .map_or(usual, |value| i64::from(integer_of(value) as i32))
                };
                let (column, count) = (number(3, -1), number(4, 15));
                if count == 0 {
                    return Ok(Value::build_text(""));
                }
                Ok(text_value(snippet(&row, marks, column, count)))
            }
            "offsets" => Ok(text_value(offsets(&row, self.table.is_external)?)),
            "matchinfo" => {
                let format = args.first().and_then(text_of);
                let sizes = Sizes {
                    is_fts4: self.table.is_fts4,
                    has_sizes: self.table.has_sizes,
                    totals: &|| match self.has_index {
                        true => self.table.totals(call.shadow),
                        false => Ok(self.totals.clone()),
                    },
                    of_row: &|| self.sizes_of(call),
                };
                let format = format.unwrap_or_else(|| b"pcx".to_vec());
                Ok(Value::Blob(matchinfo(&row, &sizes, &format)?))
            }
            name => Err(format!("no such function: {name}")),
        }
    }
}
