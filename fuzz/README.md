# Fuzzing the engine

`engine.py` mutates the scripts of php-src's `.phpt` tests and runs them on a
`php` built with AddressSanitizer. It reports each distinct memory error,
panic, stack overflow and fatal signal once. It looks for crashes, not for
output that differs from C's.

```sh
fuzz/build-asan.sh                                  # target/asan/<host>/debug/php
P=target/asan/x86_64-unknown-linux-gnu/debug/php
fuzz/engine.py run --php $P --seconds 1800 --jobs 3 # findings: fuzz/out/<id>.php and .txt
fuzz/engine.py min --php $P fuzz/out/<id>.php       # shrinks it to <id>.min.php
fuzz/engine.py check --php $P fuzz/out/*.php        # which still fail
```

Needs `bubblewrap` and `llvm-symbolizer` (Ubuntu's `llvm`). The scripts run in
a sandbox: read-only root, empty `/home` and `/tmp`, no network.

- **What it adds to a script:** `fz_clobber()`, called from an error handler,
  destructors and magic methods, replaces and unsets the script's variables in
  the middle of an operation.
- **Sanitizer build:** `php-memlimit` hands every block to the sanitizer's
  `malloc` (`cfg(sanitize = "address")`) and still does its accounting.
  Strings are allocated at their size class, so an overrun within the class
  goes unnoticed. The stack is not instrumented (LLVM cannot do it for the
  VM's tail-calling handlers), nor is the machine code the JIT makes.
- **By hand**, a script needs
  `FERRICPHP_MAX_AS_MB=99999999999999 ASAN_OPTIONS=detect_leaks=0:detect_odr_violation=0`.
- **A fixed finding** goes into `crates/php-cli/tests/fuzz_findings.rs`, its
  expected output taken from C.
