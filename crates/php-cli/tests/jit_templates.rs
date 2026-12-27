// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The calling protocol's machine-code templates (`php_vm::jit_templates`,
//! on by default on x86-64 Linux) answer as the handlers they stand for:
//! typed, by-reference, variadic, named and default parameters, extra and
//! missing arguments, calls by name and namespaced fallbacks, methods,
//! closures, generators, destructors run by a return, garbage cycles and
//! the errors of each; the integer templates (`i.php`: increments, `+=`,
//! `+ - *`, comparisons with their jump) over ints at their limits and
//! every other type, and their double paths (`f.php`: NAN, the
//! infinities, ints no double holds), jumps on a value of every type,
//! comparisons with a result and plain assignments (`j.php`), runs of
//! typed parameters received as one template (`k.php`: every type at
//! every position, coercions, too few arguments, references), builtin
//! methods called on an object (`b.php`: defaults omitted, coerced and
//! refused arguments, exceptions, failing constructors, destructors run
//! by a call), array literals with literal string keys (`a.php`: a key
//! twice, a key holding a reference, numeric strings, destructors of
//! replaced elements), compound assignments to static properties
//! (`c.php`), `count()` of objects and `ArrayAccess` dimensions
//! (`d.php`), readonly properties initialized by their class (`e.php`:
//! a second write, clones, `__set`, lazy objects, values the type
//! coerces or refuses), the magic property methods (`g.php`),
//! `Enum::from()` and `tryFrom()` (`h.php`), a generator's methods
//! (`m.php`), objects called through `__invoke` (`n.php`), arrays
//! compared (`o.php`: recursive ones, references, nested), dynamic
//! properties fetched for writing (`p.php`), the callbacks of
//! `preg_replace_callback()` (`z.php`). Each runs with
//! `BUZZS_JIT_TEMPLATES=always` (every function has its templates from its
//! first call on), with `2` and `1` (the default: a function or a file's
//! code gets them when it is hot, while its frames run; with 2 strikes
//! already, or the usual number) and with `0` (none).
//! Expected: `/usr/bin/php8.5 -n -d display_errors=1 -d log_errors=0
//! -d html_errors=0 -d zend.exception_ignore_args=0 -d extension=posix
//! < <name>.php` (from standard input, so that no
//! message holds a path).

use std::path::Path;
use std::process::Command;

#[test]
fn templates_answer_as_the_handlers_do() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jit_templates");
    for name in [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v", "w", "x", "y", "z", "aa",
    ] {
        let expected = std::fs::read_to_string(dir.join(format!("{name}.out"))).expect("fixture");
        for templates in ["always", "2", "1", "0"] {
            let out = Command::new(env!("CARGO_BIN_EXE_php"))
                .args(["-n", "-d", "display_errors=1", "-d", "log_errors=0"])
                .args(["-d", "html_errors=0", "-d", "zend.exception_ignore_args=0"])
                .stdin(std::fs::File::open(dir.join(format!("{name}.php"))).expect("fixture"))
                .env("BUZZS_JIT_TEMPLATES", templates)
                .output()
                .expect("run php");
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            assert_eq!(
                text, expected,
                "{name}.php, BUZZS_JIT_TEMPLATES={templates}"
            );
        }
    }
}

/// The templates' code area (4 MB) is there, read-execute, and no memory of
/// the process is writable and executable at once: the area is writable
/// only while templates are being written into it (as the C JIT's buffer:
/// `zend_jit_protect()`), and the trace JIT's pages never are.
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[test]
fn no_memory_is_writable_and_executable() {
    let script = r#"
function add(int $a, int $b = 2): int { return $a + $b; }
class C { function m(string ...$s) { return count($s); } }
$n = 0;
for ($i = 0; $i < 5000; $i++) { $n += add($i) + (new C)->m("a", "b"); }
$f = function ($x) use (&$n) { return $x < $n; };
echo $f(1) ? "ran\n" : "";
foreach (file("/proc/self/maps") as $line) {
    [$range, $perms] = explode(" ", $line);
    if (str_starts_with($range, "ffff")) {
        continue; // [vsyscall]: above what an int holds
    }
    [$from, $to] = array_map("hexdec", explode("-", $range));
    if (str_contains($perms, "w") && str_contains($perms, "x")) {
        echo "writable and executable: $line";
    }
    // (Anonymous: no path. The kernel may have merged it with a neighbour.)
    if ($to - $from >= 4 << 20 && $perms === "r-xp" && count(preg_split("/\\s+/", trim($line))) === 5) {
        echo "area\n";
    }
}
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", script])
        .env("BUZZS_JIT_TEMPLATES", "always")
        .output()
        .expect("run php");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ran\narea\n");
}
