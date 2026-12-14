// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The single-compile declaration builder (issue #61).
//!
//! The C-ops compile pass walks the file once and records every declaration
//! it compiles ([`DeclRecorder`]). This module derives the declaration
//! artifacts the old declarations compiler used to produce — the unit's
//! [`DeclTable`], the `Rc<UserFunction>` hosts, the `Rc<ClassDecl>`s and the
//! hoisted lists — from those records, the AST and the per-declaration C-ops
//! artifacts, so `compile_with_functions` (the old compiler's second AST
//! walk) comes off the cold path.
//!
//! The contracts the records already fix (stage 1-2, `decl_oracle_tests`):
//!
//! * Record order **is** the unit table's order: nested declarations are
//!   recorded before the declaration that encloses them (`merge_child`), and
//!   the emitted `ZEND_DECLARE_*` operands index the unit table at exactly
//!   those positions (stage 2 verified the order against the old unit's
//!   tables on six oracle fixtures).
//! * A host's `code.decls` is its **own** table — the declarations nested in
//!   its body, sharing the unit table's `Rc`s — because `localize_decls`
//!   (`zend_execute.rs`) position-matches each op's declaration by
//!   `Rc::ptr_eq` against it. The main file's own table is the unit table
//!   itself.
//! * A closure's host name is `record.lc`: the synthesized `{closure:...}`
//!   name verbatim (exact case — it feeds runtime errors and reflection),
//!   while a named function's is `record.name` (declared case,
//!   namespace-prefixed).
use std::rc::Rc;

use crate::class::{AttributeInfo, ClassDecl};
use crate::func::UserFunction;
use crate::opcode::DeclTable;
use crate::zend_compile::{DeclRecorder, FnRecord};

/// One function-shaped record's built artifacts: the host the unit table
/// carries, and the host's own declaration table.
pub(crate) struct BuiltFn {
    /// The `Rc<UserFunction>` placed in the unit table at this record's
    /// position. Its `code` is a synthesized empty op array (the C-ops body
    /// is attached later, `attach_unit_op_arrays`/`attach_closure_body`);
    /// its `code.decls` is [`Self::own`].
    pub host: Rc<UserFunction>,
    /// The host's own table: the declarations nested in this host's body, in
    /// the order its body compiled them (children before parent, siblings in
    /// source order — the record order restricted to this body). Shares the
    /// unit table's `Rc`s, so `localize_decls` finds each one by
    /// `Rc::ptr_eq`. An empty table for a body with no nested declarations.
    pub own: Rc<DeclTable>,
}

/// Everything the builder derives from one file's [`DeclRecorder`]: the
/// `CompiledUnit`'s declaration side, in a `declare_hoisted`-compatible
/// envelope.
pub(crate) struct BuiltDecls {
    /// The unit's declaration table: every record in record order. Also the
    /// main op array's own table (`Rc::ptr_eq` — the old compiler's main
    /// context declared into the unit table itself).
    pub table: Rc<DeclTable>,
    /// `CompiledUnit::hoisted_functions`: unit-table indices of the
    /// top-level, unconditional function declarations, in table order.
    pub hoisted_functions: Vec<u32>,
    /// `CompiledUnit::hoisted_classes`: unit-table indices of the top-level
    /// early-bindable class declarations, in table order.
    pub hoisted_classes: Vec<u32>,
    /// Per [`DeclRecorder::functions`] record, in order: the built host and
    /// its own table.
    pub functions: Vec<BuiltFn>,
    /// Per [`DeclRecorder::classes`] record, in order: the built
    /// `ClassDecl` (the same `Rc`s the unit table carries — pointer identity
    /// is the inheritance cache's key).
    pub classes: Vec<Rc<ClassDecl>>,
}

/// The name a record's host carries: a named function's declared name
/// (case and namespace prefix kept), or — for a closure, whose `name` is
/// empty — its `lc`, the synthesized `{closure:...}` name verbatim.
pub(crate) fn host_name(record: &FnRecord) -> &[u8] {
    if record.name.is_empty() {
        &record.lc
    } else {
        &record.name
    }
}

