// Derived from php-src ext/mysqlnd/mysqlnd_result.c. Similarity metric to original: 17%
//   Copyright © The PHP Group and Contributors.
//   Authors: Andrey Hristov <andrey@php.net>
//            Ulf Wendel <uw@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Result sets (ref: `mysqlnd_result.c`, `mysqlnd_result_meta.c`):
//! buffered (`store_result`) and unbuffered (`use_result`) sets over the
//! text or binary protocol, row fetching into PHP values, field metadata
//! navigation and the mysqlnd fetch statistics.

use std::cell::OnceCell;
use std::rc::Rc;

use php_runtime::{ArrayKey, HashTable, Value, ZArray, ZStr};

use crate::codec;
use crate::conn::{ConnState, Connection};
use crate::consts::{
    CR_COMMANDS_OUT_OF_SYNC, FETCH_ASSOC, FETCH_NUM, MSG_OUT_OF_SYNC, SERVER_MORE_RESULTS_EXISTS,
};
use crate::error::{Error, Result};
use crate::protocol::{Field, RowPacket};
use crate::stats::{inc_global, Stat, Stats};

/// The table of a row, its keys hashed and linked and every value `null`: a
/// row is a copy of it with the values written into its elements.
#[derive(Debug, Clone)]
struct RowTemplate {
    table: HashTable,
    fill: Fill,
}

/// Which column each element of a row takes its value from.
#[derive(Debug, Clone)]
enum Fill {
    /// One element a column, in the order of the columns.
    Single,
    /// Two elements a column, in the order of the columns.
    Double,
    /// The column of each element, in the order of the elements: two columns
    /// have the same name, or a name is the index of a column.
    Mapped(Vec<usize>),
}

/// What stands for the value of column `i` in a table for [`RowTemplate::new`].
fn column(i: usize) -> Value {
    Value::Int(i64::try_from(i).unwrap_or(i64::MAX))
}

impl RowTemplate {
    /// The template of the rows of `columns` columns that look like `table`,
    /// which has the number of a column ([`column`]) in the place of its
    /// value.
    fn new(mut table: HashTable, columns: usize) -> Self {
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
        Self { table, fill }
    }

    /// `MYSQLI_ASSOC`: a later column replaces an earlier one of its name.
    fn assoc(keys: &[ArrayKey]) -> Self {
        let mut row = HashTable::with_capacity(keys.len());
        for (i, key) in keys.iter().enumerate() {
            row.insert(key.clone(), column(i));
        }
        Self::new(row, keys.len())
    }

    /// `MYSQLI_BOTH`: the number of a column is added where it is not a key
    /// yet, its name replaces what has that key.
    fn both(keys: &[ArrayKey]) -> Self {
        let mut row = HashTable::with_capacity(keys.len() * 2);
        for ((i, key), number) in keys.iter().enumerate().zip(0i64..) {
            let _ = row.add(ArrayKey::Int(number), column(i));
            row.insert(key.clone(), column(i));
        }
        Self::new(row, keys.len())
    }

    /// The properties of an object: names stay names, `"42"` too.
    fn object(fields: &[Field]) -> Self {
        let mut row = HashTable::with_capacity_mixed(fields.len());
        for (i, f) in fields.iter().enumerate() {
            row.insert_str_raw(ZStr::from(f.name.as_slice()), column(i));
        }
        Self::new(row, fields.len())
    }

    /// Decodes `src` into a copy of the template; `None` on a malformed row.
    fn decode(&self, src: RowSource<'_>) -> Option<HashTable> {
        let mut row = self.table.clone();
        match &self.fill {
            Fill::Single => {
                let mut slots = row.values_mut();
                src.decode(|_, v| {
                    if let Some(slot) = slots.next() {
                        slot.set(v);
                    }
                })?;
            }
            Fill::Double => {
                let mut slots = row.values_mut();
                src.decode(|_, v| {
                    if let Some(slot) = slots.next() {
                        slot.set(v.clone());
                    }
                    if let Some(slot) = slots.next() {
                        slot.set(v);
                    }
                })?;
            }
            Fill::Mapped(sources) => {
                let values = row_values(src)?;
                for (slot, &column) in row.values_mut().zip(sources) {
                    if let Some(v) = values.get(column) {
                        slot.set(v.clone());
                    }
                }
            }
        }
        Some(row)
    }
}

/// A row packet and what decoding it needs.
struct RowSource<'a> {
    raw: &'a [u8],
    meta: &'a Metadata,
    binary: bool,
    /// `MYSQLI_OPT_INT_AND_FLOAT_NATIVE`.
    native: bool,
    lengths: &'a mut Vec<usize>,
    spare_lengths: &'a mut Vec<usize>,
    stats: Option<&'a mut Stats>,
}

