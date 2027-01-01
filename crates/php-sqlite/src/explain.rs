// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Normalizes Turso's `EXPLAIN` and `EXPLAIN QUERY PLAN` output to match
//! `SQLite`'s VDBE conventions (`OpenWrite` column-count `p4`, `Affinity`
//! folded into `MakeRecord.p4`, redundant single-register `Copy` and
//! fallthrough `Goto` elimination, `Insert.p5` and `Transaction` flags, and
//! `EXPLAIN QUERY PLAN` node numbering).

use std::collections::HashSet;
use turso_core as tc;
use turso_core::Numeric;

/// One row of `EXPLAIN`: `(addr, opcode, p1, p2, p3, p4, p5, comment)`.
#[derive(Clone, Debug)]
struct Row {
    addr: i64,
    opcode: String,
    p1: i64,
    p2: i64,
    p3: i64,
    p4: tc::Value,
    p5: i64,
    comment: String,
}

impl Row {
    fn from_values(vals: &[tc::Value]) -> Option<Self> {
        if vals.len() < 8 {
            return None;
        }
        let int = |v: &tc::Value| match v {
            tc::Value::Numeric(Numeric::Integer(i)) => *i,
            _ => 0,
        };
        let text = |v: &tc::Value| match v {
            tc::Value::Text(t) => t.as_str().to_string(),
            _ => String::new(),
        };
        let p4 = match &vals[5] {
            tc::Value::Text(t) if t.as_str().is_empty() => tc::Value::Null,
            other => other.clone(),
        };
        Some(Row {
            addr: int(&vals[0]),
            opcode: text(&vals[1]),
            p1: int(&vals[2]),
            p2: int(&vals[3]),
            p3: int(&vals[4]),
            p4,
            p5: int(&vals[6]),
            comment: text(&vals[7]),
        })
    }

    fn into_values(self) -> Vec<tc::Value> {
        vec![
            tc::Value::from_i64(self.addr),
            tc::Value::build_text(self.opcode),
            tc::Value::from_i64(self.p1),
            tc::Value::from_i64(self.p2),
            tc::Value::from_i64(self.p3),
            self.p4,
            tc::Value::from_i64(self.p5),
            tc::Value::build_text(self.comment),
        ]
    }
}

/// Whether `opcode`'s `p2` operand holds a VDBE jump target address.
fn p2_is_jump(opcode: &str, p2: i64) -> bool {
    match opcode {
        "Yield" | "InitCoroutine" => p2 > 0,
        "Init" | "Goto" | "Gosub" | "Once" | "Rewind" | "Last" | "Next" | "Prev" | "SorterSort"
        | "SorterNext" | "SeekGE" | "SeekGT" | "SeekLE" | "SeekLT" | "SeekRowid" | "NotExists"
        | "Found" | "NotFound" | "If" | "IfNot" | "IfPos" | "IfNotZero" | "IfNullRow" | "Eq"
        | "Ne" | "Lt" | "Le" | "Gt" | "Ge" | "IsNull" | "NotNull" | "DecrJumpZero"
        | "MustBeInt" | "IdxGE" | "IdxGT" | "IdxLE" | "IdxLT" | "RowSetRead" | "RowSetTest"
        | "Filter" | "VFilter" | "VNext" => true,
        _ => false,
    }
}

fn jump_targets(rows: &[Row]) -> HashSet<usize> {
    let mut targets = HashSet::new();
    for r in rows {
        if p2_is_jump(&r.opcode, r.p2) {
            if let Ok(t) = usize::try_from(r.p2) {
                targets.insert(t);
            }
        }
        if r.opcode == "InitCoroutine" && r.p3 > 0 {
            if let Ok(t) = usize::try_from(r.p3) {
                targets.insert(t);
            }
        }
    }
    targets
}

/// Removes rows flagged in `deleted`, remapping jump targets and `addr` values.
fn compact(rows: Vec<Row>, deleted: &[bool]) -> Vec<Row> {
    if !deleted.iter().any(|&d| d) {
        return rows;
    }
    let n = rows.len();
    let mut old_to_new: Vec<usize> = vec![0; n + 1];
    let mut next_new = 0usize;
    for i in 0..n {
        old_to_new[i] = next_new;
        if !deleted[i] {
            next_new += 1;
        }
    }
    old_to_new[n] = next_new;

    let remap = |target: i64| -> i64 {
        usize::try_from(target)
            .ok()
            .and_then(|t| old_to_new.get(t).copied())
            .and_then(|u| i64::try_from(u).ok())
            .unwrap_or(target)
    };

    let mut out = Vec::with_capacity(next_new);
    for (i, mut r) in rows.into_iter().enumerate() {
        if deleted[i] {
            continue;
        }
        if p2_is_jump(&r.opcode, r.p2) {
            r.p2 = remap(r.p2);
        }
        if r.opcode == "InitCoroutine" && r.p3 > 0 {
            r.p3 = remap(r.p3);
        }
        r.addr = i64::try_from(out.len()).unwrap_or(r.addr);
        out.push(r);
    }
    out
}

