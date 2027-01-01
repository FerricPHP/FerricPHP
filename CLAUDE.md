# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

# buzzs-rust-php-project

A Rust re-implementation of PHP whose goal is to pass the php-src `.phpt` test suite, byte for byte,
and to run as fast as the C implementation or faster (see "Performance").
`modules/php-src/` is a READ-ONLY reference clone of https://github.com/php/php-src (never edit it; it is gitignored).
`modules/php-rust/` is a READ-ONLY clone of https://github.com/francescotinti/php-rust — the competing project (phprust.com); for study/comparison only, never edit it, never copy code from it (its license must be respected; use it for measured comparisons and ideas, not code).
`/usr/bin/php8.5` (the C implementation, PHP 8.5.13) is installed and may be used as an oracle to check expected behaviour. Where 8.5 and php-src master differ, follow master. (The unversioned `/usr/bin/php` is whichever version the system's alternatives select; do not use it as the reference.)

## Commands

```sh
cargo build -p php-cli -p php-shims -p phpt-runner # target/debug/{php,php-cgi,php-fpm,php-server,phpt-runner}
target/debug/php -r 'echo 1+2, "\n";'            # smoke test

# Required before declaring work done (scope with -p; combine several -p in one command):
cargo fmt && cargo clippy --all-targets -p <crate> && cargo test -p <crate>
cargo test -p <crate> <test_name_substring>      # one Rust test

# What a change affects: the changed crates and every crate depending on them (vs master,
# or the unpushed commits on master; --base REF to choose), and their php-src test folders:
cargo test $(scripts/affected.py)                 # -p list, or --workspace for shared files
scripts/affected.py --list                        # the crates, and why each one is in
target/debug/phpt-runner --php target/debug/php -j 8 -q $(scripts/affected.py --phpt)

# .phpt tests, the real acceptance criterion (file or directory):
target/debug/phpt-runner --php target/debug/php modules/php-src/Zend/tests/foo.phpt
env -u LANGUAGE target/debug/phpt-runner --php target/debug/php -j 8 -q --no-artifacts \
    --summary-depth 2 modules/php-src/ext/json
```

- Runner flags worth knowing: `--show-diff` (expected vs actual), `--filter <substr>` (repeatable), `--list`, `-d NAME=VALUE`, `--env KEY=VALUE`, `--resume <file.jsonl>` for long runs. The runner snapshots the binary before running, so rebuilding mid-run is safe.
- `env -u LANGUAGE` matters if the shell exports `LANGUAGE`: it overrides `LC_ALL` in gettext and fails ext/gettext tests under any PHP.
- `phpt-baseline.txt` lists known failures; `--baseline phpt-baseline.txt` fails only on regressions, `--update-baseline` refreshes it.
- `phpt-scope.txt` lists out-of-scope path prefixes (FPM, phpdbg, pgsql, ffi, readline, …; php-cgi, pdo_mysql, mysqli and sqlite are in scope). The runner reads it by default; those tests report `OUT` and are excluded from pass rates and the baseline. `--no-scope` runs everything. opcache is in scope; its optimizer/JIT-dependent failures are tracked in the baseline.
- `phpt-environment.txt` lists tests that fail only for host reasons, identically under C PHP (Ubuntu libgd without GD2, MariaDB lacking a native JSON type). The runner reports them as PASS; `--no-environment` shows raw failures. Do not add them to the baseline.
- `phpt-conflicts.txt` gives conflict keys to php-src tests that share a file without declaring it, so the runner never runs them at the same time (a parallel run would otherwise fail them intermittently, under C PHP too).
- `--json report.json` then `scripts/update_feature_gap.py report.json` rewrites FEATURE_GAP.md's `%` column from a run.
- Use dev builds for correctness and scoped PHPT runs. Reserve `--release` (fat LTO, one codegen unit, slow to rebuild: about 5 minutes) for performance measurement. Avoid `cargo clean` in edit/test loops.
- When behaviour is unclear, run a small script through the oracle (`/usr/bin/php8.5 -d memory_limit=1G x.php`) rather than guessing.

## Architecture

The workspace has ~100 crates in strict layers:

1. **Engine pipeline**: `php-lexer` → `php-parser` (AST with exact parse-error messages) → `php-vm` (`zend_compile.rs` + `decl_builder` compile the AST directly to C's `zend_op`s in a single pass, `zend_opt.rs` optimizes cached op arrays, and `zend_execute.rs` runs them with handlers ported from `zend_vm_def.h`: the one interpreter; classes, exceptions, generators, fibers, GC, reflection live alongside) → `php-cli` (the single multicall `php` binary) + `php-shims` (zero-dependency `php-cgi`/`php-fpm`/`php-server` exec shims). `php-cli-server` (`php -S`) and `php-sapi-apache2` (mod_php) are the other SAPIs.
2. **`php-runtime`** is the shared vocabulary: `Value` (zval), `ZStr` (zend_string), `ZArray` (ordered hash table), operators and type juggling, var_dump/serialize. Crates coordinate only through its types.
3. **Library / binding split.** Each PHP extension is two crates:
   - `php-<name>` holds the pure logic. It is VM-independent and has its own oracle-driven test suite.
   - `php-ext-<name>` is a thin binding through `php_vm::ext` (`Extension`, `ModuleBuilder`, `ClassBuilder`, `Args`/ZPP). Native functions are registered from PHP stub signatures. The library calls back into the VM through a host trait that the ext crate implements; `crates/php-ext-json/src/host.rs` is the reference example, including how VM throws and runtime errors convert both ways.
   - Per-request extension state lives in thread-locals reset at request shutdown.
   - `crates/php-cli/src/extensions.rs` lists every extension; `startup.rs` registers them. A new ext crate is not live until it is added there.
4. **`phpt-runner`** ports `run-tests.php`: all `.phpt` sections, parallel scheduling, baseline and scope handling.

Every crate's doc comments cite the php-src file(s) it ports (e.g. `ref: Zend/zend_hash.c`); match that C source's observable behaviour.

### Crates and the php-src code each one ports
- `crates/php-lexer`   — tokenizer (ref: Zend/zend_language_scanner.l)
- `crates/php-ext-tokenizer` — token_get_all/PhpToken over php-lexer and php-parser (ref: ext/tokenizer)
- `crates/php-parser`  — AST + parser (ref: Zend/zend_language_parser.y, zend_ast.c)
- `crates/php-runtime` — values, strings, ordered hash table, operators/type juggling (ref: zend_types.h, zend_hash.c, zend_operators.c)
- `crates/php-vm`      — compiler + executor, classes, exceptions, output (ref: zend_compile.c, zend_execute.c)
- `crates/php-cli`     — the multicall `php` binary (CLI, CGI/FastCGI, FPM, php-server; ref: sapi/cli, sapi/cgi, sapi/fpm)
- `crates/php-shims`   — zero-dependency `php-cgi`, `php-fpm`, and `php-server` exec shims into the multicall `php` binary
- `crates/phpt-runner` — runs `.phpt` files from modules/php-src against our binary (ref: run-tests.php)
- `crates/php-support` — INI parser, output-buffering stack, printf/sprintf format engine (ref: Zend/zend_ini_*, main/output.c, main/snprintf.c, ext/standard/formatted_print.c)
- `crates/php-hash`    — hash()/md5/sha*/crc32 etc. (ref: ext/hash, ext/standard/{md5,sha1,crc32}.c)
- `crates/php-random`  — Mt19937/PCG/Xoshiro/Secure engines, rand/mt_rand/lcg exact sequences (ref: ext/random)
- `crates/php-date`    — timelib port: strtotime parser, date() formatting, tz database, DateTime arithmetic (ref: ext/date/lib, ext/date/php_date.c)
- `crates/php-pcre`    — preg_* semantics over pcre2-oxide, a safe Rust port of PCRE2, vendored in `crates/php-pcre/pcre2-oxide` with its parser and Unicode tables (15.0.0) at 10.44 (PATCHES.md), and hot 8-bit patterns, UTF (`/u`) included, get Cranelift native code from `pcre2-oxide-jit` beside it, with the interpreter's results and limits, so PHP sees a build without JIT (`PCRE_JIT_SUPPORT` false, no `pcre.jit`): pattern/modifier parsing, replace/split/quote, error constants; PCRE2 10.44's error texts and the locale tables are in Rust (ref: ext/pcre/php_pcre.c, ext/pcre/pcre2lib)
- `crates/php-stdstr`  — pure byte-level algorithms behind ext/standard string/html/url/math functions (ref: ext/standard/{string,html,url,base64,...}.c)
- `crates/php-streams` — stream layer: wrappers (file, php://, data:, glob), memory/temp streams, filters, fopen modes, stat (ref: main/streams/, ext/standard/file.c)
- `crates/php-stdarr`  — ext/standard array functions over php-runtime Value/ZArray (ref: ext/standard/array.c)
- `crates/php-mbstring` — libmbfl port: encodings, conversion, mb_* string algorithms; mb_ereg* on ferroni, a Rust port of Oniguruma vendored in `ferroni/`, with Oniguruma 6.9.9's error texts, syntax tables and encodings (Unicode ctypes and case folding included) in Rust (ref: ext/mbstring, ext/mbstring/libmbfl)
- `crates/php-json`     — json_encode/json_decode/json_validate over php-runtime Value (ref: ext/json)
- `crates/php-filter`   — filter_var/filter_input validation+sanitize filters (ref: ext/filter)
- `crates/php-ctype`    — ctype_* (ref: ext/ctype)
- `crates/php-uri`      — RFC 3986 + WHATWG URL parsers behind Uri\\Rfc3986\\Uri / Uri\\WhatWg\\Url (ref: ext/uri)
- `crates/php-bcmath`   — arbitrary-precision decimal arithmetic for bc* functions and BcMath\\Number (ref: ext/bcmath)
- `crates/php-gmp`      — big-integer engine behind GMP objects/functions (ref: ext/gmp)
- `crates/php-calendar` — calendar conversions (ref: ext/calendar)
- `crates/php-zlib`     — ext/zlib (gz*, deflate/inflate contexts, zlib.* filters) on a safe Rust port of zlib 1.3 (`src/zlib/`; ref: zlib deflate.c, trees.c, inflate.c, inffast.c, inftrees.c)
- `crates/php-bz2`      — ext/bz2 (bzcompress, BZFILE, compress.bzip2://, bzip2.* filters) on a safe Rust port of bzip2 1.0.8 (`src/bzip2/`; ref: bzip2 blocksort.c, compress.c, decompress.c, huffman.c, bzlib.c)
- `crates/php-iconv`    — glibc iconv binding with ext/iconv semantics
- `crates/php-posix`    — ext/posix over libc
- `crates/php-openssl`  — OpenSSL binding with ext/openssl semantics
- `crates/php-sqlite`   — ext/sqlite3 and ext/pdo_sqlite over Turso (`turso_core`), an in-process SQLite reimplementation in Rust
- `crates/php-libxml`   — libxml2 2.15.3 and libxslt 1.1.45 in Rust, exporting their C ABI and linked statically (`src/libxml2/`, our derived copy of libxml-rs 0.1.0-alpha.60; libxslt and libexslt in `src/libxml2/xslt/` and `exslt/`; the C headers its users' glue reads in `include/`), plus the FFI base, ext/libxml, ext/xml (expat-style) and ext/xmlwriter; dom/simplexml/xmlreader/xsl build on it
- `crates/php-intl`     — ext/intl on ICU4X's crates and ICU 74.2's data, in Rust, without ICU: `src/locdisp/*.txt` are ICU's bundles (`tools/gen_display_names.py`), `dates/` is CLDR 44.1 for `icu_datetime` (`tools/icu4x-datagen`), `src/sys/zoneinfo64.res` is tz 2023c; `tests/*_oracle.rs` compare it with C PHP 8.5's answers (ref: ext/intl, ICU)
- `crates/php-exif`     — EXIF/JPEG/TIFF metadata parser with ext/exif semantics (ref: ext/exif)
- `crates/php-sockets`  — ext/sockets over libc
- `crates/php-sysv`     — ext/sysvmsg, sysvsem, sysvshm, shmop over libc
- `crates/php-gettext`  — ext/gettext over libc
- `crates/php-pcntl`    — ext/pcntl over libc (signal dispatch hooks for the VM)
- `crates/php-spl`      — SPL data structures, iterators, ArrayObject core over php-runtime (ref: ext/spl)
- `crates/php-session`  — session core: serializers, save handlers, ID generation, INI semantics (ref: ext/session)
- `crates/php-mysqlnd`  — pure-Rust MySQL client protocol (ref: ext/mysqlnd); `php-ext-mysqli` binds ext/mysqli on it
- `crates/php-sapi-apache2` — mod_php: Apache 2.4 module SAPI (ref: sapi/apache2handler)
- `crates/php-zip`      — libzip binding with ext/zip semantics
- `crates/php-fileinfo` — ext/fileinfo on a safe Rust port of libmagic 5.48 (`src/libmagic/`, with the magic database built in; ref: ext/fileinfo/libmagic, ext/fileinfo/php_libmagic.c)
- `crates/php-sodium`   — ext/sodium (AEAD, box, sign, generichash, secretstream, pwhash, ristretto255) on a safe Rust port of libsodium 1.0.18 (`src/sodium/`; ref: libsodium crypto_*/, sodium/utils.c, sodium/codecs.c)
- `crates/php-xsl`      — ext/xsl over the libxslt and libexslt of php-libxml (`src/libxml2/xslt/`) with ext/xsl semantics
- `crates/php-memlimit` — counting global allocator + memory_limit accounting for the "Allowed memory size exhausted" fatal (ref: Zend/zend_alloc.c semantics)
- `crates/php-cli-server` — the CLI built-in web server (`php -S`) (ref: sapi/cli/php_cli_server.c)
- `crates/php-curl` + `crates/php-ext-curl` — libcurl binding with ext/curl semantics (ref: ext/curl)
- `crates/php-ftp` + `crates/php-ext-ftp` — FTP client protocol with ext/ftp semantics (ref: ext/ftp)
- `crates/php-stdmisc`  — ext/standard: crypt/password, exec/proc_open, network/dns, env/info, highlight, getopt, http_build_query/parse_str, locale
- `crates/php-phar`     — phar/tar/zip archive formats, manifest, signatures, stub, phar:// semantics (ref: ext/phar)
- `crates/php-dom`      — ext/dom (legacy DOMDocument API + PHP 8.4 Dom\\* HTML5 API) over php-libxml's Rust libxml2 (ref: ext/dom, ext/lexbor)
- `crates/php-simplexml` — SimpleXMLElement semantics over php-libxml (ref: ext/simplexml)
- `crates/php-xmlreader` — XMLReader pull parser over php-libxml (ref: ext/xmlreader)
- `crates/php-pdo`      — PDO core: PDO/PDOStatement semantics, fetch modes, error modes, driver trait (ref: ext/pdo)
- `crates/php-soap`     — SOAP core: WSDL/XSD parser, SOAP 1.1/1.2 encoding of values, packet build/parse, HTTP transport glue (ref: ext/soap)
- `crates/php-gd`       — ext/gd on a safe Rust port of the libgd php-src bundles (`src/libgd/`, "bundled (2.4.0 compatible)", GD_BUNDLED 1), calling libpng, libjpeg, libwebp, libXpm and FreeType, which load on first use (ref: ext/gd/libgd, ext/gd/gd.c)
- `crates/php-ext-zendtest` — ext/zend_test: the engine test extension gating `--EXTENSIONS-- zend_test` tests (ref: ext/zend_test)
- `crates/php-opcache` + `crates/php-ext-opcache` — compiled-script cache, file cache, invalidation, status, JIT config (ref: ext/opcache)

## Rules
- Idiomatic, best-practice Rust: clippy pedantic clean, no `unsafe` unless justified in a comment (in practice only in FFI modules), no `unwrap()` in library code paths that can fail, thorough unit tests in every crate.
- Match PHP output byte-for-byte: error/warning message text, line numbers, `var_dump` formatting, float printing.
- Any user-visible divergence from the C implementation is a bug, whether or not a test covers it; the php-src tests are a sample of C's behaviour, not its spec. Internals no PHP program can observe (data structures, algorithms, caches, the JIT) may differ freely.
- Behaviour the php-src `.phpt` suite does not cover still gets a test: write a failing test first (a local Rust test is preferred over no test at all) and confirm it fails before implementing the fix. Take expected values from `/usr/bin/php8.5 -d memory_limit=1G` (or `modules/php-src` master where 8.5 and master differ), so a later change cannot quietly undo it.
- Each crate owns its public API; coordinate via the types in `php-runtime`.
- Track progress in `FEATURE_GAP.md` (update the % column for rows you advance; keep rows at 100% as the completion record).
- Run `cargo fmt && cargo clippy --all-targets && cargo test` (scoped with `-p`) before declaring work done.
- Keep all persistent or evolving project knowledge (memory files, rules, skills, proposals, AI docs) inside the project repository under version control (e.g. `CLAUDE.md`, `AGENTS.md`, `.agents/`), never in hidden external/tool-internal directories (`~/.t3/`, `~/.gemini/`, `~/.claude/`).

## Git & PR workflow
- Keep `master` strictly linear: never create merge commits (`git merge --no-ff` or non-fast-forward `git merge`).
- Preserve upstream commit SHAs unless upstream work must be modified: prefer fast-forward (`git merge --ff-only`) and `git rebase` over `git cherry-pick`. Fast-forward clean upstream PRs first and rebase local commits on top of them so GitHub marks them Merged on push.
- Handle contributor rebases locally: never ask PR authors to rebase their branches.

## Licensing and attribution
Most files here are ports of php-src C code, and a port is a derivative work. The C authors' copyright carries over into it, and BSD-3-Clause requires keeping their notice. Issue #23 was a php-src author finding their name replaced by ours. So:
- Every Rust file that ports or closely follows a C file starts with the upstream notice, then the port's notice:
  ```rust
  // Derived from php-src ext/dom/html5_parser.c. Similarity metric to original: 35%
  //   Copyright © The PHP Group and Contributors. Authors: Nora Dossche <ndossche@php.net>
  // Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
  // SPDX-License-Identifier: BSD-3-Clause
  ```
  Take the copyright and `Authors:` lines verbatim from the header of each C file the `ref:` comment cites, and list every file a port draws on. Never remove or replace an upstream notice. Use the plain `buzzs-rust-php-project - Copyright (c) ...` header only for files with no upstream source (tests written here, tooling, glue).
- Code derived from a library php-src bundles keeps that library's notice and license, not BSD: libmbfl and libbcmath are LGPL-2.1, timelib is MIT, lexbor is Apache-2.0, and `THIRD_PARTY.md` lists the rest. Give its SPDX identifier in the header (`LGPL-2.1-only` for libmbfl, `LGPL-2.0-or-later` for libbcmath, as their headers say). Before porting a file under `ext/*/lib*`, `ext/*/<vendored lib>/` or anything listed in `modules/php-src/README.REDIST.BINS`, check its license. If the library is new to the repo, add a row to `THIRD_PARTY.md` and copy its license text unchanged into `LICENSES/`.
- The similarity figure in the first line is what `scripts/similarity.py pair <rust file> <php-src file>` prints: the overlap of the two files in php-src's internal names (its docstring has the definition). `scripts/similarity.py label --min 30` is the rule that labels a file from the figure alone: its most similar php-src source file, at 30% or more, a threshold at which no file of known origin is mislabelled. A low figure is not evidence that a file is original: most ports rename what they take.
- Port behaviour, not text. Function and variable names that mirror C are fine when they help cross-reference, but the notice must come with them.
- Never copy code from `modules/php-rust` or any other project whose license we do not follow.

## Performance
The target is parity or better with `/usr/bin/php8.5`. The standard release build is non-PIE and BOLT-laid-out: `scripts/nopie-build.sh` builds `target/nopie/<host>/release/php` (the multicall binary, with the php-cgi, php-fpm and php-server shims beside it) with `-C relocation-model=static`, then, when LLVM BOLT is installed (`apt install bolt-18`), rewrites its layout (`scripts/bolt-build.sh`; `NOPIE_BOLT=0` leaves it out) from a run of the benchmarks, of Doctrine DBAL (`scripts/train/app.sh`), of a small site and a file with every operation on every kind of operand, both written for this, and of php-src's tests that expect no message (`scripts/train/serve.py`). Fetch DBAL once with `app-tests/run-all-app-tests.sh --fetch-only doctrine-dbal`: without it the build says so and leaves that part out. Measured 26 Dec 2026, CPU time of a round of warm Laravel pages (not trained on; C 15.86 ms): plain build 35.9 ms, non-PIE 34.7, with BOLT trained on the benchmarks alone 34.5, on the benchmarks and DBAL 31.05 (-10%); the executable gives up ASLR for its own image. Profile-guided builds (`scripts/pgo-build.sh`, `PGO_NOPIE=1` for non-PIE; needs `rustup component add llvm-tools`) are opt-in: trained on the benchmarks and php-src tests, without DBAL, they made WordPress +3.7% simulated cycles. Never train PGO or BOLT on WordPress or MediaWiki: they are measurement benchmarks (owner's rule, TODO.md); nor on Laravel, which is measured on too. A plain `cargo build --release` is still the quick build for edit-measure loops. `scripts/acceptance.sh` builds the standard release by default (`ACCEPTANCE_BUILD=plain`, `pgo` or `pgo-nopie` for the others) and runs `perf/bench/acceptance.py`, which counts user-space instructions per workload and compares each count against the **goal**: the instruction counts measured for the C implementation, recorded in `perf/bench/goal.tsv`. The acceptance criterion is one number per workload — candidate instructions ≤ 1.10 × goal — and the check passes only when **every** workload meets it. It has not been run since the old interpreter (our own ops, the tape and the trace JIT) was deleted: user code now runs on C's ops only, without a JIT, and code the compiler to C's ops refuses stops with a fatal error naming it (`ALIGNING_DATA.md` has the state and what is refused). Regenerate the goal with `acceptance.py --record` (measures `/usr/bin/php8.5`). Run the check after touching hot paths: the VM executor and php-runtime value/array/string code. Options: `--filter RX`, `ACCEPTANCE_SET=zend,micro,suite,ops`, `PHP_BIN=<path>` to skip the build. `perf/README.md` explains the measuring method (instruction counts, not wall clock, because the box is loaded). In hot paths, avoid needless allocation, cloning and indirection.

## Parallel work
Several agents work concurrently, one crate each. Only edit files inside your own crate (plus your row(s) in FEATURE_GAP.md). Never edit workspace Cargo.toml; crates are pre-registered. Commit your own crate's files with `git add crates/<yours>` only.

When coordinating subagents on a large task:
- Give each worker its own git worktree and branch, created from one agreed integration commit, and a bounded work package.
- Workers edit and review in parallel but do not build or test. The coordinator integrates all worker commits, then runs one consolidated build plus the affected crate, PHPT and perf checks.
- Only the coordinator updates FEATURE_GAP.md and `phpt-baseline.txt`, from verified results after integration.
- Remove a worktree only once its changes are integrated and it is clean. Never force-remove uncommitted work.
- Run long builds, test suites and phpt runs in the background instead of blocking on them. Never foreground-wait on builds, suites or agents; act on completion notifications and use the wait for reviews, docs and commits.

## Resource limits (the box has OOM-crashed once)
- **Use at most 8 CPUs in total** (owner, 26 Dec 2026; the owner needs the rest of the box): `.cargo/config.toml` caps `cargo` at 8 jobs and test binaries at 8 threads (`RUST_TEST_THREADS`); never override it with a higher `-j`. Run the PHPT runner with `-j 8` (its default is every CPU), and run one heavy job at a time: never a build, a test suite, a PHPT run or a profile alongside another.
- EVERY invocation of `/usr/bin/php8.5` (oracle scripts, fixture generators) MUST pass `-d memory_limit=1G`. Ubuntu's CLI php.ini sets `memory_limit=-1`, and one unbounded script took the machine down. (Our own `php` caps its address space with `RLIMIT_AS` in `crates/php-cli/src/main.rs`.)
- Do not run more than one `cargo test`/`cargo build` at a time from a single agent; do not run the whole php-src suite with `--php /usr/bin/php8.5` (use subsets).

## Test services
- MariaDB 10.11 is installed for ext/mysqli tests: database `test`, user `phptest` / password `phptest` on 127.0.0.1:3306 (set `MYSQL_TEST_HOST=127.0.0.1 MYSQL_TEST_USER=phptest MYSQL_TEST_PASSWD=phptest MYSQL_TEST_DB=test` when running those tests, e.g. via the runner's `--env`). Start/stop with `sudo systemctl start|stop mariadb`.
- Apache 2.4 + apache2-dev (`apxs`) are installed for the mod_php SAPI; keep `apache2` stopped unless testing it. php-src's `sapi/apache2handler/tests` start a private httpd each and skip unless they find the module: set `TEST_APACHE_MODULE=$PWD/target/release/libferricphp_apache2.so` (or the `target/debug` one) and `TEST_APACHE_MPM=prefork` (through the runner's `--env`, or exported); `run-all-tests.sh` sets both.