impl RowSource<'_> {
    /// Gives `emit` the value of each column, in order. `None` on a malformed
    /// row, which leaves the lengths of the row before in place.
    fn decode(self, emit: impl FnMut(usize, Value)) -> Option<()> {
        let fields = &self.meta.fields;
        if self.binary {
            return codec::decode_binary_row_into(self.raw, fields, self.stats, emit);
        }
        codec::decode_text_row_into(
            self.raw,
            fields,
            self.native,
            self.stats,
            self.spare_lengths,
            emit,
        )?;
        std::mem::swap(self.lengths, self.spare_lengths);
        Some(())
    }
}

/// The values of the row `src`.
fn row_values(src: RowSource<'_>) -> Option<Vec<Value>> {
    let mut out = Vec::with_capacity(src.meta.fields.len());
    src.decode(|_, v| out.push(v))?;
    Some(out)
}

/// Result-set metadata (`MYSQLND_RES_METADATA`).
#[derive(Debug, Clone)]
pub struct Metadata {
    /// Column definitions.
    pub fields: Vec<Field>,
    /// Hash keys for associative fetches (numeric names become int keys).
    pub keys: Vec<ArrayKey>,
    /// The rows of each sort, made when the first one is fetched.
    assoc: OnceCell<RowTemplate>,
    both: OnceCell<RowTemplate>,
    object: OnceCell<RowTemplate>,
}

impl PartialEq for Metadata {
    fn eq(&self, other: &Self) -> bool {
        self.fields == other.fields && self.keys == other.keys
    }
}

impl Eq for Metadata {}

impl Metadata {
    /// Builds metadata, precomputing the fetch keys (`ZEND_HANDLE_NUMERIC`).
    #[must_use]
    pub fn new(fields: Vec<Field>) -> Self {
        let keys = fields
            .iter()
            .map(|f| ArrayKey::from_bytes(&f.name))
            .collect();
        Self {
            fields,
            keys,
            assoc: OnceCell::new(),
            both: OnceCell::new(),
            object: OnceCell::new(),
        }
    }
}

#[derive(Debug)]
enum Data {
    /// Metadata only (`mysqli_stmt_result_metadata`, freed sets).
    None,
    /// `store_result`: raw row packets, decoded lazily.
    Buffered { rows: Vec<Vec<u8>>, current: u64 },
    /// `use_result`: rows streamed from the connection.
    Unbuffered {
        eof: bool,
        count: u64,
        has_row: bool,
    },
}

/// A result set (`MYSQLND_RES`).
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct ResultSet {
    conn: Option<Connection>,
    meta: Rc<Metadata>,
    current_field: u32,
    data: Data,
    binary: bool,
    ps: bool,
    lengths: Vec<usize>,
    /// Where the lengths of a row go until all of it is decoded.
    spare_lengths: Vec<usize>,
    prev_row_size: usize,
    freed: bool,
    /// Owned by a statement: its lifecycle statistics are handled there.
    pub(crate) stmt_owned: bool,
    /// Rows of an unbuffered PS set come through `COM_STMT_FETCH`.
    pub(crate) cursor_stmt_id: Option<u32>,
}

impl Drop for ResultSet {
    fn drop(&mut self) {
        if !self.freed && !self.stmt_owned {
            self.free(false);
        }
    }
}

impl ResultSet {
    pub(crate) fn buffered(
        conn: Option<Connection>,
        meta: Rc<Metadata>,
        rows: Vec<Vec<u8>>,
        binary: bool,
    ) -> Self {
        let n = meta.fields.len();
        Self {
            conn,
            meta,
            current_field: 0,
            data: Data::Buffered { rows, current: 0 },
            binary,
            ps: binary,
            lengths: vec![0; n],
            spare_lengths: vec![0; n],
            prev_row_size: 0,
            freed: false,
            stmt_owned: false,
            cursor_stmt_id: None,
        }
    }

    pub(crate) fn unbuffered(conn: Connection, meta: Rc<Metadata>, ps: Option<bool>) -> Self {
        let n = meta.fields.len();
        Self {
            conn: Some(conn),
            meta,
            current_field: 0,
            data: Data::Unbuffered {
                eof: false,
                count: 0,
                has_row: false,
            },
            binary: ps.is_some(),
            ps: ps.is_some(),
            lengths: vec![0; n],
            spare_lengths: vec![0; n],
            prev_row_size: 0,
            freed: false,
            stmt_owned: false,
            cursor_stmt_id: None,
        }
    }