/// The unit-table indices of the hoisted function declarations: the records
/// that are not nested, in table order. (`declare_hoisted` declares them
/// before the main code runs, C's early binding of top-level functions.)
pub(crate) fn hoisted_function_indices(recorder: &DeclRecorder) -> Vec<u32> {
    recorder
        .functions
        .iter()
        .enumerate()
        .filter(|(_, record)| !record.nested)
        .map(|(i, _)| i as u32)
        .collect()
}

/// Builds the unit's [`DeclTable`] from the records and the built
/// declarations.
///
/// Functions are placed in record order, asserting each record's `idx` (the
/// operand its emitted `ZEND_DECLARE_*` op carries) is its position — the
/// self-consistency the merge replaces the old-table matching with. Classes
/// carry no index (the old compiler assigned them positionally too) and are
/// placed in record order. The start maps are the records' `(start, index)`
/// pairs widened to the table's `(u32, u32)`.
pub(crate) fn place_table(
    recorder: &DeclRecorder,
    functions: &[Rc<UserFunction>],
    classes: &[Rc<ClassDecl>],
    const_attributes: &[Rc<Vec<AttributeInfo>>],
) -> Rc<DeclTable> {
    let table = Rc::new(DeclTable::default());
    assert_eq!(
        functions.len(),
        recorder.functions.len(),
        "one host per function record"
    );
    assert_eq!(
        classes.len(),
        recorder.classes.len(),
        "one ClassDecl per class record"
    );
    {
        let mut tf = table.functions.borrow_mut();
        for (record, host) in recorder.functions.iter().zip(functions) {
            if let Some(idx) = record.idx {
                assert_eq!(
                    idx as usize,
                    tf.len(),
                    "record {} ({}): emitted index {} is not its unit-table position {}",
                    tf.len(),
                    String::from_utf8_lossy(&record.lc),
                    idx,
                    tf.len()
                );
            }
            tf.push(host.clone());
        }
    }
    table.classes.borrow_mut().extend(classes.iter().cloned());
    table
        .const_attributes
        .borrow_mut()
        .extend(const_attributes.iter().cloned());
    table.closure_starts.borrow_mut().extend(
        recorder
            .closure_starts
            .iter()
            .map(|&(start, i)| (start, i as u32)),
    );
    table.anon_class_starts.borrow_mut().extend(
        recorder
            .anon_class_starts
            .iter()
            .map(|&(start, i)| (start, i as u32)),
    );
    table
}

/// Whether a built class declaration may be early bound
/// (`zend_do_early_binding`'s rule, replicated from
/// `compiler/decl.rs::can_early_bind`): an enum never is; a trait always is;
/// otherwise a class with no interfaces, no traits and no `__tostring`
/// method (whose `toString` conversion would need the parent bound first).
pub(crate) fn can_early_bind(decl: &ClassDecl) -> bool {
    if decl.kind == crate::class::ClassKind::Enum {
        return false;
    }
    if !decl.interfaces.is_empty() || !decl.traits.is_empty() {
        return false;
    }
    decl.kind == crate::class::ClassKind::Trait
        || !decl
            .methods
            .iter()
            .any(|m| m.name.as_bytes().eq_ignore_ascii_case(b"__tostring"))
}

/// The unit-table indices of the hoisted class declarations: the class
/// records that are not nested and whose built declaration may be early
/// bound, in table order (`ClassRecord::nested`'s documented rule: only a
/// top-level class can be hoisted and early bound).
pub(crate) fn hoisted_class_indices(recorder: &DeclRecorder, classes: &[Rc<ClassDecl>]) -> Vec<u32> {
    recorder
        .classes
        .iter()
        .zip(classes)
        .enumerate()
        .filter(|(_, (record, decl))| !record.nested && can_early_bind(decl))
        .map(|(i, _)| i as u32)
        .collect()
}

