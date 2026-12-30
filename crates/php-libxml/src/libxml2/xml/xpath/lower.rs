// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The parser's expression tree made into the form the evaluator takes:
//! a location path becomes one list of steps, the names of the core
//! functions are looked up, and `//` steps are merged into the step after
//! them. It runs once per compiled expression.

use crate::libxml2::xml::xpath::ast::{
    Axis, BinaryOp, Expr, NodeTest, Path, PathStart, Step, Walk,
};
use crate::libxml2::xml::xpath::functions::CoreFn;

/// Deeper levels are left as the parser made them: the evaluator, which
/// counts at least as many, stops with "Recursion limit exceeded" before it
/// comes to them.
const MAX_DEPTH: u32 = 1000;

/// Lower a parsed expression.
pub fn lower(expr: Expr) -> Expr {
    lower_at(expr, 0)
}

fn lower_all(exprs: Vec<Expr>, depth: u32) -> Vec<Expr> {
    exprs.into_iter().map(|e| lower_at(e, depth)).collect()
}

fn lower_box(expr: Expr, depth: u32) -> Box<Expr> {
    Box::new(lower_at(expr, depth))
}

fn lower_at(expr: Expr, depth: u32) -> Expr {
    if depth > MAX_DEPTH {
        return expr;
    }
    let next = depth + 1;
    match expr {
        Expr::Step(_) | Expr::AbsolutePath(_) | Expr::RelativePath(..) => {
            Expr::Path(lower_path(expr, next))
        }
        Expr::Filter(primary, predicates) => {
            Expr::Filter(lower_box(*primary, next), lower_all(predicates, next))
        }
        Expr::FunctionCall { name, args } => {
            let args = lower_all(args, next);
            match CoreFn::from_name(&name) {
                Some(func) => Expr::CoreCall(func, args),
                None => Expr::FunctionCall { name, args },
            }
        }
        Expr::BinaryOp { op, left, right } => Expr::BinaryOp {
            op,
            left: lower_box(*left, next),
            right: lower_box(*right, next),
        },
        Expr::UnaryMinus(e) => Expr::UnaryMinus(lower_box(*e, next)),
        Expr::Union(left, right) => Expr::Union(lower_box(*left, next), lower_box(*right, next)),
        Expr::Path(_)
        | Expr::CoreCall(..)
        | Expr::Variable(_)
        | Expr::StringLiteral(_)
        | Expr::NumberLiteral(_)
        | Expr::BooleanLiteral(_) => expr,
    }
}

fn lower_path(expr: Expr, depth: u32) -> Path {
    let mut written = Vec::new();
    let start = collect(expr, &mut written, depth);
    let cost = u32::try_from(written.len()).unwrap_or(u32::MAX);
    let steps = merge(written);
    let walk = walk_kind(&start, &steps);
    Path {
        start,
        steps,
        walk,
        depth: cost,
    }
}

/// Append the steps of a path to `steps`, in order, and give its start.
fn collect(expr: Expr, steps: &mut Vec<Step>, depth: u32) -> PathStart {
    // A path is as deep to the left as it has steps.
    let mut rights = Vec::new();
    let mut cur = expr;
    let start = loop {
        match cur {
            Expr::RelativePath(left, right) => {
                rights.push(*right);
                cur = *left;
            }
            Expr::AbsolutePath(path) => {
                collect(*path, steps, depth);
                break PathStart::Root;
            }
            Expr::Step(step) => {
                steps.push(Step {
                    predicates: lower_all(step.predicates, depth),
                    ..step
                });
                break PathStart::Context;
            }
            other => break PathStart::Value(lower_box(other, depth)),
        }
    };
    while let Some(right) = rights.pop() {
        // The parser puts only steps, and paths of them, on the right.
        collect(right, steps, depth);
    }
    start
}

/// Whether the step is `.`, or `self::node()` without a predicate.
fn is_dot(step: &Step) -> bool {
    step.axis == Axis::Self_ && step.node_test == NodeTest::Node && step.predicates.is_empty()
}

/// Drop the `.` steps, and merge each `descendant-or-self::node()` into the
/// step after it where the nodes are the same: the children of a node and
/// its descendants are its descendants. A predicate that depends on the
/// position in the step (`//a[1]`, the first child of each) forbids it.
fn merge(written: Vec<Step>) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::with_capacity(written.len());
    for mut step in written {
        if is_dot(&step) {
            continue;
        }
        let after_descendants = steps.last().is_some_and(|s| {
            s.axis == Axis::DescendantOrSelf
                && s.node_test == NodeTest::Node
                && s.predicates.is_empty()
        });
        if after_descendants && !step.predicates.iter().any(is_positional) {
            let axis = match step.axis {
                Axis::Child | Axis::Descendant => Some(Axis::Descendant),
                Axis::Self_ | Axis::DescendantOrSelf => Some(Axis::DescendantOrSelf),
                _ => None,
            };
            if let Some(axis) = axis {
                step.axis = axis;
                steps.pop();
            }
        }
        steps.push(step);
    }
    steps
}

/// Whether a predicate can depend on the position or number of the nodes it
/// is applied to: a number is compared with the position. An extension
/// function reads what it likes.
pub fn is_positional(predicate: &Expr) -> bool {
    may_be_number(predicate) || reads_position(predicate)
}