    pub(crate) fn metadata_only(conn: Option<Connection>, meta: Rc<Metadata>) -> Self {
        let n = meta.fields.len();
        Self {
            conn,
            meta,
            current_field: 0,
            data: Data::Unbuffered {
                eof: true,
                count: 0,
                has_row: false,
            },
            binary: true,
            ps: true,
            lengths: vec![0; n],
            spare_lengths: vec![0; n],
            prev_row_size: 0,
            freed: false,
            stmt_owned: false,
            cursor_stmt_id: None,
        }
    }

    /// The metadata.
    #[must_use]
    pub fn metadata(&self) -> &Rc<Metadata> {
        &self.meta
    }

    /// The connection this set belongs to.
    #[must_use]
    pub fn connection(&self) -> Option<&Connection> {
        self.conn.as_ref()
    }

    /// Whether the rows are buffered client-side.
    #[must_use]
    pub fn is_buffered(&self) -> bool {
        matches!(self.data, Data::Buffered { .. })
    }

    /// Whether this set was explicitly freed.
    #[must_use]
    pub fn is_freed(&self) -> bool {
        self.freed
    }

    /// Whether rows use the binary (prepared statement) protocol.
    #[must_use]
    pub fn is_binary(&self) -> bool {
        self.binary
    }

    /// `mysqlnd_num_fields`
    #[must_use]
    pub fn num_fields(&self) -> u32 {
        u32::try_from(self.meta.fields.len()).unwrap_or(u32::MAX)
    }

    /// `mysqlnd_num_rows`: buffered row count; for unbuffered sets 0 until
    /// every row has been read (libmysql compatible).
    #[must_use]
    pub fn num_rows(&self) -> u64 {
        match &self.data {
            Data::Buffered { rows, .. } => rows.len() as u64,
            Data::Unbuffered { eof, count, .. } => {
                if *eof {
                    *count
                } else {
                    0
                }
            }
            Data::None => 0,
        }
    }

    /// Whether every row has been read (unbuffered) / always true when buffered.
    #[must_use]
    pub fn eof(&self) -> bool {
        match &self.data {
            Data::Unbuffered { eof, .. } => *eof,
            _ => true,
        }
    }

    // ------------------------------------------------------------ fields

    /// `mysqlnd_fetch_field`: the next field, advancing the field cursor.
    pub fn fetch_field(&mut self) -> Option<&Field> {
        let i = self.current_field as usize;
        if i >= self.meta.fields.len() {
            return None;
        }
        self.current_field += 1;
        self.meta.fields.get(i)
    }

    /// `mysqlnd_fetch_field_direct`
    #[must_use]
    pub fn fetch_field_direct(&self, n: u32) -> Option<&Field> {
        self.meta.fields.get(n as usize)
    }

    /// `mysqlnd_fetch_fields`
    #[must_use]
    pub fn fetch_fields(&self) -> &[Field] {
        &self.meta.fields
    }

    /// `mysqlnd_field_seek`: returns the previous offset.
    pub fn field_seek(&mut self, offset: u32) -> u32 {
        std::mem::replace(&mut self.current_field, offset)
    }

    /// `mysqlnd_field_tell`
    #[must_use]
    pub fn field_tell(&self) -> u32 {
        self.current_field
    }

    // ------------------------------------------------------------ rows

    /// `mysqlnd_data_seek` (buffered sets only).
    pub fn data_seek(&mut self, row: u64) -> bool {
        match &mut self.data {
            Data::Buffered { rows, current } => {
                let n = rows.len() as u64;
                *current = if row >= n { n } else { row };
                true
            }
            _ => false,
        }
    }

    /// `mysqlnd_fetch_lengths` (text-protocol sets only).
    #[must_use]
    pub fn fetch_lengths(&self) -> Option<Vec<usize>> {
        if self.binary {
            return None;
        }
        match &self.data {
            Data::Buffered { rows, current } => {
                if *current > rows.len() as u64 || *current == 0 {
                    None
                } else {
                    Some(self.lengths.clone())
                }
            }
            Data::Unbuffered { eof, has_row, .. } => {
                if *has_row || *eof {
                    Some(self.lengths.clone())
                } else {
                    None
                }
            }
            Data::None => None,
        }
    }

    /// `mysqlnd_res::fetch_row`: the next row as values, `Ok(None)` at the
    /// end. Errors are recorded on the connection.
    pub fn fetch_row_values(&mut self) -> Result<Option<Vec<Value>>> {
        self.fetch_next_row(row_values)
    }

