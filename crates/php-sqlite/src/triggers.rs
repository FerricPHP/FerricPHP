// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Triggers while `PRAGMA recursive_triggers` is on.
//!
//! The engine never fires a trigger from within itself, and REPLACE removes
//! rows without firing their delete triggers. With the pragma on both have to
//! happen, so a statement for which that can make a difference is refused.

use crate::dialect::{self, Rules};
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{
    InsertBody, RefAct, ResolveType, Set, Stmt, TriggerCmd, TriggerEvent, Upsert, UpsertDo,
};
use turso_core::schema::Trigger;
use turso_core::{LimboError, NamespaceId};

/// What is done to a table.
#[derive(Clone, PartialEq)]
enum Write {
    Insert,
    /// Of these columns, if they are known.
    Update(Option<Vec<String>>),
    Delete,
}

/// A foreign key: its table, the one it names, and what happens to rows of
/// the first when one of the other is deleted or updated.
type Key = (String, String, Option<Write>, Option<Write>);

#[derive(Default)]
struct Schemas {
    triggers: Vec<Arc<Trigger>>,
    keys: Vec<Key>,
    /// Tables with a constraint `ON CONFLICT REPLACE`.
    replacing: Vec<String>,
    running: Vec<usize>,
    /// Triggers that can't fire themselves.
    done: Vec<usize>,
    /// Writes of foreign keys, with what was running.
    seen: Vec<(String, Write, Vec<usize>)>,
}

fn updates(sets: &[Set]) -> Write {
    let names = sets.iter().flat_map(|s| &s.col_names);
    Write::Update(Some(names.map(|n| n.as_str().to_string()).collect()))
}

/// The updates of `ON CONFLICT ... DO UPDATE`.
fn upserts(mut upsert: Option<&Upsert>) -> Vec<Write> {
    let mut all = Vec::new();
    while let Some(one) = upsert {
        if let UpsertDo::Set { sets, .. } = &one.do_clause {
            all.push(updates(sets));
        }
        upsert = one.next.as_deref();
    }
    all
}

fn replaces(conflict: Option<ResolveType>) -> bool {
    conflict == Some(ResolveType::Replace)
}

/// Fails for a statement the engine would run in another way than `SQLite`.
pub(crate) fn check(stmt: &Stmt, rules: &Rules) -> tc::Result<()> {
    let (table, writes, replace) = match stmt {
        Stmt::Insert {
            tbl_name,
            or_conflict,
            body,
            ..
        } => {
            let mut writes = vec![Write::Insert];
            if let InsertBody::Select(_, upsert) = body {
                writes.extend(upserts(upsert.as_deref()));
            }
            (tbl_name, writes, replaces(*or_conflict))
        }
        Stmt::Update(u) => (&u.tbl_name, vec![updates(&u.sets)], replaces(u.or_conflict)),
        Stmt::Delete { tbl_name, .. } => (tbl_name, vec![Write::Delete], false),
        _ => return Ok(()),
    };
    let Some(mut schemas) = Schemas::of(rules) else {
        return Ok(());
    };
    for write in writes {
        schemas.write(table.name.as_str(), &write, replace)?;
    }
    Ok(())
}

impl Schemas {
    fn of(rules: &Rules) -> Option<Self> {
        let conn = rules.connection()?;
        let mut all = Schemas::default();
        dialect::find_all(&conn, None, |id, _| {
            conn.with_schema(id, |schema| {
                all.triggers
                    .extend(schema.triggers(NamespaceId::ROOT).map(Arc::clone));
                for table in schema.tables(NamespaceId::ROOT).filter_map(|t| t.btree()) {
                    let name = || table.name.as_str().to_string();
                    if replaces(table.rowid_alias_conflict_clause)
                        || table
                            .unique_sets
                            .iter()
                            .any(|u| replaces(u.conflict_clause))
                    {
                        all.replacing.push(name());
                    }
                    for key in &table.foreign_keys {
                        let act = |act: &RefAct, cascade: Write| match act {
                            RefAct::Cascade => Some(cascade),
                            RefAct::SetNull | RefAct::SetDefault => Some(Write::Update(None)),
                            _ => None,
                        };
                        all.keys.push((
                            name(),
                            key.parent_table.as_str().to_string(),
                            act(&key.on_delete, Write::Delete),
                            act(&key.on_update, Write::Update(None)),
                        ));
                    }
                }
            });
            None::<()>
        });
        (!all.triggers.is_empty()).then_some(all)
    }

