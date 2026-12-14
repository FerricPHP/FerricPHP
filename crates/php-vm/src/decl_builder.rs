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
use std::cell::RefCell;
use std::rc::Rc;

use crate::ast;
use crate::class::{AttributeInfo, ClassDecl};
use crate::compiler::attrs::target;
use crate::compiler::decl::is_superglobal_or_globals;
use crate::compiler::{CResult, Compiler};
use crate::func::{self, flags, ClosureUse, UserFunction};
use crate::opcode::{Code, DeclTable, OpArray, ParamInfo};
use crate::types::mask;
use crate::zend_compile::{DeclRecorder, FnRecord};
use php_runtime::{Value, ZStr};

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
        .map(|(i, _)| u32::try_from(i).unwrap_or(u32::MAX))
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
            .map(|&(start, i)| (start, u32::try_from(i).unwrap_or(u32::MAX))),
    );
    table.anon_class_starts.borrow_mut().extend(
        recorder
            .anon_class_starts
            .iter()
            .map(|&(start, i)| (start, u32::try_from(i).unwrap_or(u32::MAX))),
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
pub(crate) fn hoisted_class_indices(
    recorder: &DeclRecorder,
    classes: &[Rc<ClassDecl>],
) -> Vec<u32> {
    recorder
        .classes
        .iter()
        .zip(classes)
        .enumerate()
        .filter(|(_, (record, decl))| !record.nested && can_early_bind(decl))
        .map(|(i, _)| u32::try_from(i).unwrap_or(u32::MAX))
        .collect()
}

/// The AST node a function-shaped record was compiled from. The join key is
/// the record's `start` (the declaration's first source byte) against the
/// node's first byte — confirmed at all three record sites in
/// `zend_compile.rs` (top-level and nested functions, closures and arrow
/// functions through `compile_lambda`). Methods are not records: their hosts
/// hang off [`ClassDecl::methods`].
pub(crate) enum FnAst<'a> {
    /// A top-level or nested `function` statement.
    Func(&'a ast::FunctionDecl),
    /// A `function (...) {...}` expression (possibly `static`).
    Closure(&'a ast::Closure),
    /// An `fn (...) => expr` (possibly `static`).
    Arrow(&'a ast::ArrowFn),
}

impl<'a> FnAst<'a> {
    pub(crate) fn params(&self) -> &'a [ast::Param] {
        match self {
            FnAst::Func(f) => &f.params,
            FnAst::Closure(c) => &c.params,
            FnAst::Arrow(a) => &a.params,
        }
    }

    pub(crate) fn by_ref(&self) -> bool {
        match self {
            FnAst::Func(f) => f.by_ref,
            FnAst::Closure(c) => c.by_ref,
            FnAst::Arrow(a) => a.by_ref,
        }
    }

    pub(crate) fn return_type(&self) -> Option<&'a ast::Type> {
        match self {
            FnAst::Func(f) => f.return_type.as_ref(),
            FnAst::Closure(c) => c.return_type.as_ref(),
            FnAst::Arrow(a) => a.return_type.as_ref(),
        }
    }

    pub(crate) fn is_generator(&self) -> bool {
        match self {
            FnAst::Func(f) => f.is_generator,
            FnAst::Closure(c) => c.is_generator,
            FnAst::Arrow(a) => a.is_generator,
        }
    }

    /// `static` closures and arrow functions. A `FunctionDecl` has no
    /// `is_static`: only expressions can be `static`.
    pub(crate) fn is_static(&self) -> bool {
        match self {
            FnAst::Func(_) => false,
            FnAst::Closure(c) => c.is_static,
            FnAst::Arrow(a) => a.is_static,
        }
    }

    pub(crate) fn attributes(&self) -> &'a ast::Attributes {
        match self {
            FnAst::Func(f) => &f.attributes,
            FnAst::Closure(c) => &c.attributes,
            FnAst::Arrow(a) => &a.attributes,
        }
    }

    pub(crate) fn doc_comment(&self) -> Option<&'a [u8]> {
        match self {
            FnAst::Func(f) => f.doc_comment.as_deref(),
            FnAst::Closure(c) => c.doc_comment.as_deref(),
            FnAst::Arrow(a) => a.doc_comment.as_deref(),
        }
    }

    /// The declaration's first line (the `function`/`fn`/`static` keyword's).
    pub(crate) fn line_start(&self) -> u32 {
        match self {
            FnAst::Func(f) => f.span.line,
            FnAst::Closure(c) => c.span.line,
            FnAst::Arrow(a) => a.span.line,
        }
    }

    /// The line of the declaration's closing brace.
    pub(crate) fn line_end(&self) -> u32 {
        match self {
            FnAst::Func(f) => f.end_line,
            FnAst::Closure(c) => c.end_line,
            FnAst::Arrow(a) => a.end_line,
        }
    }
}

