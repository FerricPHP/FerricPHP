// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The calling protocol and the ops most code runs answer as in C PHP:
//! typed, by-reference, variadic, named and default parameters, extra and
//! missing arguments, calls by name and namespaced fallbacks, methods,
//! closures, generators, destructors run by a return, garbage cycles and
//! the errors of each; the integer ops (`i.php`: increments, `+=`,
//! `+ - *`, comparisons with their jump) over ints at their limits and
//! every other type, and their double paths (`f.php`: NAN, the
//! infinities, ints no double holds), jumps on a value of every type,
//! comparisons with a result and plain assignments (`j.php`), runs of
//! typed parameters (`k.php`: every type at every position, coercions, too few arguments, references), builtin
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
//! `preg_replace_callback()` (`z.php`).
//! Expected: `/usr/bin/php8.5 -n -d display_errors=1 -d log_errors=0
//! -d html_errors=0 -d zend.exception_ignore_args=0 -d extension=posix
//! < <name>.php` (from standard input, so that no
//! message holds a path).

use std::path::Path;
use std::process::Command;

#[test]
fn calls_and_common_ops_answer_as_in_php() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/calling_protocol");
    for name in [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v", "w", "x", "y", "z", "aa",
    ] {
        let expected = std::fs::read_to_string(dir.join(format!("{name}.out"))).expect("fixture");
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "log_errors=0"])
            .args(["-d", "html_errors=0", "-d", "zend.exception_ignore_args=0"])
            .stdin(std::fs::File::open(dir.join(format!("{name}.php"))).expect("fixture"))
            .output()
            .expect("run php");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        assert_eq!(text, expected, "{name}.php");
    }
}

/// The interpreter makes no machine code: no memory of the process is
/// writable and executable at once, and what is executable is mapped from
/// a file (or the kernel's own).
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[test]
fn no_machine_code_is_made() {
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
    if (str_contains($perms, "w") && str_contains($perms, "x")) {
        echo "writable and executable: $line";
    }
    if (str_contains($perms, "x") && count(preg_split("/\\s+/", trim($line))) === 5) {
        echo "executable, of no file: $line";
    }
}
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", script])
        .output()
        .expect("run php");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ran\n");
}