    /// The next row as `decode` makes it, `Ok(None)` at the end; `decode` says
    /// `None` for a malformed row.
    fn fetch_next_row<T>(
        &mut self,
        decode: impl FnOnce(RowSource<'_>) -> Option<T>,
    ) -> Result<Option<T>> {
        if self.cursor_stmt_id.is_some() {
            return Err(Error {
                errno: 0,
                sqlstate: String::new(),
                message: Vec::new(),
            });
        }
        match &mut self.data {
            Data::None => Ok(None),
            Data::Buffered { rows, current } => {
                if *current < rows.len() as u64 {
                    #[allow(clippy::cast_possible_truncation)]
                    let raw = &rows[*current as usize];
                    let mut conn_guard = self.conn.as_ref().map(Connection::data);
                    let (native, stats) = match conn_guard.as_deref_mut() {
                        Some(d) => (d.options.int_and_float_native, Some(&mut d.stats)),
                        None => (false, None),
                    };
                    let decoded = decode(RowSource {
                        raw,
                        meta: &self.meta,
                        binary: self.binary,
                        native,
                        lengths: &mut self.lengths,
                        spare_lengths: &mut self.spare_lengths,
                        stats,
                    });
                    drop(conn_guard);
                    let Some(row) = decoded else {
                        return Err(Error {
                            errno: 0,
                            sqlstate: String::new(),
                            message: Vec::new(),
                        });
                    };
                    *current += 1;
                    inc_global(
                        if self.ps {
                            Stat::RowsFetchedFromClientPsBuf
                        } else {
                            Stat::RowsFetchedFromClientNormalBuf
                        },
                        1,
                    );
                    Ok(Some(row))
                } else {
                    if *current == rows.len() as u64 {
                        *current = rows.len() as u64 + 1;
                    }
                    Ok(None)
                }
            }
            Data::Unbuffered { eof, .. } => {
                if *eof {
                    return Ok(None);
                }
                self.fetch_unbuffered_with(decode)
            }
        }
    }

    fn fetch_unbuffered_with<T>(
        &mut self,
        decode: impl FnOnce(RowSource<'_>) -> Option<T>,
    ) -> Result<Option<T>> {
        let Some(conn) = self.conn.as_ref() else {
            return Ok(None);
        };
        let mut c = conn.data();
        if c.state != ConnState::FetchingData {
            c.error_info
                .set_client(CR_COMMANDS_OUT_OF_SYNC, MSG_OUT_OF_SYNC);
            return Err(c.error_info.to_error());
        }
        let mut prev = self.prev_row_size;
        let pkt = c.read_row(self.binary, &mut prev);
        self.prev_row_size = prev;
        match pkt {
            RowPacket::Row(raw) => {
                c.inc(
                    if self.ps {
                        Stat::RowsFetchedFromClientPsUnbuf
                    } else {
                        Stat::RowsFetchedFromClientNormalUnbuf
                    },
                    1,
                );
                if let Data::Unbuffered { has_row, .. } = &mut self.data {
                    *has_row = true;
                }
                let native = c.options.int_and_float_native;
                let decoded = decode(RowSource {
                    raw: &raw,
                    meta: &self.meta,
                    binary: self.binary,
                    native,
                    lengths: &mut self.lengths,
                    spare_lengths: &mut self.spare_lengths,
                    stats: Some(&mut c.stats),
                });
                let Some(row) = decoded else {
                    return Err(Error {
                        errno: 0,
                        sqlstate: String::new(),
                        message: Vec::new(),
                    });
                };
                if let Data::Unbuffered { count, .. } = &mut self.data {
                    *count += 1;
                }
                Ok(Some(row))
            }
            RowPacket::Err(e) => {
                e.apply(&mut c.error_info);
                if c.state != ConnState::QuitSent {
                    c.state = ConnState::Ready;
                }
                if let Data::Unbuffered { eof, .. } = &mut self.data {
                    *eof = true;
                }
                Err(c.error_info.to_error())
            }
            RowPacket::Eof(e) => {
                if let Data::Unbuffered { eof, .. } = &mut self.data {
                    *eof = true;
                }
                c.upsert.reset();
                c.upsert.warning_count = u32::from(e.warning_count);
                c.upsert.server_status = e.server_status;
                c.state = if e.server_status & SERVER_MORE_RESULTS_EXISTS != 0 {
                    ConnState::NextResultPending
                } else {
                    ConnState::Ready
                };
                Ok(None)
            }
        }
    }

    /// `mysqlnd_fetch_into`: `Ok(None)` when there are no more rows.
    pub fn fetch_array(&mut self, flags: u32) -> Result<Option<ZArray>> {
        self.reset_error();
        let row = match flags & (FETCH_NUM | FETCH_ASSOC) {
            FETCH_NUM => self.fetch_next_row(|src| {
                let mut row = HashTable::with_capacity(src.meta.fields.len());
                src.decode(|_, v| {
                    let _ = row.push(v);
                })?;
                Some(row)
            }),
            FETCH_ASSOC => self.fetch_next_row(|src| {
                let meta = src.meta;
                let template = meta.assoc.get_or_init(|| RowTemplate::assoc(&meta.keys));
                template.decode(src)
            }),
            0 => self.fetch_next_row(|src| {
                src.decode(|_, _| {})?;
                Some(HashTable::new())
            }),
            _ => self.fetch_next_row(|src| {
                let meta = src.meta;
                let template = meta.both.get_or_init(|| RowTemplate::both(&meta.keys));
                template.decode(src)
            }),
        };
        Ok(row?.map(ZArray::from_table))
    }

    /// The next row as the property table of an object
    /// (`mysqli_fetch_object()`): [`Self::fetch_assoc`] with every key a
    /// string, as `"42"` is a property's name too.
    pub fn fetch_object_table(&mut self) -> Result<Option<HashTable>> {
        self.reset_error();
        self.fetch_next_row(|src| {
            let meta = src.meta;
            let template = meta
                .object
                .get_or_init(|| RowTemplate::object(&meta.fields));
            template.decode(src)
        })
    }

    /// `SET_EMPTY_ERROR(conn->error_info)` before a fetch.
    fn reset_error(&self) {
        if let Some(c) = &self.conn {
            c.data().error_info.reset();
        }
    }

    /// `mysqli_fetch_row`
    pub fn fetch_row(&mut self) -> Result<Option<ZArray>> {
        self.fetch_array(FETCH_NUM)
    }

    /// `mysqli_fetch_assoc`
    pub fn fetch_assoc(&mut self) -> Result<Option<ZArray>> {
        self.fetch_array(FETCH_ASSOC)
    }

    /// `mysqli_fetch_all`: every remaining row.
    pub fn fetch_all(&mut self, flags: u32) -> ZArray {
        let hint = match &self.data {
            Data::Buffered { rows, current } => rows
                .len()
                .saturating_sub(usize::try_from(*current).unwrap_or(usize::MAX)),
            _ => 0,
        };
        let mut ht = HashTable::with_capacity(hint);
        while let Ok(Some(r)) = self.fetch_array(flags) {
            let _ = ht.push(Value::Array(r));
        }
        ZArray::from_table(ht)
    }

    /// `mysqli_fetch_column`: column `n` of the next row.
    pub fn fetch_column(&mut self, n: usize) -> Result<Option<Value>> {
        self.reset_error();
        self.fetch_next_row(|src| {
            let mut out = Value::Null;
            src.decode(|i, v| {
                if i == n {
                    out = v;
                }
            })?;
            Some(out)
        })
    }

    /// `mysqlnd_res::skip_result`: drains an unbuffered set.
    pub fn skip_result(&mut self) {
        if let Data::Unbuffered { eof: false, .. } = self.data {
            let Some(conn) = self.conn.clone() else {
                return;
            };
            conn.data().inc(
                if self.ps {
                    Stat::FlushedPsSets
                } else {
                    Stat::FlushedNormalSets
                },
                1,
            );
            while let Ok(Some(())) = self.fetch_next_row(|_| Some(())) {
                conn.data().inc(
                    if self.ps {
                        Stat::RowsSkippedPs
                    } else {
                        Stat::RowsSkippedNormal
                    },
                    1,
                );
            }
        }
    }

    /// `mysqlnd_free_result`: drains unbuffered rows and releases the data.
    pub fn free(&mut self, implicit: bool) {
        if self.freed {
            return;
        }
        if let Some(c) = &self.conn {
            c.data().inc(
                if implicit {
                    Stat::FreeResultImplicit
                } else {
                    Stat::FreeResultExplicit
                },
                1,
            );
        } else {
            inc_global(
                if implicit {
                    Stat::FreeResultImplicit
                } else {
                    Stat::FreeResultExplicit
                },
                1,
            );
        }
        self.skip_result();
        self.data = Data::None;
        self.freed = true;
        self.conn = None;
    }

    /// `free_result_buffers` without statistics (statement-owned sets).
    pub(crate) fn release_buffers(&mut self) {
        self.skip_result();
        self.data = Data::None;
    }

    /// Unbuffered-set bookkeeping for cursor fetches driven by a statement.
    #[allow(clippy::option_option)]
    pub(crate) fn cursor_row(
        &mut self,
        raw: Option<&[u8]>,
        conn: &Connection,
    ) -> Option<Option<Vec<Value>>> {
        if let Some(raw) = raw {
            let r = {
                let mut d = conn.data();
                codec::decode_binary_row(raw, &self.meta.fields, &mut d.stats)
            };
            if let Data::Unbuffered { count, has_row, .. } = &mut self.data {
                *count += 1;
                *has_row = true;
            }
            r.map(Some)
        } else {
            if let Data::Unbuffered { eof, .. } = &mut self.data {
                *eof = true;
            }
            Some(None)
        }
    }

    pub(crate) fn mark_eof(&mut self) {
        if let Data::Unbuffered { eof, .. } = &mut self.data {
            *eof = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::*;
    use php_runtime::{KeyRef, Kind};

    fn meta(names: &[&str]) -> Rc<Metadata> {
        Rc::new(Metadata::new(
            names
                .iter()
                .map(|n| Field {
                    name: n.as_bytes().to_vec(),
                    type_: MYSQL_TYPE_VAR_STRING,
                    ..Field::default()
                })
                .collect(),
        ))
    }

    fn row(vals: &[&str]) -> Vec<u8> {
        let mut b = Vec::new();
        for v in vals {
            crate::wire::put_lenenc_str(&mut b, v.as_bytes());
        }
        b
    }

    fn opt_row(vals: &[Option<&[u8]>]) -> Vec<u8> {
        let mut b = Vec::new();
        for v in vals {
            match v {
                None => b.push(0xfb),
                Some(s) => crate::wire::put_lenenc_str(&mut b, s),
            }
        }
        b
    }

    #[test]
    fn buffered_fetch_and_seek() {
        let mut r = ResultSet::buffered(
            None,
            meta(&["a", "b"]),
            vec![row(&["1", "x"]), row(&["2", "y"])],
            false,
        );
        assert_eq!(r.num_rows(), 2);
        assert!(r.fetch_lengths().is_none());
        let a = r.fetch_assoc().unwrap().unwrap();
        assert_eq!(crate::render(a.get_str(b"a").unwrap()), "s:1");
        assert_eq!(r.fetch_lengths(), Some(vec![1, 1]));
        let n = r.fetch_row().unwrap().unwrap();
        assert_eq!(crate::render(n.get_int(1).unwrap()), "s:y");
        assert!(r.fetch_row().unwrap().is_none());
        assert!(r.fetch_lengths().is_none());
        assert!(r.data_seek(0));
        assert_eq!(crate::render(&r.fetch_column(1).unwrap().unwrap()), "s:x");
        assert!(r.data_seek(10));
        assert!(r.fetch_row().unwrap().is_none());
    }

    #[test]
    fn numeric_column_names() {
        let mut r = ResultSet::buffered(
            None,
            meta(&["1", "x", "01"]),
            vec![row(&["a", "b", "c"])],
            false,
        );
        let arr = r.fetch_array(FETCH_BOTH).unwrap().unwrap();
        let keys: Vec<_> = arr.keys().cloned().collect();
        assert_eq!(
            keys,
            vec![
                ArrayKey::Int(0),
                ArrayKey::Int(1),
                ArrayKey::from_bytes(b"x"),
                ArrayKey::Int(2),
                ArrayKey::from_bytes(b"01")
            ]
        );
        // assoc "1" overwrote index 1, then NUM add for index 1 kept it
        assert_eq!(crate::render(arr.get_int(1).unwrap()), "s:a");
    }

    #[test]
    fn field_navigation() {
        let mut r = ResultSet::buffered(None, meta(&["a", "b"]), vec![], false);
        assert_eq!(r.fetch_field().unwrap().name, b"a");
        assert_eq!(r.field_tell(), 1);
        assert_eq!(r.fetch_field().unwrap().name, b"b");
        assert!(r.fetch_field().is_none());
        assert_eq!(r.field_seek(0), 2);
        assert_eq!(r.fetch_field_direct(1).unwrap().name, b"b");
        assert!(r.fetch_field_direct(2).is_none());
    }

    #[test]
    fn template_cloning_assoc_num_both_obj() {
        let rows = vec![
            opt_row(&[Some(b""), Some(b"a"), Some("hé".as_bytes()), None]),
            opt_row(&[Some(b"long"), Some(b"x"), Some(b"ok"), Some(b"42")]),
        ];
        let mut r = ResultSet::buffered(None, meta(&["empty", "one", "utf8", "nil"]), rows, false);

        // ASSOC
        let r0 = r.fetch_assoc().unwrap().unwrap();
        assert_eq!(r0.refcount(), 1);
        assert_eq!(r.fetch_lengths(), Some(vec![0, 1, 3, 0]));
        assert!(matches!(
            r0.get_str(b"empty").unwrap().kind(),
            Kind::Str(s) if s.is_empty() && s.is_interned()
        ));
        assert!(matches!(
            r0.get_str(b"one").unwrap().kind(),
            Kind::Str(s) if s.as_bytes() == b"a" && s.is_interned()
        ));
        assert_eq!(crate::render(r0.get_str(b"utf8").unwrap()), "s:hé");
        assert!(r0.get_str(b"nil").unwrap().is_null());

        // BOTH (second row reuses cached template; check independent COW)
        let r1 = r.fetch_array(FETCH_BOTH).unwrap().unwrap();
        assert_eq!(r1.refcount(), 1);
        assert_eq!(r.fetch_lengths(), Some(vec![4, 1, 2, 2]));
        assert_eq!(crate::render(r1.get_int(0).unwrap()), "s:long");
        assert_eq!(crate::render(r1.get_str(b"empty").unwrap()), "s:long");
        assert_eq!(crate::render(r1.get_int(3).unwrap()), "s:42");
        assert_eq!(crate::render(r1.get_str(b"nil").unwrap()), "s:42");
        // First row unaffected by second row filling cloned template.
        assert_eq!(crate::render(r0.get_str(b"empty").unwrap()), "s:");

        // NUM (packed)
        assert!(r.data_seek(0));
        let num = r.fetch_row().unwrap().unwrap();
        assert!(num.table().is_packed_initialized());
        assert_eq!(crate::render(num.get_int(2).unwrap()), "s:hé");
        assert!(num.get_int(3).unwrap().is_null());

        // OBJ (raw string keys, non-packed)
        assert!(r.data_seek(1));
        let obj_ht = r.fetch_object_table().unwrap().unwrap();
        assert!(!obj_ht.is_packed());
        assert_eq!(obj_ht.len(), 4);
        assert_eq!(crate::render(obj_ht.get_str(b"empty").unwrap()), "s:long");
        assert_eq!(crate::render(obj_ht.get_str(b"nil").unwrap()), "s:42");
    }

    #[test]
    fn duplicate_column_names_last_wins_all_modes() {
        let rows = vec![row(&["first", "mid", "last"]), row(&["1", "2", "3"])];
        let mut r = ResultSet::buffered(None, meta(&["a", "b", "a"]), rows, false);

        // ASSOC: last "a" wins, order is ["a", "b"]
        let assoc = r.fetch_assoc().unwrap().unwrap();
        let keys: Vec<_> = assoc.keys().cloned().collect();
        assert_eq!(
            keys,
            vec![ArrayKey::from_bytes(b"a"), ArrayKey::from_bytes(b"b")]
        );
        assert_eq!(crate::render(assoc.get_str(b"a").unwrap()), "s:last");
        assert_eq!(crate::render(assoc.get_str(b"b").unwrap()), "s:mid");
        assert_eq!(r.fetch_lengths(), Some(vec![5, 3, 4]));

        // BOTH: numeric keys 0,1,2 preserved, "a" overwritten by col 2
        let both = r.fetch_array(FETCH_BOTH).unwrap().unwrap();
        assert_eq!(crate::render(both.get_int(0).unwrap()), "s:1");
        assert_eq!(crate::render(both.get_int(1).unwrap()), "s:2");
        assert_eq!(crate::render(both.get_int(2).unwrap()), "s:3");
        assert_eq!(crate::render(both.get_str(b"a").unwrap()), "s:3");
        assert_eq!(crate::render(both.get_str(b"b").unwrap()), "s:2");

        // OBJ: raw string keys, last "a" wins
        assert!(r.data_seek(0));
        let obj = r.fetch_object_table().unwrap().unwrap();
        let obj_keys: Vec<&[u8]> = obj
            .keys()
            .map(|k| match k.kind() {
                KeyRef::Str(s) => s.as_bytes(),
                KeyRef::Int(_) => panic!("OBJ template must keep raw string keys"),
            })
            .collect();
        assert_eq!(obj_keys, vec![&b"a"[..], &b"b"[..]]);
        assert_eq!(crate::render(obj.get_str(b"a").unwrap()), "s:last");
        assert_eq!(crate::render(obj.get_str(b"b").unwrap()), "s:mid");
    }

    #[test]
    fn numeric_column_names_assoc_both_vs_obj_and_packed() {
        // Sequential numeric names "0", "1" stay packed in ASSOC, string keys in OBJ.
        let mut seq =
            ResultSet::buffered(None, meta(&["0", "1"]), vec![row(&["zero", "one"])], false);
        let assoc = seq.fetch_assoc().unwrap().unwrap();
        assert!(assoc.table().is_packed_initialized());
        assert_eq!(crate::render(assoc.get_int(0).unwrap()), "s:zero");
        assert_eq!(crate::render(assoc.get_int(1).unwrap()), "s:one");

        assert!(seq.data_seek(0));
        let obj = seq.fetch_object_table().unwrap().unwrap();
        assert!(!obj.is_packed());
        assert!(obj.get_int(0).is_none());
        assert_eq!(crate::render(obj.get_str(b"0").unwrap()), "s:zero");
        assert_eq!(crate::render(obj.get_str(b"1").unwrap()), "s:one");

        // Non-sequential numeric names "0", "42", "01"
        let mut r = ResultSet::buffered(
            None,
            meta(&["0", "42", "01"]),
            vec![row(&["v0", "v42", "v01"])],
            false,
        );
        let a = r.fetch_assoc().unwrap().unwrap();
        assert_eq!(
            a.keys().cloned().collect::<Vec<_>>(),
            vec![
                ArrayKey::Int(0),
                ArrayKey::Int(42),
                ArrayKey::from_bytes(b"01")
            ]
        );
        assert_eq!(crate::render(a.get_int(42).unwrap()), "s:v42");

        assert!(r.data_seek(0));
        let o = r.fetch_object_table().unwrap().unwrap();
        assert_eq!(crate::render(o.get_str(b"0").unwrap()), "s:v0");
        assert_eq!(crate::render(o.get_str(b"42").unwrap()), "s:v42");
        assert_eq!(crate::render(o.get_str(b"01").unwrap()), "s:v01");
    }

    #[test]
    fn names_that_number_other_columns() {
        // `SELECT 1 AS "1", 2 AS "0", 3 AS "3"`, as PHP 8.5 gives it.
        let mut r = ResultSet::buffered(
            None,
            meta(&["1", "0", "3"]),
            vec![row(&["1", "2", "3"])],
            false,
        );
        let both = r.fetch_array(FETCH_BOTH).unwrap().unwrap();
        assert!(both.table().is_packed_initialized());
        let shown: Vec<_> = (0..4)
            .map(|i| crate::render(both.get_int(i).unwrap()))
            .collect();
        assert_eq!(both.len(), 4);
        assert_eq!(shown, ["s:2", "s:1", "s:3", "s:3"]);
    }

    #[test]
    fn a_malformed_row_keeps_the_lengths_of_the_row_before() {
        let mut cut = row(&["longer", "x"]);
        cut.truncate(cut.len() - 1);
        let mut r =
            ResultSet::buffered(None, meta(&["a", "b"]), vec![row(&["1", "xy"]), cut], false);
        assert!(r.fetch_assoc().unwrap().is_some());
        assert_eq!(r.fetch_lengths(), Some(vec![1, 2]));
        for flags in [FETCH_NUM, FETCH_ASSOC, FETCH_BOTH] {
            assert!(r.fetch_array(flags).is_err());
            assert_eq!(r.fetch_lengths(), Some(vec![1, 2]));
        }
        assert!(r.fetch_object_table().is_err());
        assert!(r.fetch_column(0).is_err());
        assert_eq!(r.fetch_lengths(), Some(vec![1, 2]));
    }

    #[test]
    fn binary_protocol_template_fetch_and_fetch_all() {
        let fields = vec![
            Field {
                name: b"id".to_vec(),
                type_: MYSQL_TYPE_LONG,
                ..Field::default()
            },
            Field {
                name: b"score".to_vec(),
                type_: MYSQL_TYPE_DOUBLE,
                ..Field::default()
            },
            Field {
                name: b"tag".to_vec(),
                type_: MYSQL_TYPE_VAR_STRING,
                ..Field::default()
            },
            Field {
                name: b"nil".to_vec(),
                type_: MYSQL_TYPE_NULL,
                ..Field::default()
            },
        ];
        let mut pkt = vec![0u8, 1 << 5]; // col 3 NULL -> bit 5
        pkt.extend_from_slice(&7i32.to_le_bytes());
        pkt.extend_from_slice(&2.5f64.to_le_bytes());
        pkt.extend_from_slice(b"\x03bin");

        let mut r = ResultSet::buffered(
            None,
            Rc::new(Metadata::new(fields)),
            vec![pkt.clone(), pkt],
            true,
        );
        let obj = r.fetch_object_table().unwrap().unwrap();
        assert_eq!(obj.get_str(b"id").and_then(Value::as_int), Some(7));
        assert_eq!(crate::render(obj.get_str(b"score").unwrap()), "d:2.5");
        assert_eq!(crate::render(obj.get_str(b"tag").unwrap()), "s:bin");
        assert!(obj.get_str(b"nil").unwrap().is_null());
        // Binary sets never report fetch_lengths.
        assert!(r.fetch_lengths().is_none());

        assert!(r.data_seek(0));
        let all = r.fetch_all(FETCH_ASSOC);
        assert_eq!(all.len(), 2);
        let row1 = all.get_int(1).unwrap().as_array().unwrap();
        assert_eq!(row1.get_str(b"id").and_then(Value::as_int), Some(7));
    }
}