/// Builds one function record's [`UserFunction`] host: the metadata the old
/// declarations compiler's `compile_body` derived from the AST (attributes,
/// parameters, uses, return type, flags, doc comment, lines), over a
/// synthesized empty op array whose `decls` is the host's own table (the
/// declarations nested in its body — the C-ops pass attaches the body later,
/// `attach_unit_op_arrays`/`attach_closure_body`, and sets the code's zend
/// side without touching `code.data`).
///
/// `compiler` is the record's throwaway replay compiler (its namespace and
/// uses decide attribute-argument name resolution and constant folding);
/// `class_name` is the enclosing class's name for a declaration inside a
/// method (closures and arrow functions in method bodies keep it, as the old
/// compiler's `current_class()` did).
///
/// Compile *errors* are replicated (the C-ops pass compiles the same body and
/// would report them anyway — the builder only ever sees records the pass
/// accepted, so these asserts document the invariant); the 8192 deprecation
/// *warnings* are not: stage 4-5 replicates them at the C-ops pass's own
/// sites, and a second copy here would double-report.
#[allow(clippy::too_many_lines)]
pub(crate) fn build_fn_host(
    record: &FnRecord,
    node: &FnAst<'_>,
    own: Rc<DeclTable>,
    class_name: Option<&ZStr>,
    compiler: &mut Compiler<'_>,
) -> CResult<Rc<UserFunction>> {
    let line_start = node.line_start();
    // Attributes first (`zend_compile_func_decl`). The owner names closures
    // in the attributes' arguments only, and a record is never a method
    // (whose owner is `Class::m()`): a named function's owner is its own
    // declared name.
    let owner = match node {
        FnAst::Func(_) if !node.attributes().is_empty() => {
            Some(format!("{}()", String::from_utf8_lossy(&record.name)))
        }
        _ => None,
    };
    let saved_owner = std::mem::replace(&mut compiler.attr_owner, owner);
    let attributes = compiler.attributes_at(node.attributes(), Some(line_start));
    compiler.attr_owner = saved_owner;
    let attributes = attributes?;
    compiler.validate_attributes(&attributes, target::FUNCTION, 0, None, false)?;
    let has = |n: &[u8]| attributes.iter().any(|a| a.name.eq_ignore_ascii_case(n));
    // `#[\NoDiscard]` on a void/never declaration (the method/closure wording
    // follows the old compiler's `current_class()` check).
    if has(b"NoDiscard") {
        if let Some(rt) = node.return_type() {
            if let ast::TypeKind::Named(n) = &rt.kind {
                let what = if class_name.is_some() {
                    "method"
                } else {
                    "function"
                };
                if n.name.eq_ignore_ascii_case(b"void") {
                    return compiler.err(
                        format!("A void {what} does not return a value, but #[\\NoDiscard] requires a return value"),
                        line_start,
                    );
                }
                if n.name.eq_ignore_ascii_case(b"never") {
                    return compiler.err(
                        format!("A never returning {what} does not return a value, but #[\\NoDiscard] requires a return value"),
                        line_start,
                    );
                }
            }
        }
    }
    // Parameters occupy the first CVs; the builder allocates none, so the
    // CV bookkeeping (`bound_cvs`, `note_cv_write`, `scalar_params`) of the
    // old loop has nothing to do here.
    let params_ast = node.params();
    let mut params = Vec::with_capacity(params_ast.len());
    // Required count: up to the last required parameter.
    let mut required = 0u32;
    for (i, p) in params_ast.iter().enumerate() {
        if p.default.is_none() && !p.variadic {
            required = u32::try_from(i + 1).unwrap_or(0);
        }
    }
    for p in params_ast {
        if *p.name.name == *b"this" {
            return compiler.err("Cannot use $this as parameter", p.span.line);
        }
        if params
            .iter()
            .any(|q: &ParamInfo| q.name.as_bytes() == p.name.name.as_ref())
        {
            return compiler.err(
                format!("Redefinition of parameter ${}", p.name.as_str_lossy()),
                p.span.line,
            );
        }
        if is_superglobal_or_globals(&p.name.name) && *p.name.name != *b"GLOBALS" {
            return compiler.err(
                format!(
                    "Cannot re-assign auto-global variable ${}",
                    p.name.as_str_lossy()
                ),
                p.span.line,
            );
        }
        let mut ty = match &p.ty {
            Some(t) => Some(compiler.resolve_type(t)?),
            None => None,
        };
        // `zend_compile_params` compiles the default without constant
        // substitution.
        let saved_subst = std::mem::replace(&mut compiler.no_const_subst, true);
        let folded_default = p.default.as_ref().and_then(|d| compiler.try_fold(d));
        compiler.no_const_subst = saved_subst;
        // Implicit nullable (`Type $p = null`): the mask mutation stays (the
        // host's type is what reflection and the argument check see); the
        // 8192 deprecation warning is the C-ops pass's to report.
        if let (Some(t), Some(true)) = (&mut ty, folded_default.as_ref().map(Value::is_null)) {
            if p.modifiers.is_empty() && p.hooks.is_none() && !t.allows_null() && !t.is_mixed() {
                if t.mask & mask::VOID != 0 {
                    return compiler.err("Void can only be used as a standalone type", p.span.line);
                }
                if t.mask & mask::NEVER != 0 {
                    return compiler
                        .err("never can only be used as a standalone type", p.span.line);
                }
                t.mask |= mask::NULL;
                t.pure_intersection = false;
            }
        }
        if let Some(t) = &ty {
            if t.mask & mask::VOID != 0 {
                return compiler.err("void cannot be used as a parameter type", p.span.line);
            }
            if t.mask & mask::NEVER != 0 {
                return compiler.err("never cannot be used as a parameter type", p.span.line);
            }
            if let Some(value) = &folded_default {
                if !t.accepts_default(value) {
                    return compiler.err(
                        format!(
                            "Cannot use {} as default value for parameter ${} of type {}",
                            value.type_name(),
                            p.name.as_str_lossy(),
                            t.to_php_string()
                        ),
                        p.span.line,
                    );
                }
            }
        }
        if p.variadic && p.default.is_some() {
            return compiler.err(
                "Variadic parameter cannot have a default value",
                p.span.line,
            );
        }
        // Promotion is a constructor's: a record is never one (methods are
        // not records), so a promoted parameter here is the old loop's
        // outside-a-constructor error.
        if !p.modifiers.is_empty() || p.hooks.is_some() {
            return compiler.err(
                "Cannot declare promoted property outside a constructor",
                p.span.line,
            );
        }
        // `zend_compile_params` sets `CG(zend_lineno)` to the parameter's
        // line first: its AST node's, that of its first child (the type,
        // else the variable).
        let param_line = p.ty.as_ref().map_or(p.name.span.line, |t| t.span.line);
        let attrs = compiler.attributes_at(&p.attributes, Some(param_line))?;
        compiler.validate_attributes(&attrs, target::PARAMETER, 0, None, false)?;
        let default_expr = match &p.default {
            Some(d) => {
                compiler.check_const_expr(d, true)?;
                let saved_subst = std::mem::replace(&mut compiler.no_const_subst, true);
                let saved_pd = std::mem::replace(&mut compiler.in_param_default, true);
                let r = compiler.const_expr(d);
                compiler.in_param_default = saved_pd;
                compiler.no_const_subst = saved_subst;
                Some(r?)
            }
            None => None,
        };
        params.push(ParamInfo {
            name: ZStr::from(p.name.name.as_ref()),
            by_ref: p.by_ref,
            variadic: p.variadic,
            ty,
            has_default: p.default.is_some(),
            default_text: p.default.as_ref().map(|d| compiler.const_expr_text(d)),
            promote: 0,
            sensitive: attrs
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(b"SensitiveParameter")),
            default_expr,
            doc_comment: p.doc_comment.as_deref().map(ZStr::from),
            attributes: attrs,
        });
    }
    // Closure uses after params: the record's `uses` (the `ZEND_BIND_LEXICAL`
    // operands the C-ops pass emitted, in binding order) with the CVs the old
    // compiler's numbering gives them — params are CVs `0..nparams`, and the
    // use loop allocates the rest in order. A PHP fatal (duplicate use names,
    // use of a param name) guarantees every lookup is new, so the arithmetic
    // is exact. `parent_cv` stays 0: only the old compiler's own passes read
    // it; the C-ops body reads the parent CV from the op's operand.
    let nparams = u32::try_from(params.len()).unwrap_or(u32::MAX);
    let uses: Vec<ClosureUse> = record
        .uses
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, (name, by_ref, implicit))| ClosureUse {
            name: ZStr::from(name.as_slice()),
            by_ref: *by_ref,
            parent_cv: 0,
            cv: nparams + u32::try_from(i).unwrap_or(u32::MAX),
            implicit: *implicit,
        })
        .collect();
    let return_type = match node.return_type() {
        Some(t) => Some(compiler.resolve_type(t)?),
        None => None,
    };
    if let Some(rt) = &return_type {
        if node.is_generator() {
            let ok = rt.mask & (mask::OBJECT | mask::ITERABLE) != 0
                || rt.is_mixed()
                || rt.classes.iter().any(|c| {
                    let l = c.to_ascii_lowercase();
                    matches!(l.as_bytes(), b"traversable" | b"iterator" | b"generator")
                });
            if !ok {
                return compiler.err(
                    format!(
                        "Generator return type must be a supertype of Generator, {} given",
                        rt.to_php_string()
                    ),
                    node.return_type().map_or(line_start, |t| t.span.line),
                );
            }
        }
    }
    let mut fl = 0;
    if !matches!(node, FnAst::Func(_)) {
        fl |= flags::CLOSURE;
    }
    if matches!(node, FnAst::Arrow(_)) {
        fl |= flags::ARROW;
    }
    if node.is_generator() {
        fl |= flags::GENERATOR;
    }
    if node.by_ref() {
        fl |= flags::RETURN_REF;
    }
    if node.is_static() {
        fl |= flags::STATIC;
    }
    if params.last().is_some_and(|p: &ParamInfo| p.variadic) {
        fl |= flags::VARIADIC;
    }
    if has(b"Deprecated") {
        fl |= flags::DEPRECATED;
    }
    if has(b"NoDiscard") {
        fl |= flags::NODISCARD;
    }
    Ok(Rc::new(UserFunction {
        name: ZStr::from(host_name(record)),
        params,
        required,
        return_type,
        flags: fl,
        code: Code::new(OpArray {
            decls: own,
            ..Default::default()
        }),
        line_start,
        line_end: node.line_end(),
        doc_comment: node.doc_comment().map(ZStr::from),
        statics: RefCell::new(Vec::new()),
        uses,
        class_name: class_name.cloned(),
        attributes,
        hook_prop: None,
        call_shape: func::CallShape::default(),
    }))
}

