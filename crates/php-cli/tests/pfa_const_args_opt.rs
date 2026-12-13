//! Partial application: burning pre-bound literal arguments into the PFA
//! closure (`PFA_CONST_ARGS`, `--with-pfa-const-args`), the port of php-src's
//! `Zend/tests/partial_application/const_arg_opt.phpt`.
//!
//! When the optimizer is on (`opcache.optimization_level` bits 5 and 6, so a
//! for-cache compile), `f(inner(), ?)` cannot be burned in by the callee-shape
//! pass alone: the `?` sits in slot 2 while the inner call's result fills slot
//! 1, and a closure may only take its literal pre-bound args from the end.
//! php-src gets there in two optimizer steps: `zend_try_inline_call`
//! (optimize_func_calls.c:79-137) rewrites a call to a user function whose
//! body ends in a literal `RETURN` — the send becomes `ZEND_QM_ASSIGN
//! <literal>` (or a NOP when the result is unused) and the `INIT_*`/send frame
//! instructions are deleted; then `zend_dfa_optimize_calls` (dfa_pass.c:473-
//! 496) builds the `const_args` bitset of the `ZEND_CALLABLE_CONVERT_PARTIAL`
//! opline from the argument slots that are now `IS_CONST` (a named-constant
//! value, an `IS_CONSTANT_AST`, is skipped). The bitset is consumed when the
//! PFA closure is compiled (`zend_compile_call_partial`, zend_compile.c:4211,
//! emits the opline; `zend_partial.c` builds the closure): `zp_is_const_arg`
//! (zend_partial.c:70) marks the burned slots, whose literals go into the
//! generated op_array with their type checked ahead of time instead of being
//! captured lexically.
//!
//! The eligibility rules mirrored here are `zend_try_inline_call`'s
//! (optimize_func_calls.c:79-137): the callee must be a user function without
//! type hints, deprecation, abstract or trait-clone flags, without a
//! non-matching declared return type (that needs a `VERIFY_RETURN_TYPE`, which
//! no `RETURN` carries), not a generator (its `GENERATOR_CREATE` is not a
//! constant) and not variadic (`RECV_VARIADIC` is not a `RECV`); every arg the
//! callee requires must be sent as a positional literal, and a callee param
//! left unsent must carry a literal default (a named-constant default is an
//! `IS_CONSTANT_AST`, which C's `IS_CONST` test rejects); an arg bound to a
//! by-ref param is never burned in (the caller can see the write). One rule is
//! ours and stricter than C's on purpose: an inner call that is itself
//! rejected (`outer(inner(), ?)` where `inner` is ineligible) must not be
//! dropped wholesale, because its argument expressions still have to run.
//!
//! What "burned in" means, observable through reflection (const_arg_opt.phpt):
//! `getClosureUsedVariables()` of the PFA closure is empty, because the literal
//! is burned into the generated op_array as an AST literal with its type
//! checked ahead of time (`zend_partial.c`: "This argument never changes, so we
//! can burn it into the op_array"), not captured as a lexical. A non-inlined
//! PFA keeps the value as a captured lexical.
//!
//! The expectations below were derived from php-src's optimizer source
//! (`zend_try_inline_call`, `zend_dfa_optimize_calls`, `zend_partial.c`) and
//! confirmed with probes run through this tree's `php` with the optimizer on.
//! `/usr/bin/php8.5` cannot parse `?` (PFA is new in master), so it is not an
//! oracle for these scripts; where a behaviour is user-visible and 8.5 can run
//! it (the `Deprecated` notice, the `?` arity `ArgumentCountError`), the
//! message text was checked against 8.5 too.
//!
//! Ref: modules/php-src/Zend/tests/partial_application/const_arg_opt.phpt
//! Ref: modules/php-src/Zend/Optimizer/optimize_func_calls.c
//! Ref: modules/php-src/Zend/Optimizer/dfa_pass.c
//! Ref: modules/php-src/Zend/zend_compile.c (zend_compile_call_partial)
//! Ref: modules/php-src/Zend/zend_partial.c

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The interpreter under test.
fn php_bin() -> &'static str {
    option_env!("CARGO_BIN_EXE_php").unwrap_or("target/debug/php")
}