// The remaining pieces land in follow-up commits: the record-to-AST join and
// the own-table grouping (a scope-stack walk assigning each record to the
// innermost enclosing declaration body), the `Rc<UserFunction>` hosts, the
// `ClassDecl`s through `Compiler::build_class_decl` on a throwaway replay
// compiler, the static-variable and `const`-attribute sources, and the
// `build_unit_from_decls` entry point.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::func::CallShape;
    use crate::opcode::{Code, OpArray};
    use php_runtime::ZStr;

    fn dummy_host(name: &str) -> Rc<UserFunction> {
        Rc::new(UserFunction {
            name: ZStr::from(name),
            params: Vec::new(),
            required: 0,
            return_type: None,
            flags: 0,
            code: Code::new(OpArray::default()),
            line_start: 1,
            line_end: 1,
            doc_comment: None,
            statics: std::cell::RefCell::new(Vec::new()),
            uses: Vec::new(),
            class_name: None,
            attributes: Vec::new(),
            hook_prop: None,
            call_shape: CallShape::default(),
        })
    }

    fn fn_record(lc: &[u8], name: &[u8], idx: Option<u32>, nested: bool) -> FnRecord {
        FnRecord {
            lc: lc.to_vec(),
            name: name.to_vec(),
            line: 1,
            idx,
            uses: None,
            start: 0,
            nested,
        }
    }

    #[test]
    fn host_name_keeps_the_declared_name_and_takes_a_closure_s_lc() {
        let named = fn_record(b"ns\\f", b"ns\\f", None, false);
        assert_eq!(host_name(&named), b"ns\\f");
        // A closure: `name` empty, `lc` the synthesized name verbatim (exact
        // case — it feeds runtime errors and reflection).
        let closure = fn_record(b"{closure:#0fn()...}", b"", Some(0), true);
        assert_eq!(host_name(&closure), b"{closure:#0fn()...}");
    }

    #[test]
    fn table_follows_record_order_and_the_emitted_indices() {
        let recorder = DeclRecorder {
            functions: vec![
                fn_record(b"inner", b"inner", Some(0), true),
                fn_record(b"outer", b"outer", Some(1), true),
                fn_record(b"top", b"top", None, false),
            ],
            classes: Vec::new(),
            const_attributes: Vec::new(),
            closure_starts: vec![(10, 0), (20, 1)],
            anon_class_starts: vec![(30, 0)],
        };
        let hosts: Vec<Rc<UserFunction>> =
            (0..3).map(|i| dummy_host(&format!("h{i}"))).collect();
        let table = place_table(&recorder, &hosts, &[], &[]);
        let names: Vec<Vec<u8>> = table
            .functions
            .borrow()
            .iter()
            .map(|h| h.name.as_bytes().to_vec())
            .collect();
        assert_eq!(
            names,
            vec![b"h0".to_vec(), b"h1".to_vec(), b"h2".to_vec()]
        );
        assert_eq!(
            *table.closure_starts.borrow(),
            vec![(10, 0), (20, 1)]
        );
        assert_eq!(*table.anon_class_starts.borrow(), vec![(30, 0)]);
    }

    #[test]
    #[should_panic(expected = "is not its unit-table position")]
    fn a_misplaced_emitted_index_panics() {
        let recorder = DeclRecorder {
            functions: vec![
                fn_record(b"a", b"a", Some(3), true),
                fn_record(b"b", b"b", None, true),
            ],
            classes: Vec::new(),
            const_attributes: Vec::new(),
            closure_starts: Vec::new(),
            anon_class_starts: Vec::new(),
        };
        let hosts: Vec<Rc<UserFunction>> =
            (0..2).map(|i| dummy_host(&format!("h{i}"))).collect();
        let _ = place_table(&recorder, &hosts, &[], &[]);
    }

    #[test]
    fn hoisted_lists_take_the_unnested_records() {
        let recorder = DeclRecorder {
            functions: vec![
                fn_record(b"inner", b"inner", None, true),
                fn_record(b"top", b"top", None, false),
                fn_record(b"also_top", b"also_top", None, false),
            ],
            classes: Vec::new(),
            const_attributes: Vec::new(),
            closure_starts: Vec::new(),
            anon_class_starts: Vec::new(),
        };
        assert_eq!(hoisted_function_indices(&recorder), vec![1, 2]);
    }
}