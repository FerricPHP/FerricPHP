// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Functions and methods compiled when they are first called.
//!
//! php-src compiles every body of a file with the file. Most functions are
//! never called, so the body of one that cannot fail to compile, and has
//! nothing to report, stays the tree the parser made until something asks for
//! its op array ([`crate::bytecode_cache::body::OpArraySlot`], which makes
//! sure that nothing sees the function without it).
//!
//! What a compile substitutes depends on what is declared by then. A body
//! compiled late is told of the internal functions and constants alone, as
//! opcache's compiler is (`ZEND_COMPILE_IGNORE_OTHER_FILES`): the rest is
//! looked up when it runs, with the same result.

use crate::few::{Few, One};
use crate::func::UserFunction;
use crate::opcode::{DeclTable, ParamInfo};
use crate::types::TypeDecl;
use crate::zend_compile::ZendCompile;
use crate::zend_execute::OpArray;
use php_parser::ast::{
    ArgKind, ArgList, Callee, ClassMemberKind, ClassRef, Expr, ExprKind, FunctionDecl, InterpPart,
    MagicConst, MemberName, MethodDecl, Name, NewClass, Param, Program, Stmt, StmtKind, Type,
    TypeKind, VarName,
};
use php_runtime::ZStr;
use std::rc::Rc;

/// A function or method as it was parsed.
#[cfg_attr(debug_assertions, derive(Clone))]
enum Tree {
    Function(Box<FunctionDecl>),
    Method(Box<MethodDecl>),
}

/// A body to be compiled when it is asked for.
#[cfg_attr(debug_assertions, derive(Clone))]
pub(crate) struct Later {
    tree: Tree,
    /// What it is compiled in: its file's names, for a method its class's.
    env: Rc<ZendCompile>,
    /// The function's declaration, as its op array has it.
    params: Few<ParamInfo>,
    return_type: Option<One<TypeDecl>>,
    flags: u32,
    decls: Rc<DeclTable>,
    /// The function, whose static variables these are.
    statics_of: *const UserFunction,
}

impl std::fmt::Debug for Later {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Later")
    }
}

/// A body the compile of its file left out: its function, where its
/// declaration starts, and what to compile it in.
pub(crate) struct LeftOut {
    pub(crate) host: Rc<UserFunction>,
    pub(crate) start: u32,
    pub(crate) env: Rc<ZendCompile>,
}

/// Gives the functions of `left` their bodies out of `program`, which nobody
/// else needs any more.
pub(super) fn hand_over(program: &mut Program, mut left: Vec<LeftOut>) {
    if left.is_empty() {
        return;
    }
    let mut give = |start: u32, tree: &mut dyn FnMut() -> Tree| {
        let Some(at) = left.iter().position(|l| l.start == start) else {
            return;
        };
        let LeftOut { host, env, .. } = left.swap_remove(at);
        let later = Later {
            tree: tree(),
            env,
            params: host.params.clone(),
            return_type: host.return_type.clone(),
            flags: host.flags,
            decls: host.code.decls.clone(),
            statics_of: Rc::as_ptr(&host),
        };
        // (A build with debug assertions sees that it does compile.)
        #[cfg(debug_assertions)]
        drop(later.clone().compile());
        host.code.zend.leave(later);
    };
    for s in std::mem::take(&mut program.statements) {
        match s.kind {
            StmtKind::Function(d) => {
                let mut d = Some(d);
                let start = d.as_ref().map_or(0, |d| d.span.start);
                give(start, &mut || Tree::Function(d.take().expect("given once")));
            }
            StmtKind::Class(mut c) => {
                for m in std::mem::take(&mut c.members) {
                    if let ClassMemberKind::Method(d) = m.kind {
                        let start = d.span.start;
                        let mut d = Some(d);
                        give(start, &mut || {
                            Tree::Method(Box::new(d.take().expect("given once")))
                        });
                    }
                }
            }
            _ => {}
        }
    }
    debug_assert!(left.is_empty(), "a body left out was not found again");
}