/// INI for an optimizing compile. The PFA burn-in only happens for a
/// for-cache compile with `opcache.optimization_level` bits 5 and 6 set;
/// `file_update_protection=0` keeps a just-written script from being treated
/// as not-yet-settled (which would skip the optimizer).
const OPTIMIZING_INI: &[&str] = &[
    "-n",
    "-d",
    "opcache.enable=1",
    "-d",
    "opcache.enable_cli=1",
    "-d",
    "opcache.optimization_level=-1",
    "-d",
    "opcache.file_update_protection=0",
];

/// The shared prologue: `f` is the two-param callee every case binds through,
/// and `obs` reports whether a PFA closure captured anything.
const PRELUDE: &str = "\
<?php
function obs($f) {
    $vars = new ReflectionFunction($f)->getClosureUsedVariables();
    if ($vars === []) {
        echo \"inlined\\n\";
    } else {
        echo \"lexical: \", implode(\", \", array_keys($vars)), \"\\n\";
    }
}
function f($a, $b) { return [$a, $b]; }
";

/// The `print_r` of `[$a, $b]` for the two-slot cases.
fn two(a: &str, b: &str) -> String {
    format!("Array\n(\n    [0] => {a}\n    [1] => {b}\n)\n")
}

/// Run `$script` through the interpreter and return (exit, stdout, stderr).
/// Each invocation writes its own script file: cargo runs every `#[test]` in
/// this binary as a thread of one process, so `process::id()` alone would have
/// them all collide on `case_<pid>.php`.
fn run(script: &str, optimizing: bool) -> (i32, String, String) {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join("pfa_const_args_tests");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join(format!(
        "case_{}_{}.php",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, script).expect("write test script");

    let mut cmd = Command::new(php_bin());
    if optimizing {
        cmd.args(OPTIMIZING_INI);
    } else {
        cmd.arg("-n");
    }
    cmd.arg(path.to_str().expect("utf-8 path"));
    let out = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run php");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let _ = std::fs::remove_file(&path);
    (code, stdout, stderr)
}

/// The burn-in shape: an inner call whose result is a literal, bound into
/// slot 1 with `?` in slot 2. Returns the script for `obs` + `print_r`.
fn burn_in_script() -> String {
    format!(
        "{PRELUDE}function inner() {{ return 42; }}\n$x = f(inner(), ?);\nobs($x);\nprint_r($x(7));\n"
    )
}

// ─── The optimizer burns in a literal-bound `?` ─────────────────────────────

/// `f(inner(), ?)`: `inner` is a plain user function returning a constant, so
/// the send op becomes a `ZEND_PFA` carrying `42`, the `INIT_*` is dropped and
/// `f`'s prologue gains `RECV_INIT 42, 1`. The closure captures nothing.
#[test]
fn const_arg_opt_burns_in_literal_arg() {
    let (code, out, err) = run(&burn_in_script(), true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("inlined\n".to_owned() + &two("42", "7")).as_str(), "")
    );
}

/// The same script with the optimizer off: the pass never runs, so the
/// pre-bound `42` stays a captured lexical. This is the control that shows the
/// burn-in above is the optimizer's doing, not the PFA lowering's.
#[test]
fn const_arg_opt_off_leaves_it_a_lexical() {
    let (code, out, err) = run(&burn_in_script(), false);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            ("lexical: a\n".to_owned() + &two("42", "7")).as_str(),
            ""
        )
    );
}

/// A literal bound to a named `?` burns in the same way: the literal is
/// recorded against the slot index, so a named pre-bound arg with a literal
/// value is burned in, and the call-time positional args fill the named `?`
/// slots in `?`-appearance order. (`?` order, not call order: `c: ?, b: ?`
/// with `$x(2, 3)` puts `3` in `$c` and `2` in `$b`.)
#[test]
fn const_arg_opt_named_bound_literal_also_inlines() {
    let script = format!(
        "{PRELUDE}function h($a, $b, $c) {{ return [$a, $b, $c]; }}\n$x = h(1, c: ?, b: ?);\nobs($x);\nprint_r($x(2, 3));\n"
    );
    let (code, out, err) = run(&script, true);
    let expected = "inlined\nArray\n(\n    [0] => 1\n    [1] => 3\n    [2] => 2\n)\n".to_owned();
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, expected.as_str(), "")
    );
}