/// Whether the expression can have a number as its value.
pub fn may_be_number(expr: &Expr) -> bool {
    match expr {
        Expr::NumberLiteral(_)
        | Expr::UnaryMinus(_)
        | Expr::Variable(_)
        | Expr::FunctionCall { .. } => true,
        Expr::BinaryOp { op, .. } => matches!(
            op,
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod
        ),
        Expr::CoreCall(func, _) => func.gives_number(),
        _ => false,
    }
}

/// Whether the expression reads the position or size of its context.
fn reads_position(expr: &Expr) -> bool {
    match expr {
        Expr::FunctionCall { .. } => true,
        Expr::CoreCall(func, args) => {
            matches!(func, CoreFn::Position | CoreFn::Last) || args.iter().any(reads_position)
        }
        Expr::BinaryOp { left, right, .. } | Expr::Union(left, right) => {
            reads_position(left) || reads_position(right)
        }
        Expr::UnaryMinus(e) | Expr::Filter(e, _) => reads_position(e),
        // The predicates of a path have positions of their own.
        Expr::Path(path) => match &path.start {
            PathStart::Value(e) => reads_position(e),
            PathStart::Context | PathStart::Root => false,
        },
        _ => false,
    }
}

/// How the nodes of one level of a walk lie in the document.
enum Level {
    /// One node.
    Single,
    /// Nodes of which none is inside another, in document order.
    Apart,
    /// Nodes in document order.
    Ordered,
    /// Anything.
    Mixed,
}

/// What the depth-first walk of the steps gives (see [`Walk`]).
fn walk_kind(start: &PathStart, steps: &[Step]) -> Walk {
    if matches!(start, PathStart::Value(_))
        || steps
            .iter()
            .any(|s| s.axis == Axis::Namespace || !s.predicates.is_empty())
    {
        return Walk::No;
    }
    let mut level = Level::Single;
    for (i, step) in steps.iter().enumerate() {
        level = match (level, step.axis) {
            (level, Axis::Self_) => level,
            (Level::Single, Axis::Parent) => Level::Single,
            (Level::Single, Axis::FollowingSibling)
            | (Level::Single | Level::Apart, Axis::Child | Axis::Attribute) => Level::Apart,
            (Level::Single, Axis::Following)
            | (Level::Single | Level::Apart, Axis::Descendant | Axis::DescendantOrSelf)
            | (Level::Ordered, Axis::Attribute) => Level::Ordered,
            (
                Level::Single,
                Axis::Ancestor | Axis::AncestorOrSelf | Axis::Preceding | Axis::PrecedingSibling,
            ) if i + 1 == steps.len() => return Walk::Reverse,
            _ => Level::Mixed,
        };
    }
    match level {
        Level::Mixed => Walk::Exists,
        _ => Walk::Document,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::xml::xpath::compile;

    fn path(source: &str) -> Path {
        match compile(source).map(|c| c.expr) {
            Some(Expr::Path(path)) => path,
            other => panic!("{source}: {other:?}"),
        }
    }

    fn axes(source: &str) -> Vec<Axis> {
        path(source).steps.iter().map(|s| s.axis).collect()
    }

    #[test]
    fn paths_become_lists() {
        assert_eq!(axes("a/b/@c"), [Axis::Child, Axis::Child, Axis::Attribute]);
        assert!(axes(".").is_empty());
        assert!(axes("/").is_empty());
        assert_eq!(axes("./a/."), [Axis::Child]);
        assert_eq!(path("/a").start, PathStart::Root);
        assert_eq!(path("a").start, PathStart::Context);
        assert!(matches!(path("$x/a").start, PathStart::Value(_)));
        assert_eq!(axes("(a/b)/c"), [Axis::Child, Axis::Child, Axis::Child]);
    }

    #[test]
    fn descendant_steps_merge_unless_positional() {
        assert_eq!(axes("//a"), [Axis::Descendant]);
        assert_eq!(axes("//a[@b = 'c']"), [Axis::Descendant]);
        assert_eq!(axes(".//a[b]"), [Axis::Descendant]);
        for positional in [
            "//a[1]",
            "//a[position() < 3]",
            "//a[last()]",
            "//a[$n]",
            "//a[count(b)]",
        ] {
            assert_eq!(
                axes(positional),
                [Axis::DescendantOrSelf, Axis::Child],
                "{positional}"
            );
        }
        // The position in the inner path is not the one of the step.
        assert_eq!(axes("//a[b[1]]"), [Axis::Descendant]);
        assert_eq!(axes("//@a"), [Axis::DescendantOrSelf, Axis::Attribute]);
    }

    #[test]
    fn walks_know_their_order() {
        for (source, walk) in [
            (".", Walk::Document),
            ("a/b/@c", Walk::Document),
            ("a//b", Walk::Document),
            ("//b/@c", Walk::Document),
            ("//b/c", Walk::Exists),
            ("../a", Walk::Document),
            ("a/..", Walk::Exists),
            ("preceding-sibling::a", Walk::Reverse),
            ("a/preceding-sibling::a", Walk::Exists),
            ("ancestor::a/b", Walk::Exists),
            ("a[1]", Walk::No),
            ("namespace::*", Walk::No),
        ] {
            assert_eq!(path(source).walk, walk, "{source}");
        }
    }
}