impl Later {
    /// Compiles it.
    ///
    /// # Panics
    /// When it does not compile, which [`function_waits`] and
    /// [`method_waits`] rule out.
    pub(crate) fn compile(self) -> Box<OpArray> {
        // (Whatever is being compiled now, this is no part of it.)
        let _persist = crate::zend_opcode::PersistImmutableLiterals::new(false);
        let _optimizer = crate::zend_opt::ZendOptLevel::new(0);
        let _dce = crate::zend_compile::DceStatics::new(false);
        let _calls = crate::zend_compile::CallGraphPass::new(false);
        let _ = ZStr::begin_literal_generation();
        let _compiling = super::LiteralCompile;
        crate::zend_compile::reset_unsupported();
        let compiled = match &self.tree {
            Tree::Function(d) => self.env.method_env().compile_func_decl_body(d),
            Tree::Method(d) => self
                .env
                .compile_method(self.env.class_lc.as_deref().unwrap_or_default(), d),
        };
        let made = compiled.ok().and_then(|c| {
            let name = c.file.filename.clone()?;
            crate::zend_execute::build_op_array(c, &name, &mut Vec::new())
        });
        let mut oa = made.expect("a body that waits compiles");
        oa.decls = Some(self.decls);
        oa.statics_of = self.statics_of;
        oa.fn_flags = self.flags;
        let string;
        let returns = match (&self.return_type, &self.tree) {
            (None, Tree::Method(d)) if d.name.name.eq_ignore_ascii_case(b"__tostring") => {
                string = One::new(TypeDecl::simple(crate::types::mask::STRING));
                Some(&string)
            }
            (r, _) => r.as_ref(),
        };
        crate::zend_execute::attach_arg_info(&mut oa, &self.params, returns);
        oa
    }
}

/// Whether the compiler puts the value of a constant (a class's name and its
/// own) into the code, and one whose holders can be counted
/// (`debug_zval_dump()`): the code has it from its compile on.
pub(crate) type Held<'a> = &'a dyn Fn(&[u8], &[u8]) -> bool;

/// Whether the body of the function `d`, declared at the top level, can wait.
pub(crate) fn function_waits(d: &FunctionDecl, held: Held<'_>) -> bool {
    d.attributes.is_empty()
        && !d.by_ref
        && signature_waits(&d.params, d.return_type.as_ref(), false)
        && Body::of(held, d.return_type.as_ref(), d.is_generator, false).waits(&d.body)
}

/// Whether the body of the method `d` can wait.
pub(crate) fn method_waits(d: &MethodDecl, held: Held<'_>) -> bool {
    d.attributes.is_empty()
        && !d.by_ref
        && signature_waits(&d.params, d.return_type.as_ref(), true)
        && d.body.as_deref().is_some_and(|body| {
            Body::of(held, d.return_type.as_ref(), d.is_generator, true).waits(body)
        })
}

fn signature_waits(params: &[Param], returns: Option<&Type>, method: bool) -> bool {
    returns.is_none_or(type_waits)
        && params.iter().all(|p| {
            p.attributes.is_empty()
                && p.hooks.is_none()
                && (method || p.modifiers.is_empty())
                && !(p.variadic && (p.default.is_some() || !p.modifiers.is_empty()))
                && plain_variable(&p.name.name)
                && p.ty.as_ref().is_none_or(type_waits)
                && p.default.as_ref().is_none_or(default_waits)
        })
}

fn type_waits(t: &Type) -> bool {
    match &t.kind {
        TypeKind::Named(_) | TypeKind::Array | TypeKind::Callable | TypeKind::Static => true,
        TypeKind::Nullable(t) => type_waits(t),
        TypeKind::Union(_) | TypeKind::Intersection(_) => false,
    }
}

/// A default value that is written out.
fn default_waits(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::String(_) => true,
        ExprKind::Array { items, .. } => items.is_empty(),
        ExprKind::Const(n) => {
            let n = n.name.to_ascii_lowercase();
            matches!(n.as_slice(), b"null" | b"true" | b"false")
        }
        _ => false,
    }
}

/// A variable that is nothing but that: no auto-global, which its first use
/// in a script brings to life, and not `$http_response_header`, whose use is
/// deprecated.
fn plain_variable(name: &[u8]) -> bool {
    name != b"this"
        && name != b"GLOBALS"
        && name != b"http_response_header"
        && !(name.first() == Some(&b'_') && name.get(1).is_some_and(u8::is_ascii_uppercase))
}

/// How deep a body that waits goes: far less than the compiler's own limit.
const DEEP: u32 = 60;

/// Looks through a body for what the compiler would refuse, report or note
/// for its file. It knows what nearly all code consists of; for anything else
/// the body is compiled at once.
struct Body<'a> {
    held: Held<'a>,
    generator: bool,
    /// It is a method's: there is a class for `self`.
    method: bool,
    /// Whether `return;` and `return $x;` are right for the return type.
    returns_nothing: bool,
    returns_value: bool,
}

