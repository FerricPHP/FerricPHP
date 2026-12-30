// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The array of a fetched row, built once for a result set.
//!
//! Every row of a result set has the same keys in the same order. A
//! [`RowTemplate`] is that array with its keys hashed and linked and no
//! values; a row is a copy of it with the columns' values written into its
//! elements, which hashes and looks up nothing.

use php_runtime::{HashTable, Value};

/// See the [module documentation](self).
#[derive(Debug)]
pub struct RowTemplate {
    /// The keys, every value `null`.
    table: HashTable,
    /// The number of columns of a row.
    columns: usize,
    fill: Fill,
}

/// Which column each element of a row takes its value from.
#[derive(Debug)]
enum Fill {
    /// One element a column, in the order of the columns.
    Single,
    /// Two elements a column, in the order of the columns.
    Double,
    /// The column of each element, in the order of the elements: two columns
    /// have the same name, or a name is the index of a column.
    Mapped(Vec<usize>),
}

impl RowTemplate {
    /// The template of the rows of `columns` columns that look like `table`:
    /// a row built as every row is to be, with the number of the column
    /// ([`RowTemplate::column`]) in the place of its value.
    #[must_use]
    pub fn new(mut table: HashTable, columns: usize) -> Self {
        let sources: Vec<usize> = table
            .values_mut()
            .map(|slot| {
                let column = slot.as_int().and_then(|c| usize::try_from(c).ok());
                slot.set(Value::Null);
                column.unwrap_or(0)
            })
            .collect();
        let in_order = |each: usize| {
            sources.len() == columns * each
                && sources.iter().enumerate().all(|(i, &c)| c == i / each)
        };
        let fill = if in_order(1) {
            Fill::Single
        } else if in_order(2) {
            Fill::Double
        } else {
            Fill::Mapped(sources)
        };
        RowTemplate {
            table,
            columns,
            fill,
        }
    }

    /// What stands for the value of column `i` in the table given to
    /// [`RowTemplate::new`].
    #[must_use]
    pub fn column(i: usize) -> Value {
        Value::Int(i64::try_from(i).unwrap_or(i64::MAX))
    }

    /// A row of the values that `values` gives to the function it gets, one a
    /// column, in order. None if it gives fewer, or says that there are none.
    pub fn row_of(&self, values: impl FnOnce(&mut dyn FnMut(Value)) -> bool) -> Option<HashTable> {
        let mut given = 0;
        if let Fill::Mapped(_) = self.fill {
            let mut all = Vec::with_capacity(self.columns);
            let done = values(&mut |v| all.push(v));
            return (done && all.len() == self.columns)
                .then(|| self.row(|i| all.get_mut(i).map_or(Value::Null, std::mem::take)));
        }
        let double = matches!(self.fill, Fill::Double);
        let mut row = self.table.clone();
        let mut slots = row.values_mut();
        let done = values(&mut |v| {
            given += 1;
            if double {
                if let Some(slot) = slots.next() {
                    slot.set(v.clone());
                }
            }
            if let Some(slot) = slots.next() {
                slot.set(v);
            }
        });
        drop(slots);
        (done && given == self.columns).then_some(row)
    }

    /// A row: `value` is asked for the value of each column once, in order.
    pub fn row(&self, mut value: impl FnMut(usize) -> Value) -> HashTable {
        let mut row = self.table.clone();
        match &self.fill {
            Fill::Single => {
                for (i, slot) in row.values_mut().enumerate() {
                    slot.set(value(i));
                }
            }
            Fill::Double => {
                let mut slots = row.values_mut();
                for i in 0..self.columns {
                    let v = value(i);
                    if let Some(slot) = slots.next() {
                        slot.set(v.clone());
                    }
                    if let Some(slot) = slots.next() {
                        slot.set(v);
                    }
                }
            }
            Fill::Mapped(sources) => {
                let values: Vec<Value> = (0..self.columns).map(value).collect();
                for (slot, &column) in row.values_mut().zip(sources) {
                    if let Some(v) = values.get(column) {
                        slot.set(v.clone());
                    }
                }
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use php_runtime::{ArrayKey, KeyRef, ZStr};

    fn assoc(names: &[&str]) -> HashTable {
        let mut t = HashTable::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            t.insert(
                ArrayKey::from_bytes(name.as_bytes()),
                RowTemplate::column(i),
            );
        }
        t
    }

    /// Each element as `key=value`, the values being strings.
    fn shown(t: &HashTable) -> Vec<String> {
        t.iter()
            .map(|(k, v)| {
                let v = v.as_str().map(ZStr::to_string_lossy).unwrap_or_default();
                match k.kind() {
                    KeyRef::Int(i) => format!("{i}={v}"),
                    KeyRef::Str(s) => format!("'{}'={v}", s.to_string_lossy()),
                }
            })
            .collect()
    }

    fn cell(i: usize) -> Value {
        Value::string(["one", "two", "three", "four"][i])
    }

    #[test]
    fn a_column_an_element() {
        let t = RowTemplate::new(assoc(&["a", "b", "01"]), 3);
        assert!(matches!(t.fill, Fill::Single));
        let row = t.row(cell);
        assert_eq!(shown(&row), ["'a'=one", "'b'=two", "'01'=three"]);
        // The next row is another array.
        let next = t.row(|i| cell(i + 1));
        assert_eq!(shown(&next), ["'a'=two", "'b'=three", "'01'=four"]);
        assert_eq!(shown(&row), ["'a'=one", "'b'=two", "'01'=three"]);
    }

    #[test]
    fn a_column_two_elements() {
        let mut t = HashTable::new();
        for (i, name) in ["a", "b"].into_iter().enumerate() {
            t.push(RowTemplate::column(i)).unwrap();
            t.insert(ArrayKey::from(name), RowTemplate::column(i));
        }
        let t = RowTemplate::new(t, 2);
        assert!(matches!(t.fill, Fill::Double));
        assert_eq!(
            shown(&t.row(cell)),
            ["0=one", "'a'=one", "1=two", "'b'=two"]
        );
    }

    #[test]
    fn columns_of_one_name_and_numbers() {
        let t = RowTemplate::new(assoc(&["a", "42", "a", "0"]), 4);
        assert!(matches!(t.fill, Fill::Mapped(_)));
        let mut asked = Vec::new();
        let row = t.row(|i| {
            asked.push(i);
            cell(i)
        });
        assert_eq!(shown(&row), ["'a'=three", "42=two", "0=four"]);
        assert_eq!(asked, [0, 1, 2, 3], "every column once, in order");
        assert_eq!(row.next_free_element(), 43);

        // Names that count from 0 make a list.
        let t = RowTemplate::new(assoc(&["0", "1"]), 2);
        assert!(t.row(cell).is_packed_initialized());
    }

    #[test]
    fn no_columns() {
        assert!(RowTemplate::new(HashTable::new(), 0).row(cell).is_empty());
    }

    /// Values given one after the other make the row that asking for each does,
    /// and none when some are missing.
    #[test]
    fn values_in_one_go() {
        for names in [&["a", "b"][..], &["a", "a"], &["1", "0"]] {
            let t = RowTemplate::new(assoc(names), 2);
            let given = |n: usize| {
                t.row_of(|each| {
                    (0..n).for_each(|i| each(cell(i)));
                    n > 0
                })
            };
            let row = given(2).expect("a row");
            assert_eq!(format!("{row:?}"), format!("{:?}", t.row(cell)));
            assert!(given(0).is_none() && given(1).is_none());
        }
    }
}