// The remaining pieces land in follow-up commits: the record-to-AST join and
// the own-table grouping (a scope-stack walk assigning each record to the
// innermost enclosing declaration body), the `ClassDecl`s through
// `Compiler::build_class_decl` on a throwaway replay compiler, the
// `const`-attribute source, and the `build_unit_from_decls` entry point.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::CompileOptions;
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
        let hosts: Vec<Rc<UserFunction>> = (0..3).map(|i| dummy_host(&format!("h{i}"))).collect();
        let table = place_table(&recorder, &hosts, &[], &[]);
        let names: Vec<Vec<u8>> = table
            .functions
            .borrow()
            .iter()
            .map(|h| h.name.as_bytes().to_vec())
            .collect();
        assert_eq!(names, vec![b"h0".to_vec(), b"h1".to_vec(), b"h2".to_vec()]);
        assert_eq!(*table.closure_starts.borrow(), vec![(10, 0), (20, 1)]);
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
        let hosts: Vec<Rc<UserFunction>> = (0..2).map(|i| dummy_host(&format!("h{i}"))).collect();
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

    // -- `build_fn_host` over real ASTs ----------------------------------

    /// Parses `src` and replays it into the throwaway compiler the builder
    /// uses for name resolution and constant folding.
    fn replay(src: &str) -> (ast::Program, Compiler<'static>) {
        let program = php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default())
            .expect("parses");
        let compiler = Compiler::start_decl_replay(
            &program,
            Rc::from(src.as_bytes()),
            CompileOptions {
                filename: "t.php".into(),
                ..CompileOptions::default()
            },
        );
        (program, compiler)
    }

    /// The first top-level `function` statement's declaration.
    fn first_func(program: &ast::Program) -> &ast::FunctionDecl {
        for s in &program.statements {
            if let ast::StmtKind::Function(f) = &s.kind {
                return f;
            }
        }
        panic!("no function statement");
    }

    fn empty_table() -> Rc<DeclTable> {
        Rc::new(DeclTable::default())
    }

    #[test]
    fn fn_host_carries_params_types_defaults_and_lines() {
        let src = "<?php\n/** doc */\nfunction f(int $a, string $b = 'x', ...$rest) {}\n";
        let (program, mut c) = replay(src);
        let rec = fn_record(b"f", b"f", None, false);
        let host = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            empty_table(),
            None,
            &mut c,
        )
        .expect("builds");
        assert_eq!(host.name.as_bytes(), b"f");
        assert_eq!(host.required, 1);
        assert_eq!(host.params.len(), 3);
        assert_eq!(host.params[0].name.as_bytes(), b"a");
        let ty = host.params[0].ty.as_ref().expect("typed");
        assert_eq!(ty.to_php_string(), "int");
        assert!(host.params[1].has_default);
        assert_eq!(host.params[1].default_text.as_deref(), Some("'x'"));
        assert!(host.params[2].variadic);
        assert!(host.flags & flags::VARIADIC != 0);
        assert_eq!(
            host.doc_comment.as_ref().map(ZStr::as_bytes),
            Some(&b"/** doc */"[..]),
            "the doc comment as written, delimiters included"
        );
        // Lines come from the AST node: the `function` keyword's line and the
        // closing brace's.
        assert_eq!(host.line_start, 3);
        assert!(host.line_end >= host.line_start);
        // An empty op array over its own (empty) table.
        let own = empty_table();
        let host2 = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            own.clone(),
            None,
            &mut c,
        )
        .expect("builds");
        let table = &host2.code.decls;
        assert!(Rc::ptr_eq(table, &own), "the own table is the code's decls");
        assert!(table.functions.borrow().is_empty());
    }

    #[test]
    fn closure_host_flags_uses_and_static() {
        // A `static function ($a) use (&$g, $h): void {...}` bound to a
        // variable — the AST node is `ExprKind::Closure`.
        let src = "<?php\n$g = 1; $h = 2;\n$c = static function ($a) use (&$g, $h) {};\n";
        let (program, mut c) = replay(src);
        let closure = match &program.statements[2].kind {
            ast::StmtKind::Expr(ast::Expr {
                kind: ast::ExprKind::Assign { value, .. },
                ..
            }) => match &value.kind {
                ast::ExprKind::Closure(cl) => cl,
                _ => panic!("not a closure"),
            },
            _ => panic!("not an assignment"),
        };
        let rec = FnRecord {
            lc: b"{closure:#02f()...}".to_vec(),
            name: Vec::new(),
            line: 3,
            idx: Some(0),
            uses: Some(vec![
                (b"g".to_vec(), true, false),
                (b"h".to_vec(), false, true),
            ]),
            start: 0,
            nested: false,
        };
        let host = build_fn_host(&rec, &FnAst::Closure(closure), empty_table(), None, &mut c)
            .expect("builds");
        assert_eq!(
            host.name.as_bytes(),
            b"{closure:#02f()...}",
            "the record's synthesized name, verbatim"
        );
        assert!(host.flags & flags::CLOSURE != 0);
        assert!(host.flags & flags::STATIC != 0, "static closure");
        assert_eq!(host.params.len(), 1);
        // CVs continue after the params, in use order; the flags per use.
        let uses: Vec<(&[u8], bool, u32, bool)> = host
            .uses
            .iter()
            .map(|u| (u.name.as_bytes(), u.by_ref, u.cv, u.implicit))
            .collect();
        assert_eq!(
            uses,
            vec![
                (b"g".as_slice(), true, 1, false),
                (b"h".as_slice(), false, 2, true)
            ]
        );
    }

    #[test]
    fn arrow_host_carries_the_arrow_flag() {
        let src = "<?php\n$a = 1;\n$f = fn($x) => $x + $a;\n";
        let (program, mut c) = replay(src);
        let arrow = match &program.statements[1].kind {
            ast::StmtKind::Expr(ast::Expr {
                kind: ast::ExprKind::Assign { value, .. },
                ..
            }) => match &value.kind {
                ast::ExprKind::ArrowFn(a) => a,
                _ => panic!("not an arrow fn"),
            },
            _ => panic!("not an assignment"),
        };
        let rec = fn_record(b"", b"", Some(0), true);
        let host =
            build_fn_host(&rec, &FnAst::Arrow(arrow), empty_table(), None, &mut c).expect("builds");
        assert!(host.flags & flags::CLOSURE != 0);
        assert!(host.flags & flags::ARROW != 0);
        assert!(host.flags & flags::CLOSURE != 0 && host.flags & flags::ARROW != 0);
    }

    #[test]
    fn implicit_nullable_default_widens_the_param_type() {
        let src = "<?php\nfunction f(string $s = null) {}\n";
        let (program, mut c) = replay(src);
        let rec = fn_record(b"f", b"f", None, false);
        let host = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            empty_table(),
            None,
            &mut c,
        )
        .expect("builds");
        let ty = host.params[0].ty.as_ref().expect("typed");
        assert!(ty.allows_null(), "Type $s = null widens to ?Type");
        assert!(!ty.pure_intersection);
    }

    #[test]
    fn generator_return_type_must_admit_generator() {
        let src = "<?php\nfunction f(): int { yield 1; }\n";
        let (program, mut c) = replay(src);
        let rec = fn_record(b"f", b"f", None, false);
        let e = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            empty_table(),
            None,
            &mut c,
        )
        .expect_err("int is not a supertype of Generator");
        assert!(
            e.message
                .contains("Generator return type must be a supertype"),
            "{}",
            e.message
        );
        // The return type's line (the function is on line 2 after `<?php`).
        assert_eq!(e.line, 2);
    }

    #[test]
    fn parameter_errors_are_replicated() {
        // `void` as a parameter type slips past the parser's validation; the
        // builder's loop catches it (as the old compiler's did).
        let src = "<?php\nfunction f(void $x) {}\n";
        let (program, mut c) = replay(src);
        let rec = fn_record(b"f", b"f", None, false);
        let e = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            empty_table(),
            None,
            &mut c,
        )
        .expect_err("void param");
        assert!(
            e.message
                .contains("void cannot be used as a parameter type"),
            "{}",
            e.message
        );
        assert_eq!(e.line, 2);

        // A default the declared type does not admit.
        let src = "<?php\nfunction f(int $x = 's') {}\n";
        let (program, mut c) = replay(src);
        let rec = fn_record(b"f", b"f", None, false);
        let e = build_fn_host(
            &rec,
            &FnAst::Func(first_func(&program)),
            empty_table(),
            None,
            &mut c,
        )
        .expect_err("bad default");
        assert!(
            e.message
                .contains("Cannot use string as default value for parameter $x of type int"),
            "{}",
            e.message
        );

        // The rest (`$this`, auto-globals, duplicate names, variadic with a
        // default, promoted parameters, standalone void/never) the parser
        // rejects before any compiler sees them — the builder's copies are
        // defensive; the C-ops pass never hands it such a record.
    }
}