impl<'a> Body<'a> {
    fn of(held: Held<'a>, returns: Option<&Type>, generator: bool, method: bool) -> Body<'a> {
        let named = |n: &[u8]| {
            returns.is_some_and(
                |t| matches!(&t.kind, TypeKind::Named(x) if x.name.eq_ignore_ascii_case(n)),
            )
        };
        let (void, never) = (named(b"void"), named(b"never"));
        Body {
            held,
            generator,
            method,
            returns_nothing: generator || void || returns.is_none(),
            returns_value: generator || !(void || never),
        }
    }

    fn waits(&self, body: &[Stmt]) -> bool {
        self.stmts(body, 0)
    }

    fn stmts(&self, s: &[Stmt], deep: u32) -> bool {
        s.iter().all(|s| self.stmt(s, deep))
    }

    fn exprs(&self, e: &[Expr], deep: u32) -> bool {
        e.iter().all(|e| self.expr(e, deep))
    }

    fn stmt(&self, s: &Stmt, deep: u32) -> bool {
        if deep > DEEP {
            return false;
        }
        let deep = deep + 1;
        match &s.kind {
            StmtKind::Nop | StmtKind::InlineHtml(_) => true,
            // (The parser has seen that they are in a loop.)
            StmtKind::Break(None) | StmtKind::Continue(None) => true,
            StmtKind::Block(b) => self.stmts(b, deep),
            StmtKind::If {
                branches,
                else_branch,
            } => {
                branches
                    .iter()
                    .all(|b| self.expr(&b.cond, deep) && self.stmt(&b.body, deep))
                    && else_branch.as_ref().is_none_or(|s| self.stmt(s, deep))
            }
            StmtKind::While { cond, body } | StmtKind::DoWhile { body, cond } => {
                self.expr(cond, deep) && self.stmt(body, deep)
            }
            StmtKind::For {
                init,
                cond,
                step,
                body,
            } => {
                self.exprs(init, deep)
                    && self.exprs(cond, deep)
                    && self.exprs(step, deep)
                    && self.stmt(body, deep)
            }
            StmtKind::Foreach {
                subject,
                key,
                value,
                by_ref,
                body,
            } => {
                let variable = |e: &Expr| matches!(&e.kind, ExprKind::Var(VarName::Name(n)) if plain_variable(&n.name));
                !by_ref
                    && key.as_deref().is_none_or(variable)
                    && variable(value)
                    && self.expr(subject, deep)
                    && self.stmt(body, deep)
            }
            StmtKind::Switch { subject, cases } => {
                cases.iter().filter(|c| c.cond.is_none()).count() <= 1
                    && self.expr(subject, deep)
                    && cases.iter().all(|c| {
                        c.cond.as_ref().is_none_or(|e| self.expr(e, deep))
                            && self.stmts(&c.body, deep)
                    })
            }
            StmtKind::Return(None) => self.returns_nothing,
            StmtKind::Return(Some(e)) => self.returns_value && self.expr(e, deep),
            StmtKind::Echo(e) => self.exprs(e, deep),
            StmtKind::Expr(e) => self.expr(e, deep),
            StmtKind::Unset(e) => e.iter().all(|e| self.target(e, deep)),
            StmtKind::Try {
                body,
                catches,
                finally: None,
            } => {
                self.stmts(body, deep)
                    && catches.iter().all(|c| {
                        c.types.iter().all(class_name)
                            && c.var.as_ref().is_none_or(|v| plain_variable(&v.name))
                            && self.stmts(&c.body, deep)
                    })
            }
            _ => false,
        }
    }

    fn expr(&self, e: &Expr, deep: u32) -> bool {
        if deep > DEEP {
            return false;
        }
        let deep = deep + 1;
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::String(_) => true,
            ExprKind::Interpolated(parts) => parts.iter().all(|p| match p {
                InterpPart::Literal(..) => true,
                InterpPart::Expr { expr, .. } => self.expr(expr, deep),
            }),
            ExprKind::Array { items, .. } => items.iter().all(|i| {
                i.as_ref().is_some_and(|i| {
                    !i.unpack
                        && !i.by_ref
                        && i.key.as_ref().is_none_or(|k| {
                            !matches!(k.kind, ExprKind::Array { .. }) && self.expr(k, deep)
                        })
                        && self.expr(&i.value, deep)
                })
            }),
            ExprKind::Const(n) => !n.name.eq_ignore_ascii_case(b"__COMPILER_HALT_OFFSET__"),
            ExprKind::MagicConst(m) => !matches!(m, MagicConst::Property),
            ExprKind::ClassConst { class, name } => {
                let MemberName::Ident(name) = name else {
                    return false;
                };
                self.class(class)
                    && !matches!(&**class, ClassRef::Name(c) if (self.held)(&c.name, &name.name))
            }
            ExprKind::ClassName(class) => self.class(class),
            ExprKind::Var(VarName::Name(n)) => n.name[..] == *b"this" || plain_variable(&n.name),
            ExprKind::Dim {
                base,
                index: Some(index),
            } => self.expr(base, deep) && self.expr(index, deep),
            ExprKind::Prop { object, name, .. } => {
                self.expr(object, deep) && self.member(name, deep)
            }
            ExprKind::StaticProp { class, name, .. } => {
                self.class(class) && matches!(name, VarName::Name(_))
            }
            ExprKind::Call { callee, args } => {
                (match &**callee {
                    // (`assert()` keeps its text; these two have to do with
                    // the variables of the function.)
                    Callee::Name(n) => {
                        let last = n.name.rsplit(|&c| c == b'\\').next().unwrap_or_default();
                        ![&b"assert"[..], b"compact", b"extract"]
                            .iter()
                            .any(|f| last.eq_ignore_ascii_case(f))
                    }
                    Callee::Expr(e) => !literal(e) && self.expr(e, deep),
                }) && self.args(args, deep)
            }
            ExprKind::MethodCall {
                object, name, args, ..
            } => {
                !literal(object)
                    && self.expr(object, deep)
                    && matches!(name, MemberName::Ident(_))
                    && self.args(args, deep)
            }
            ExprKind::StaticCall { class, name, args } => {
                self.class(class) && matches!(name, MemberName::Ident(_)) && self.args(args, deep)
            }
            ExprKind::New { class, args } => {
                matches!(&**class, NewClass::Name(n) if self.class_or_self(n))
                    && self.args(args, deep)
            }
            ExprKind::Assign { target, value } | ExprKind::AssignOp { target, value, .. } => {
                self.target(target, deep) && self.expr(value, deep)
            }
            ExprKind::IncDec { var, .. } => self.target(var, deep),
            ExprKind::Binary { left, right, .. } => self.expr(left, deep) && self.expr(right, deep),
            ExprKind::Unary { expr, .. }
            | ExprKind::Cast { expr, .. }
            | ExprKind::Silence(expr)
            | ExprKind::Print(expr)
            | ExprKind::Empty(expr)
            | ExprKind::Throw(expr) => self.expr(expr, deep),
            ExprKind::Isset(e) => self.exprs(e, deep),
            ExprKind::Instanceof { expr, class } => {
                !literal(expr) && self.expr(expr, deep) && self.class(class)
            }
            ExprKind::Conditional {
                cond, then, else_, ..
            } => {
                self.expr(cond, deep)
                    && then.as_ref().is_none_or(|e| self.expr(e, deep))
                    && self.expr(else_, deep)
            }
            ExprKind::Yield { key, value } => {
                self.generator
                    && key.as_ref().is_none_or(|e| self.expr(e, deep))
                    && value.as_ref().is_none_or(|e| self.expr(e, deep))
            }
            ExprKind::YieldFrom(e) => self.generator && self.expr(e, deep),
            _ => false,
        }
    }