/// Extracts the SQLite affinity string from Turso's `Affinity` comment
/// (`r[5..6] = C` -> `"C"`).
fn affinity_from_comment(comment: &str) -> Option<String> {
    let (_, rhs) = comment.rsplit_once(" = ")?;
    let trimmed = rhs.trim();
    (!trimmed.is_empty() && trimmed.bytes().all(|b| matches!(b, b'A'..=b'F')))
        .then(|| trimmed.to_string())
}

/// Normalizes Turso's `EXPLAIN` rows to `SQLite`'s VDBE representation.
pub(crate) fn normalize_explain(
    conn: &tc::Connection,
    raw_rows: Vec<Vec<tc::Value>>,
) -> Vec<Vec<tc::Value>> {
    let Some(mut rows) = raw_rows
        .iter()
        .map(|r| Row::from_values(r))
        .collect::<Option<Vec<Row>>>()
    else {
        return raw_rows;
    };

    // Pass 1: Populate `OpenWrite`/`OpenRead` `p4` with table column count.
    for r in &mut rows {
        if matches!(r.opcode.as_str(), "OpenWrite" | "OpenRead")
            && matches!(r.p4, tc::Value::Null)
            && r.p2 > 0
        {
            if let Ok(db_id) = usize::try_from(r.p3) {
                let cols = conn.with_schema(db_id, |schema| {
                    schema.all_tables().find_map(|table| {
                        let btree = table.btree()?;
                        (btree.root_page == r.p2).then(|| btree.columns().len())
                    })
                });
                if let Some(cols) = cols {
                    r.p4 = tc::Value::build_text(cols.to_string());
                }
            }
        }
    }

    normalize_vdbe_rows(&mut rows);

    rows.into_iter().map(Row::into_values).collect()
}

fn normalize_vdbe_rows(rows: &mut Vec<Row>) {
    // Pass 2: Fold `Affinity(r, n)` into immediately following `MakeRecord(r, n, _, NULL)`.
    {
        let targets = jump_targets(rows);
        let mut deleted = vec![false; rows.len()];
        for i in 0..rows.len().saturating_sub(1) {
            if rows[i].opcode == "Affinity"
                && rows[i + 1].opcode == "MakeRecord"
                && !targets.contains(&(i + 1))
                && rows[i].p1 == rows[i + 1].p1
                && rows[i].p2 == rows[i + 1].p2
                && matches!(rows[i + 1].p4, tc::Value::Null)
            {
                if let Some(aff) = affinity_from_comment(&rows[i].comment) {
                    rows[i + 1].p4 = tc::Value::build_text(aff);
                    deleted[i] = true;
                }
            }
        }
        *rows = compact(std::mem::take(rows), &deleted);
    }

    // Pass 3: Fold single-register `Copy(src, dst, 0)` before `NewRowid` + `MakeRecord(dst, 1, ...)`.
    {
        let targets = jump_targets(rows);
        let mut deleted = vec![false; rows.len()];
        for i in 0..rows.len().saturating_sub(2) {
            if rows[i].opcode == "Copy"
                && rows[i].p3 == 0
                && rows[i + 1].opcode == "NewRowid"
                && rows[i + 2].opcode == "MakeRecord"
                && !targets.contains(&(i + 1))
                && !targets.contains(&(i + 2))
                && rows[i + 2].p1 == rows[i].p2
                && rows[i + 2].p2 == 1
                && rows[i + 1].p2 != rows[i].p1
                && rows[i + 1].p2 != rows[i].p2
            {
                let src = rows[i].p1;
                let dst = rows[i].p2;
                let dst_used_elsewhere = rows.iter().enumerate().any(|(k, r)| {
                    k != i
                        && k != i + 2
                        && (r.p1 == dst
                            || (!p2_is_jump(&r.opcode, r.p2) && r.p2 == dst)
                            || r.p3 == dst)
                        && !matches!(
                            r.opcode.as_str(),
                            "Init"
                                | "Goto"
                                | "Halt"
                                | "Transaction"
                                | "OpenWrite"
                                | "OpenRead"
                                | "NewRowid"
                        )
                });
                if !dst_used_elsewhere {
                    rows[i + 2].p1 = src;
                    deleted[i] = true;
                }
            }
        }
        *rows = compact(std::mem::take(rows), &deleted);
    }

    // Pass 4: Remove redundant fallthrough `Goto` instructions (`p2 == addr + 1`).
    loop {
        let mut deleted = vec![false; rows.len()];
        let mut any = false;
        for (i, r) in rows.iter().enumerate() {
            if r.opcode == "Goto" && r.p1 == 0 && usize::try_from(r.p2).ok() == Some(i + 1) {
                deleted[i] = true;
                any = true;
            }
        }
        if !any {
            break;
        }
        *rows = compact(std::mem::take(rows), &deleted);
    }

    // Pass 5: Normalize `Insert.p5` and `Transaction` flags to SQLite's encoding.
    for r in rows.iter_mut() {
        match r.opcode.as_str() {
            "Insert" if r.p5 == 8 => {
                // Turso `InsertFlags::SET_LAST_ROWID` (8) -> SQLite
                // `OPFLAG_NCHANGE | OPFLAG_LASTROWID | OPFLAG_APPEND | OPFLAG_USESEEKRESULT` (57).
                r.p5 = 57;
            }
            "Transaction" if matches!(r.p4, tc::Value::Null) && r.p5 == 0 => {
                // Turso `TxMode`: 1 = Read, 2 = Write.
                // SQLite `OP_Transaction`: p2 = 0 (Read) | 1 (Write), p4 = gen ("0"), p5 = is_write.
                if r.p2 == 2 {
                    r.p2 = 1;
                    r.p4 = tc::Value::build_text("0".to_string());
                    r.p5 = 1;
                } else if r.p2 == 1 {
                    r.p2 = 0;
                    r.p4 = tc::Value::build_text("0".to_string());
                    r.p5 = 0;
                }
            }
            _ => {}
        }
    }
}