/// A pre-bound *constant array* is an `IS_CONST` literal too, so it burns in
/// (const_arg_opt.phpt case 7). The burned literal is an array constant the
/// callee's prologue receives by value.
#[test]
fn const_arg_opt_constant_array_burns_in() {
    let script = format!("{PRELUDE}$x = f(['foo' => 'bar'], ?);\nobs($x);\nprint_r($x(2));\n");
    let (code, out, err) = run(&script, true);
    let expected = "inlined\nArray\n(\n    [0] => Array\n        (\n            [foo] => bar\n        )\n\n    [1] => 2\n)\n".to_owned();
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, expected.as_str(), "")
    );
}

// ─── Unsent params: literal defaults burn in, named-constant ones do not ───

/// A callee param left unsent must carry a *literal* default for the burn-in
/// to apply: `d($a, $b = 7)` called with one arg gets `RECV_INIT 7` for `$b`,
/// so the closure takes one fewer argument.
#[test]
fn const_arg_opt_unsent_literal_default_inlines() {
    let script = format!("{PRELUDE}function d($a, $b = 7) {{ return 9; }}\n$x = f(d(1), ?);\nobs($x);\nprint_r($x(2));\n");
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("inlined\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

/// A default written as a *named constant* (`$a = C`) is an `IS_CONSTANT_AST`
/// until the constant is resolved, and C's check for named-constant defaults
/// in `zend_try_inline_call` ("don't inline functions with named constants in
/// default arguments", optimize_func_calls.c) rejects it, so the burn-in does
/// not apply. This mirrors php-src: a named-constant default is left to the
/// normal RECV path.
#[test]
fn const_arg_opt_named_constant_default_rejected() {
    let script = format!(
        "{PRELUDE}const C = 5;\nfunction e($a = C) {{ return 9; }}\n$x = f(e(), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

/// Extra args past the callee's declared params are not a reason to refuse:
/// C's eligibility only requires that every *required* param is sent as a
/// positional literal, and the surplus args are dropped by the inlined call.
#[test]
fn const_arg_opt_extra_args_ok() {
    let script = format!("{PRELUDE}function gx($a) {{ return 9; }}\n$x = f(gx(1, 2), ?);\nobs($x);\nprint_r($x(2));\n");
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("inlined\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

// ─── The shapes C refuses ───────────────────────────────────────────────────
//
// Each of these must still run the call normally (the closure captures the
// pre-bound value, and `print_r($x(2))` shows the result), proving the
// burn-in declined rather than mis-fired.

/// A param type hint disqualifies the callee (`HAS_TYPE_HINTS`): the inlined
/// call could not run the hint's coercion.
#[test]
fn const_arg_opt_rejects_param_type_hints() {
    let script = format!(
        "{PRELUDE}function hinted(int $x) {{ return 3; }}\n$x = f(hinted(1), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("3", "2")).as_str(), "")
    );
}

/// A declared return type whose value needs coercing makes the callee's last
/// op a `VERIFY_RETURN_TYPE`, not a `RETURN` (optimize_func_calls.c:121-128),
/// so it is not eligible. `return 3` from a `: string` function needs the
/// int-to-string conversion.
#[test]
fn const_arg_opt_rejects_declared_return_type_check() {
    let script = format!(
        "{PRELUDE}function gs(): string {{ return 3; }}\n$x = f(gs(), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("3", "2")).as_str(), "")
    );
}

/// A declared return type that needs no check (the returned value already
/// matches) leaves a plain `RETURN` behind, so the callee stays eligible.
#[test]
fn const_arg_opt_allows_matching_return_type() {
    let script = format!(
        "{PRELUDE}function gi(): int {{ return 3; }}\n$x = f(gi(), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("inlined\n".to_owned() + &two("3", "2")).as_str(), "")
    );
}

/// A generator's last op is `GENERATOR_CREATE`, not a `RETURN`, so the
/// callee-shape check fails and the call is not inlined.
#[test]
fn const_arg_opt_rejects_generator() {
    let script = format!("{PRELUDE}function gg() {{ yield 3; }}\n$x = f(gg(), ?);\nobs($x);\n");
    let (code, out, err) = run(&script, true);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "lexical: a\n", ""));
}

/// A variadic callee's last op is `RECV_VARIADIC`, not a `RECV`, so it is not
/// eligible — the same rule the ordinary const-arg burn-in applies.
#[test]
fn const_arg_opt_rejects_variadic() {
    let script =
        format!("{PRELUDE}function gv(...$r) {{ return 3; }}\n$x = f(gv(), ?);\nobs($x);\n");
    let (code, out, err) = run(&script, true);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "lexical: a\n", ""));
}

/// Too few args sent for the callee's required params: the eligibility check
/// requires `extended_value >= required_num_args`, so the burn-in declines —
/// but the inner call still runs eagerly at the `$x = ...` statement and
/// raises the `ArgumentCountError` there (a runtime error, per
/// `zend_partial.c` / errors_001.phpt), so the script dies before `obs`.
#[test]
fn const_arg_opt_rejects_too_few_args() {
    let script = format!(
        "{PRELUDE}function g2($a, $b) {{ return 3; }}\n$x = f(g2(1), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, _err) = run(&script, true);
    assert_eq!(code, 255);
    // The fatal goes to stdout (the CLI writes uncaught-error text there),
    // preceded by the blank line that separates it from prior output.
    assert!(
        out.contains(
            "Fatal error: Uncaught ArgumentCountError: Too few arguments to function g2()"
        ),
        "{out}"
    );
    assert!(out.contains("exactly 2 expected"), "{out}");
    assert!(out.contains("g2(1)"), "{out}");
}

/// The inner call's own args must be positional literals: a *named* inner arg
/// (`gn(b: 1)`) is not a plain positional literal, so the whole thing is
/// refused and the inner call runs normally.
#[test]
fn const_arg_opt_rejects_named_inner_arg() {
    let script = format!(
        "{PRELUDE}function gn($b = 2) {{ return 9; }}\n$x = f(gn(b: 1), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

/// A non-literal inner arg (`getenv("HOME")`) is not a constant, so the
/// burn-in declines and the call runs normally.
#[test]
fn const_arg_opt_rejects_non_literal_inner_arg() {
    let script = format!(
        "{PRELUDE}function gl2($a) {{ return 9; }}\n$x = f(gl2(getenv(\"HOME\")), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

/// A deprecated callee (`#[\Deprecated]`, `ZEND_FN_DEPRECATED`) is refused:
/// inlining it would skip the deprecation notice. The notice still fires when
/// the call runs normally. PHP CLI writes the notice to *stdout* (verified
/// against `/usr/bin/php8.5`, which does the same), preceded by the blank
/// separator line, at the moment the deprecated function is called.
#[test]
fn const_arg_opt_rejects_deprecated() {
    let script = format!(
        "{PRELUDE}#[\\Deprecated]\nfunction gd() {{ return 9; }}\n$x = f(gd(), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(code, 0);
    assert_eq!(err, "");
    assert!(
        out.starts_with("\nDeprecated: Function gd() is deprecated"),
        "{out:?}"
    );
    assert!(
        out.ends_with(&("lexical: a\n".to_owned() + &two("9", "2"))),
        "{out:?}"
    );
}

/// A call through a class (static method) is not the plain function shape the
/// burn-in handles; the call runs normally and the pre-bound value stays a
/// lexical.
#[test]
fn const_arg_opt_rejects_method_call() {
    let script = format!(
        "{PRELUDE}class Holder {{ public static function m() {{ return 9; }} }}\n$x = f(Holder::m(), ?);\nobs($x);\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "lexical: a\n", ""));
}

/// An arg bound to a by-ref param is never burned in: the caller can see the
/// write, and a burned-in literal would hide it.
#[test]
fn const_arg_opt_rejects_by_ref_param() {
    let script = format!(
        "{PRELUDE}function br(&$x = 5) {{ return 9; }}\n$x = f(br(), ?);\nobs($x);\nprint_r($x(2));\n"
    );
    let (code, out, err) = run(&script, true);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, ("lexical: a\n".to_owned() + &two("9", "2")).as_str(), "")
    );
}

// ─── The `?` arity check is a runtime ArgumentCountError ────────────────────

/// `typed($a)` takes one param, so `typed(2, ?)` — two pre-bound values for a
/// one-param function — is an `ArgumentCountError` raised at *runtime* when
/// the PFA closure is created (`zend_partial.c:97`, "expects at most N
/// arguments"), not a compile error. The message goes to stdout (the CLI
/// writes uncaught-error text there), the script exits 255, stderr is empty.
#[test]
fn const_arg_opt_arity_mismatch_is_runtime_error() {
    let script = "<?php\nfunction typed($a): array { return [$a]; }\n$x = typed(2, ?);\n";
    let (code, out, err) = run(script, false);
    assert_eq!(code, 255);
    assert!(
        out.contains("Fatal error: Uncaught ArgumentCountError: Partial application of typed() expects at most 1 arguments, 2 given"),
        "{out}"
    );
    assert_eq!(err, "");
}