    /// What is assigned to: a variable, an element or a property of one.
    fn target(&self, e: &Expr, deep: u32) -> bool {
        if deep > DEEP {
            return false;
        }
        let deep = deep + 1;
        match &e.kind {
            ExprKind::Var(VarName::Name(n)) => plain_variable(&n.name),
            ExprKind::Dim { base, index } => {
                self.target(base, deep) && index.as_ref().is_none_or(|i| self.expr(i, deep))
            }
            ExprKind::Prop {
                object,
                name,
                nullsafe: false,
            } => {
                (matches!(&object.kind, ExprKind::Var(VarName::Name(n)) if n.name[..] == *b"this")
                    || self.target(object, deep))
                    && self.member(name, deep)
            }
            ExprKind::StaticProp { class, name, .. } => {
                self.class(class) && matches!(name, VarName::Name(_))
            }
            _ => false,
        }
    }

    fn member(&self, m: &MemberName, deep: u32) -> bool {
        match m {
            MemberName::Ident(_) => true,
            // (A constant one is converted as it compiles.)
            MemberName::Expr(e) => matches!(e.kind, ExprKind::Var(_)) && self.expr(e, deep),
        }
    }

    fn args(&self, args: &ArgList, deep: u32) -> bool {
        args.args.iter().all(|a| match &a.kind {
            ArgKind::Positional(e) => self.expr(e, deep),
            ArgKind::Unpack(e) => !literal(e) && self.expr(e, deep),
            _ => false,
        })
    }

    fn class(&self, c: &ClassRef) -> bool {
        matches!(c, ClassRef::Name(n) if self.class_or_self(n))
    }

    fn class_or_self(&self, n: &Name) -> bool {
        class_name(n) || self.method
    }
}

/// A class's name that is not `self`, `parent` or `static`.
fn class_name(n: &Name) -> bool {
    ![&b"self"[..], b"parent", b"static"]
        .iter()
        .any(|s| n.name.eq_ignore_ascii_case(s))
}

/// A value written out, of which much is refused.
fn literal(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::String(_)
            | ExprKind::Array { .. }
            | ExprKind::Const(_)
            | ExprKind::Interpolated(_)
    )
}