/// Normalizes Turso's `EXPLAIN QUERY PLAN` node IDs to match `SQLite`.
///
/// For a top-level table scan/search, `SQLite` emits `OP_OpenRead` at addr 1
/// and `OP_Explain` at addr 2 (so `id = 2`), whereas Turso emits `Explain` at
/// addr 1 (`id = 1`). Constant-row queries have no `OpenRead` and use `id = 1`
/// on both engines.
pub(crate) fn normalize_eqp(mut rows: Vec<Vec<tc::Value>>) -> Vec<Vec<tc::Value>> {
    let shift_root = rows.first().is_some_and(|r| {
        r.len() >= 4
            && matches!(r[0], tc::Value::Numeric(Numeric::Integer(1)))
            && matches!(r[1], tc::Value::Numeric(Numeric::Integer(0)))
            && matches!(
                &r[3],
                tc::Value::Text(t)
                    if (t.as_str().starts_with("SCAN ") || t.as_str().starts_with("SEARCH "))
                        && t.as_str() != "SCAN CONSTANT ROW"
            )
    });
    if shift_root {
        let has_id_2 = rows
            .iter()
            .skip(1)
            .any(|r| matches!(r.first(), Some(tc::Value::Numeric(Numeric::Integer(2)))));
        if !has_id_2 {
            rows[0][0] = tc::Value::from_i64(2);
            for r in rows.iter_mut().skip(1) {
                if matches!(r.get(1), Some(tc::Value::Numeric(Numeric::Integer(1)))) {
                    r[1] = tc::Value::from_i64(2);
                }
            }
        }
    }
    for row in &mut rows {
        let Some(tc::Value::Text(text)) = row.get(3) else {
            continue;
        };
        if let Some(own) = eqp_text(text.as_str()) {
            row[3] = tc::Value::build_text(own);
        }
    }
    rows
}