    /// The triggers a write fires.
    fn fired(&self, table: &str, write: &Write) -> Vec<usize> {
        let fires = |event: &TriggerEvent| match (event, write) {
            (TriggerEvent::Insert, Write::Insert)
            | (TriggerEvent::Delete, Write::Delete)
            | (TriggerEvent::Update, Write::Update(_))
            | (TriggerEvent::UpdateOf(_), Write::Update(None)) => true,
            (TriggerEvent::UpdateOf(of), Write::Update(Some(columns))) => of
                .iter()
                .any(|n| columns.iter().any(|c| c.eq_ignore_ascii_case(n.as_str()))),
            _ => false,
        };
        let all = self.triggers.iter().enumerate();
        all.filter(|(_, t)| t.table_name.eq_ignore_ascii_case(table) && fires(&t.event))
            .map(|(i, _)| i)
            .collect()
    }

    fn write(&mut self, table: &str, write: &Write, replace: bool) -> tc::Result<()> {
        let own = |t: &String| t.eq_ignore_ascii_case(table);
        let replace = *write != Write::Delete && (replace || self.replacing.iter().any(own));
        if replace && !self.fired(table, &Write::Delete).is_empty() {
            return Err(LimboError::ParseError(format!(
                "REPLACE does not fire the delete triggers of {table}, as recursive_triggers wants"
            )));
        }
        for i in self.fired(table, write) {
            if self.running.contains(&i) {
                return Err(LimboError::ParseError(format!(
                    "trigger {} can fire itself, which is not supported",
                    self.triggers[i].name
                )));
            }
            if self.done.contains(&i) {
                continue;
            }
            self.running.push(i);
            let trigger = Arc::clone(&self.triggers[i]);
            for command in &trigger.commands {
                match command {
                    TriggerCmd::Insert {
                        or_conflict,
                        tbl_name,
                        upsert,
                        ..
                    } => {
                        let replace = replaces(*or_conflict);
                        self.write(tbl_name.as_str(), &Write::Insert, replace)?;
                        for update in upserts(upsert.as_deref()) {
                            self.write(tbl_name.as_str(), &update, replace)?;
                        }
                    }
                    TriggerCmd::Update {
                        or_conflict,
                        tbl_name,
                        sets,
                        ..
                    } => self.write(tbl_name.as_str(), &updates(sets), replaces(*or_conflict))?,
                    TriggerCmd::Delete { tbl_name, .. } => {
                        self.write(tbl_name.as_str(), &Write::Delete, false)?;
                    }
                    TriggerCmd::Select(_) => {}
                }
            }
            self.running.pop();
            self.done.push(i);
        }
        // What foreign keys do then, also for a row REPLACE removes.
        for (child, parent, deleted, updated) in self.keys.clone() {
            if !parent.eq_ignore_ascii_case(table) {
                continue;
            }
            let updated = updated.filter(|_| matches!(write, Write::Update(_)));
            let deleted = deleted.filter(|_| replace || *write == Write::Delete);
            for then in [deleted, updated].into_iter().flatten() {
                let known = (child.clone(), then, self.running.clone());
                if !self.seen.contains(&known) {
                    self.seen.push(known.clone());
                    self.write(&known.0, &known.1, false)?;
                }
            }
        }
        Ok(())
    }
}
