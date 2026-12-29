// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A generator walked by argument unpacking (`f(...$gen)`), array
//! unpacking, `foreach` and `iterator_to_array()`, alone and through
//! `yield from` chains one, two and seventy generators deep: the values and
//! keys each walk sees, the `yield from` chain in a backtrace taken inside
//! the generator that runs (also for a walk begun inside another walk),
//! what a closed or already advanced generator, a key that is no int or
//! string and an exception thrown inside leave, one generator two others
//! delegate to, and `send()` through a chain.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/generator_walks");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

fn check(script: &str, expected: &str) {
    for jit in ["1", "0"] {
        let shown = run(script, jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{script}, BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{script}, BUZZS_JIT={jit}");
    }
}

#[test]
fn a_generator_walk_sees_what_c_shows() {
    check("main.php", include_str!("generator_walks/main.out"));
}

/// `foreach` over a generator: its plain step (a `yield`, then the next
/// one or the return, in two accesses to the generator's state) and what
/// is next to it: keys of every kind, a yield in the `finally` of a
/// force-closed generator (with operands of every kind), calls in
/// preparation at a yield, `yield from` within the loop, exceptions,
/// `send()`/`next()` in the loop's body, loops by reference, destructors.
#[test]
fn a_generator_loop_steps_as_c_does() {
    check("foreach.php", include_str!("generator_walks/foreach.out"));
}

/// A chain of `yield from`, of which only the ends are linked while it runs:
/// backtraces and exceptions at every depth (three hundred generators), the
/// trace of a `ClosedGeneratorException`, a destructor that runs as the
/// frame of the one at the end is closed, calls in preparation, `throw()`,
/// two leaves of one generator, a generator that resumes or delegates to
/// its own leaf, a chain let go in the middle of a run, and one in a fiber.
#[test]
fn a_chain_shows_all_its_generators() {
    check("chains.php", include_str!("generator_walks/chains.out"));
}

/// A destructor that runs as the frame at the end of a chain is closed and
/// resumes the leaf: the frames must not become a circle (C's do: its
/// backtrace there fills the memory). Five frames: `m`, `l`, `next()`, the
/// destructor, and `l` again, for which the generator that ended had run.
#[test]
fn a_leaf_resumed_while_its_chain_ends_has_a_finite_trace() {
    check("circle.php", "v 1\n1\nR 5\nm1 2\n2\nv m2\nv l\n");
}