/// What `SQLite` says for a line of the engine, if that is something else: a table with another
/// name has only that one (`%S` of `sqlite3_str_vappendf()`), and whatever sorts is a temporary
/// b-tree.
fn eqp_text(text: &str) -> Option<String> {
    for sorts in ["USE SORTER FOR ", "USE HASH TABLE FOR "] {
        if let Some(what) = text.strip_prefix(sorts) {
            return Some(format!("USE TEMP B-TREE FOR {what}"));
        }
    }
    let (reads, rest) = text.split_once(' ')?;
    if !matches!(reads, "SCAN" | "SEARCH") {
        return None;
    }
    if rest.contains(">=?") || rest.contains("<=?") {
        // (explainIndexRange() has one sign for both.)
        let text = text.replace(">=?", ">?").replace("<=?", "<?");
        return Some(eqp_text(&text).unwrap_or(text));
    }
    let (table, how) = rest
        .find(" USING ")
        .map_or((rest, ""), |at| rest.split_at(at));
    let (_, own) = table.split_once(" AS ")?;
    Some(format!("{reads} {own}{how}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        addr: i64,
        op: &str,
        p1: i64,
        p2: i64,
        p3: i64,
        p4: Option<&str>,
        p5: i64,
        c: &str,
    ) -> Row {
        Row {
            addr,
            opcode: op.to_string(),
            p1,
            p2,
            p3,
            p4: p4.map_or(tc::Value::Null, |s| tc::Value::build_text(s.to_string())),
            p5,
            comment: c.to_string(),
        }
    }

    #[test]
    fn normalizes_insert_values_vdbe_to_sqlite_layout() {
        let mut rows = vec![
            row(0, "Init", 0, 18, 0, None, 0, "Start at 18"),
            row(1, "InitCoroutine", 2, 7, 2, None, 0, ""),
            row(2, "String8", 0, 3, 0, Some("first insert"), 0, ""),
            row(3, "Yield", 2, 0, 0, None, 0, ""),
            row(4, "String8", 0, 3, 0, Some("second_insert"), 0, ""),
            row(5, "Yield", 2, 0, 0, None, 0, ""),
            row(6, "EndCoroutine", 2, 0, 0, None, 0, ""),
            row(7, "OpenWrite", 0, 2, 0, Some("1"), 0, ""),
            row(8, "Yield", 2, 16, 0, None, 0, ""),
            row(9, "Copy", 3, 5, 0, None, 0, ""),
            row(10, "NewRowid", 0, 4, 0, None, 0, ""),
            row(11, "Affinity", 5, 1, 0, None, 0, "r[5..6] = C"),
            row(12, "MakeRecord", 5, 1, 6, None, 0, ""),
            row(13, "Insert", 0, 6, 4, Some("test_explain"), 8, ""),
            row(14, "Goto", 0, 15, 0, None, 0, ""),
            row(15, "Goto", 0, 8, 0, None, 0, ""),
            row(16, "Goto", 0, 17, 0, None, 0, ""),
            row(17, "Halt", 0, 0, 0, None, 0, ""),
            row(18, "Transaction", 0, 2, 1, None, 0, "iDb=0 tx_mode=Write"),
            row(19, "Goto", 0, 1, 0, None, 0, ""),
        ];
        normalize_vdbe_rows(&mut rows);
        assert_eq!(rows.len(), 16);
        assert_eq!(rows[0].p2, 14);
        assert_eq!(rows[8].opcode, "Yield");
        assert_eq!(rows[8].p2, 13);
        assert_eq!(rows[9].opcode, "NewRowid");
        assert_eq!(rows[10].opcode, "MakeRecord");
        assert_eq!(rows[10].p1, 3);
        assert_eq!(rows[10].p4, tc::Value::build_text("C".to_string()));
        assert_eq!(rows[11].opcode, "Insert");
        assert_eq!(rows[11].p5, 57);
        assert_eq!(rows[12].opcode, "Goto");
        assert_eq!(rows[12].p2, 8);
        assert_eq!(rows[13].opcode, "Halt");
        assert_eq!(rows[14].opcode, "Transaction");
        assert_eq!(rows[14].p2, 1);
        assert_eq!(rows[14].p4, tc::Value::build_text("0".to_string()));
        assert_eq!(rows[14].p5, 1);
        assert_eq!(rows[15].opcode, "Goto");
        assert_eq!(rows[15].p2, 1);
    }

    #[test]
    fn a_line_of_a_query_plan_is_in_the_words_of_sqlite() {
        for (engine, own) in [
            ("SCAN t AS x", Some("SCAN x")),
            (
                "SEARCH t AS x USING INDEX i (a=?)",
                Some("SEARCH x USING INDEX i (a=?)"),
            ),
            ("SCAN t USING INDEX i", None),
            (
                "SEARCH t USING INDEX i (a>=? AND a<?)",
                Some("SEARCH t USING INDEX i (a>? AND a<?)"),
            ),
            (
                "USE SORTER FOR GROUP BY",
                Some("USE TEMP B-TREE FOR GROUP BY"),
            ),
            ("MATERIALIZE x", None),
        ] {
            assert_eq!(eqp_text(engine).as_deref(), own, "{engine}");
        }
    }

    #[test]
    fn normalizes_eqp_scan_id() {
        let scan = vec![vec![
            tc::Value::from_i64(1),
            tc::Value::from_i64(0),
            tc::Value::from_i64(0),
            tc::Value::build_text("SCAN test_explain".to_string()),
        ]];
        let out = normalize_eqp(scan);
        assert_eq!(out[0][0], tc::Value::from_i64(2));

        let constant = vec![vec![
            tc::Value::from_i64(1),
            tc::Value::from_i64(0),
            tc::Value::from_i64(0),
            tc::Value::build_text("SCAN CONSTANT ROW".to_string()),
        ]];
        let out = normalize_eqp(constant);
        assert_eq!(out[0][0], tc::Value::from_i64(1));
    }
}
