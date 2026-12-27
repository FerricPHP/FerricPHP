// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A closure among the arguments of an unqualified call in a namespace to a
//! function with a frameless form (`implode(', ', array_map(function () use
//! ($x) { ... }, ...))`): `zend_compile_ns_call` compiles the arguments
//! twice, once for `ZEND_INIT_NS_FCALL_BY_NAME` and once for the
//! `ZEND_JMP_FRAMELESS` branch, and the closure is created and bound alike
//! in both. Laravel's `PostgresGrammar::columnizeWithOperatorClass()` gave
//! every later call the operator class of the first one. The bound
//! variables are looked up as `zend_compile_closure_binding` does (plain
//! `lookup_cv`): `use ($http_response_header)` is not a read that is
//! deprecated, and `use (&$http_response_header)` not a write that silences
//! a later read. Expected: `/usr/bin/php8.5 -n` (8.5.13), the same as
//! php-src master's `zend_compile.c`.

use std::process::Command;

#[test]
fn a_closure_in_a_frameless_calls_arguments_is_bound_on_each_call() {
    let code = r#"namespace N;
class G {
    function w($c) { return "[$c]"; }
    function cols(array $cols, $op) {
        return implode(', ', array_map(function ($c) use ($op) { return $this->w($c) . " $op"; }, $cols));
    }
}
$g = new G;
echo $g->cols(['a'], 'one'), "|", $g->cols(['b', 'c'], 'two'), "\n";
function two($a, $b) { return implode(',', array_map(function ($c) use ($a, $b) { return "$c$a$b"; }, [1, 2])); }
echo two('x', 'y'), "|", two('p', 'q'), "\n";
function arrow($x) { return strtoupper(array_map(fn ($c) => $c . $x, ['a'])[0]); }
echo arrow('b'), "|", arrow('c'), "\n";
function byref() { $n = 0; $s = implode(',', array_map(function ($c) use (&$n) { return $c + ++$n; }, [10, 20])); return "$s n=$n"; }
echo byref(), "|", byref(), "\n";
function f() { $c = function () use ($http_response_header) { return 1; }; return $c(); }
echo f(), "\n";
function g() { $c = function () use (&$http_response_header) { return 1; }; $x = $http_response_header; return $c(); }
echo g(), "\n";
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "\nDeprecated: The predefined locally scoped $http_response_header variable is \
         deprecated, call http_get_last_response_headers() instead in Command line code on \
         line 18\n\
         [a] one|[b] two, [c] two\n\
         1xy,2xy|1pq,2pq\n\
         AB|AC\n\
         11,22 n=2|11,22 n=2\n\
         \nWarning: Undefined variable $http_response_header in Command line code on line 16\n\
         1\n\
         1\n"
    );
}
