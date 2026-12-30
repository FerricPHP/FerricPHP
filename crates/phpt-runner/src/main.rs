// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `phpt-runner`: run php-src `.phpt` tests against a PHP binary.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;

use phpt_runner::baseline::Baseline;
use phpt_runner::discover::{collect, find_srcdir, ConflictResolver, ExtraConflicts};
use phpt_runner::environment::{normalize_env, Environment};
use phpt_runner::ini::{
    default_ini_overwrites, escapeshellarg, IniSettings, E_ALL, NO_EXTENSION_DIR,
};
use phpt_runner::junit::junit_xml;
use phpt_runner::phpt::TestFile;
use phpt_runner::process::Env;
use phpt_runner::report::{
    by_dir, detect_expect_section, dir_table, format_failure_diff, missing_binaries, summary,
    totals, JsonReport,
};
use phpt_runner::result::{Status, TestResult};
use phpt_runner::runner::{
    file_cache_dir, probe_e_all, probe_loads_ini_files, Config, Extensions, FileCache, Runner,
};
use phpt_runner::schedule::{run_jobs, Job};
use phpt_runner::scope::Scope;

/// Run php-src `.phpt` tests (a Rust port of run-tests.php).
#[derive(Debug, Parser)]
#[command(name = "phpt-runner", version)]
#[allow(clippy::struct_excessive_bools)]
struct Cli {
    /// PHP binary to test [default: `$TEST_PHP_EXECUTABLE`, else `php` next to this
    /// runner, e.g. target/debug/php].
    #[arg(long)]
    php: Option<PathBuf>,
    /// CGI binary for tests with --GET--, --POST--, --CGI--, ... sections [default:
    /// `$TEST_PHP_CGI_EXECUTABLE`, else `php-cgi` beside the PHP binary, as run-tests.php
    /// finds it; without one those tests are skipped].
    #[arg(long, value_name = "PATH")]
    php_cgi: Option<PathBuf>,
    /// Do not look for a CGI binary: skip CGI tests with "CGI not available".
    #[arg(long, conflicts_with = "php_cgi")]
    no_cgi: bool,
    /// FPM binary for the sapi/fpm tests [default: `$TEST_PHP_FPM_EXECUTABLE`, else `php-fpm`
    /// beside the PHP binary; without one those tests skip]. tester.inc finds it as
    /// `fpm/php-fpm` two directories above `$TEST_PHP_FPM_EXECUTABLE`, so the runner exports a
    /// path of that shape (`<snapshot>/fpm/php-fpm`).
    #[arg(long, value_name = "PATH")]
    php_fpm: Option<PathBuf>,
    /// Number of parallel workers [default: number of CPUs].
    #[arg(short = 'j', long)]
    jobs: Option<usize>,
    /// Known-failures file. Only failures outside it (or baseline tests that now pass) make the
    /// run fail.
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Rewrite the baseline from this run's failures (entries for tests not run are kept).
    #[arg(long, requires = "baseline")]
    update_baseline: bool,
    /// Only run tests whose path contains this substring (repeatable; any match).
    #[arg(long)]
    filter: Vec<String>,
    /// List the selected tests and exit.
    #[arg(long)]
    list: bool,
    /// Print the diff of each failing test.
    #[arg(long, alias = "diff", visible_alias = "diff")]
    show_diff: bool,
    /// Write a JSON report to this file.
    #[arg(long, value_name = "OUT")]
    json: Option<PathBuf>,
    /// Per-process timeout in seconds (run-tests.php `--set-timeout`).
    #[arg(long, alias = "set-timeout", default_value_t = 60)]
    timeout: u64,
    /// php-src root (working directory of tests) [default: nearest ancestor of the first path
    /// containing run-tests.php].
    #[arg(long)]
    srcdir: Option<PathBuf>,
    /// Extra INI setting passed to every test, like run-tests.php -d (repeatable).
    #[arg(short = 'd', value_name = "NAME=VALUE")]
    ini: Vec<String>,
    /// Only print non-passing result lines.
    #[arg(short, long)]
    quiet: bool,
    /// Do not write .out/.exp/.diff files (or keep the generated .php) for failing tests.
    #[arg(long)]
    no_artifacts: bool,
    /// Group the per-directory summary by the first N path components.
    #[arg(long, value_name = "N")]
    summary_depth: Option<usize>,
    /// Set `SKIP_SLOW_TESTS` for the tests (run-tests.php `-x`).
    #[arg(short = 'x', long)]
    skip_slow: bool,
    /// Set `SKIP_ONLINE_TESTS=1` for the tests (run-tests.php `--offline`; also the default
    /// when the variable is not set).
    #[arg(long, conflicts_with = "online")]
    offline: bool,
    /// Set `SKIP_ONLINE_TESTS=0` for the tests (run-tests.php `--online`).
    #[arg(long)]
    online: bool,
    /// Only print results of these groups, e.g. `-g FAIL,BORK` (run-tests.php `-g`,
    /// `$SHOW_ONLY_GROUPS`) [default: `$SHOW_ONLY_GROUPS` if set]. A timed-out test counts
    /// as `FAIL`, as in run-tests.php.
    #[arg(short = 'g', value_name = "GROUPS", value_delimiter = ',')]
    show_only_groups: Vec<String>,
    /// List the tests that took at least this many milliseconds (run-tests.php
    /// `--show-slow`, its "SLOW TEST SUMMARY").
    #[arg(long, value_name = "MS")]
    show_slow: Option<u64>,
    /// Fill the opcache file cache: every test runs with `opcache.file_cache` set to an
    /// emptied `<tmp>/php-run-tests-file-cache`, `opcache.record_warnings=1` and
    /// `opcache.jit=0`; tests under `ext/opcache` are left out (run-tests.php
    /// `--file-cache-prime`).
    #[arg(long, conflicts_with = "file_cache_use")]
    file_cache_prime: bool,
    /// Run from the file cache a `--file-cache-prime` run filled: its settings plus
    /// `opcache.validate_timestamps=0` (run-tests.php `--file-cache-use`).
    #[arg(long)]
    file_cache_use: bool,
    /// Accepted for run-tests.php command lines: there `-P` tests the binary that runs
    /// run-tests.php; here `--php` (or its default) names the binary.
    #[arg(short = 'P')]
    php_binary_self: bool,
    /// Accepted for run-tests.php command lines: progress is only shown on a terminal.
    #[arg(long)]
    no_progress: bool,
    /// Disable coloured output.
    #[arg(long)]
    no_color: bool,
    /// Scope file listing out-of-scope path prefixes (tests under them are not run and are
    /// excluded from pass rates and the baseline) [default: `phpt-scope.txt` in the php-src
    /// root or one of its ancestors].
    #[arg(long, value_name = "FILE")]
    scope: Option<PathBuf>,
    /// Ignore the scope file: run and count every selected test.
    #[arg(long, conflicts_with = "scope")]
    no_scope: bool,
    /// File listing tests whose host-environment failures count as PASS [default:
    /// `phpt-environment.txt` in the php-src root or one of its ancestors].
    #[arg(long, value_name = "FILE")]
    environment: Option<PathBuf>,
    /// Ignore the environment file: report host-environment failures as FAIL.
    #[arg(long, conflicts_with = "environment")]
    no_environment: bool,
    /// File giving tests conflict keys that php-src does not declare (tests sharing a key
    /// never run at the same time) [default: `phpt-conflicts.txt` in the php-src root or one
    /// of its ancestors].
    #[arg(long, value_name = "FILE")]
    extra_conflicts: Option<PathBuf>,
    /// Ignore the extra conflicts file: schedule by php-src's own conflict keys only.
    #[arg(long, conflicts_with = "extra_conflicts")]
    no_extra_conflicts: bool,
    /// Append each result to this JSON-lines file as soon as it completes; tests already
    /// recorded there are not run again (their recorded results are reused). Makes long runs
    /// resumable after the runner is killed.
    #[arg(long, value_name = "FILE")]
    resume: Option<PathBuf>,
    /// Run the binary in place instead of a private snapshot (by default it is hard-linked or
    /// copied into a temporary directory first, so a concurrent rebuild of e.g.
    /// target/debug/php cannot change or break it mid-run).
    #[arg(long)]
    no_snapshot: bool,
    /// Extra environment variable for every test, e.g. `--env MYSQL_TEST_HOST=127.0.0.1`
    /// (repeatable).
    #[arg(long, value_name = "KEY=VALUE")]
    env: Vec<String>,
    /// Run each test script N times in the same process (`php --repeat N`) and check the
    /// output of the last execution, like run-tests.php --repeat. Exports `SKIP_REPEAT=1`;
    /// tests with `FILE_EXTERNAL`, `CLEAN`, `STDIN` or `CAPTURE_STDIO` sections are skipped.
    #[arg(long, value_name = "N", default_value_t = 1)]
    repeat: u32,
    /// Write a `JUnit` XML report in run-tests.php's format to this file [default:
    /// `$TEST_PHP_JUNIT` if set].
    #[arg(long, value_name = "FILE")]
    junit: Option<PathBuf>,
    /// Test files or directories.
    #[arg(required = true)]
    paths: Vec<PathBuf>,
}

impl Cli {
    /// The file-cache mode asked for, if any.
    fn file_cache(&self) -> Option<FileCache> {
        if self.file_cache_prime {
            Some(FileCache::Prime)
        } else if self.file_cache_use {
            Some(FileCache::Use)
        } else {
            None
        }
    }

    /// run-tests.php `$online`: `Some(false)` for `--offline`, `Some(true)` for `--online`.
    fn online(&self) -> Option<bool> {
        if self.online {
            Some(true)
        } else if self.offline {
            Some(false)
        } else {
            None
        }
    }
}

/// run-tests.php `$SHOW_ONLY_GROUPS`: `-g`, else the environment variable of that name.
fn show_only_groups(cli: &Cli) -> Vec<String> {
    if !cli.show_only_groups.is_empty() {
        return cli.show_only_groups.clone();
    }
    std::env::var("SHOW_ONLY_GROUPS")
        .ok()
        .filter(|v| !v.is_empty())
        .map(|v| v.split(',').map(str::to_string).collect())
        .unwrap_or_default()
}

/// Whether a result of `status` is printed under `-g` (run-tests.php `show_result()`): all
/// of them without the option, else those whose result type is listed. run-tests.php has no
/// result type for a timeout (the test fails), so ours counts as `FAIL`.
fn group_shown(groups: &[String], status: Status) -> bool {
    if groups.is_empty() {
        return true;
    }
    let group = match status {
        Status::Timeout => "FAIL",
        other => other.label(),
    };
    groups.iter().any(|g| g == group)
}

/// run-tests.php's "SLOW TEST SUMMARY" for `--show-slow <ms>`: the tests that took at
/// least that long, slowest first; empty when there are none.
fn slow_summary(results: &[TestResult], min_ms: u64) -> String {
    let mut slow: Vec<&TestResult> = results
        .iter()
        .filter(|r| r.result != Status::OutOfScope && r.duration_ms >= min_ms)
        .collect();
    if slow.is_empty() {
        return String::new();
    }
    slow.sort_by_key(|r| std::cmp::Reverse(r.duration_ms));
    let rule = "=====================================================================\n";
    let mut s = format!(
        "\n{rule}SLOW TEST SUMMARY\n---------------------------------------------------------------------\n"
    );
    for r in slow {
        #[allow(clippy::cast_precision_loss)] // a duration in ms, far below 2^52
        let seconds = r.duration_ms as f64 / 1000.0;
        let _ = writeln!(s, "({seconds:.3} s) {} [{}]", r.name, r.path);
    }
    s.push_str(rule);
    s
}

fn default_php() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TEST_PHP_EXECUTABLE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    ["php", "php-cli"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
}

/// run-tests.php `get_binary()`: a sibling SAPI binary of `php`, either in a php-src build
/// tree (`<dir>/../../<sapi_path>`) or in an installation tree, where every `php` in the
/// binary's name is replaced by `sapi` (so `php8.5` finds `php-cgi8.5`).
fn get_binary(php: &Path, sapi: &str, sapi_path: &str) -> Option<PathBuf> {
    let dir = php.parent().unwrap_or(Path::new("."));
    let tree = dir.join("../..").join(sapi_path);
    if tree.exists() {
        return tree.canonicalize().ok();
    }
    let base = php.file_name()?.to_string_lossy().replace("php", sapi);
    let inst = dir.join(base);
    if inst.exists() {
        return inst.canonicalize().ok();
    }
    None
}

/// The CGI binary: `--php-cgi`, else `$TEST_PHP_CGI_EXECUTABLE`, else `get_binary()` beside
/// `php` (the path as given, before canonicalisation, like run-tests.php).
fn find_php_cgi(cli_value: Option<&Path>, php: &Path) -> Result<Option<PathBuf>, String> {
    let given = cli_value.map(Path::to_path_buf).or_else(|| {
        std::env::var_os("TEST_PHP_CGI_EXECUTABLE")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    });
    match given {
        Some(p) => p
            .canonicalize()
            .map(Some)
            .map_err(|e| format!("invalid CGI executable {}: {e}", p.display())),
        None => Ok(get_binary(php, "php-cgi", "sapi/cgi/php-cgi")),
    }
}

/// The FPM binary: `--php-fpm`, else `$TEST_PHP_FPM_EXECUTABLE`, else `php-fpm` beside `php`
/// (as a php-src build tree's `sapi/fpm/php-fpm` or an installation's sibling).
fn find_php_fpm(cli_value: Option<&Path>, php: &Path) -> Result<Option<PathBuf>, String> {
    let given = cli_value.map(Path::to_path_buf).or_else(|| {
        std::env::var_os("TEST_PHP_FPM_EXECUTABLE")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    });
    match given {
        Some(p) => p
            .canonicalize()
            .map(Some)
            .map_err(|e| format!("invalid FPM executable {}: {e}", p.display())),
        None => Ok(get_binary(php, "php-fpm", "sapi/fpm/php-fpm")),
    }
}

/// Whether tester.inc `findExecutable()` finds `fpm` through `$TEST_PHP_FPM_EXECUTABLE=fpm`:
/// it strips two path components and looks for `fpm/php-fpm` there.
fn fpm_layout_ok(fpm: &Path) -> bool {
    fpm.file_name().is_some_and(|n| n == "php-fpm")
        && fpm
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "fpm")
}

/// The shared probe-cache directory run-tests.php exports as `TEST_PHP_SHARED_CACHE_DIR`
/// (used by `tests/probe_cache.inc`); removed when dropped.
struct SharedProbeCache(PathBuf);

impl SharedProbeCache {
    fn create() -> Option<Self> {
        if std::env::var_os("TEST_PHP_SHARED_CACHE").is_some_and(|v| v == "0") {
            return None;
        }
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() ^ (u64::from(d.subsec_nanos()) << 30));
        for attempt in 0..3u64 {
            let tag = seed ^ (u64::from(std::process::id()) << 40) ^ attempt;
            let dir = std::env::temp_dir().join(format!("php-run-tests-{tag:016x}"));
            let mut builder = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            if builder.create(&dir).is_ok() {
                return Some(SharedProbeCache(dir));
            }
        }
        None
    }
}

impl Drop for SharedProbeCache {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Private hard links (or copies) of the binaries under test; removed when dropped.
struct BinarySnapshot {
    dir: PathBuf,
    /// Snapshot paths, in the order the binaries were given.
    paths: Vec<PathBuf>,
}

impl BinarySnapshot {
    const PREFIX: &'static str = "phpt-runner-bin-";

    /// Remove snapshot directories left behind by runners that were killed (their `Drop` never
    /// ran), identified by the owner pid in the directory name no longer existing.
    fn remove_stale() {
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(Self::PREFIX)) else {
                continue;
            };
            let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<i32>().ok()) else {
                continue;
            };
            let gone = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
                == Err(nix::errno::Errno::ESRCH);
            if gone {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    fn create(binaries: &[&Path]) -> Result<Self, String> {
        Self::remove_stale();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = std::env::temp_dir().join(format!(
            "{}{}-{nanos:08x}",
            Self::PREFIX,
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut snapshot = BinarySnapshot {
            dir,
            paths: Vec::with_capacity(binaries.len()),
        };
        for (i, bin) in binaries.iter().enumerate() {
            let name = bin
                .file_name()
                .map_or_else(|| format!("bin{i}"), |n| n.to_string_lossy().into_owned());
            let mut path = snapshot.dir.join(&name);
            if snapshot.paths.contains(&path) {
                path = snapshot.dir.join(format!("{name}-{i}"));
            }
            if std::fs::hard_link(bin, &path).is_err() {
                std::fs::copy(bin, &path)
                    .map_err(|e| format!("cannot snapshot {}: {e}", bin.display()))?;
            }
            snapshot.paths.push(path);
        }
        Ok(snapshot)
    }

    /// Put `bin` at `rel` inside the snapshot (a hard link or copy, or with `in_place` a
    /// symbolic link to the binary itself).
    fn add_as(&self, bin: &Path, rel: &str, in_place: bool) -> Result<PathBuf, String> {
        let path = self.dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let linked = if in_place {
            std::os::unix::fs::symlink(bin, &path).is_ok()
        } else {
            std::fs::hard_link(bin, &path).is_ok()
        };
        if !linked {
            std::fs::copy(bin, &path)
                .map_err(|e| format!("cannot snapshot {}: {e}", bin.display()))?;
        }
        Ok(path)
    }
}

impl Drop for BinarySnapshot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Things that must stay alive for the whole run.
struct RunGuards {
    _probe_cache: Option<SharedProbeCache>,
    _snapshot: Option<BinarySnapshot>,
    _fpm_layout: Option<BinarySnapshot>,
}

fn base_env(
    php: &Path,
    php_cgi: Option<&Path>,
    php_fpm: Option<&Path>,
    skip_slow: bool,
    online: Option<bool>,
) -> Env {
    let mut env: Env = std::env::vars_os().collect();
    normalize_env(&mut env);
    let mut set = |k: &str, v: OsString| {
        env.insert(OsString::from(k), v);
    };
    if std::env::var_os("TEMP").is_none_or(|t| t.is_empty()) {
        set("TEMP", std::env::temp_dir().into_os_string());
    }
    for k in ["SSH_CLIENT", "SSH_AUTH_SOCK", "SSH_TTY", "SSH_CONNECTION"] {
        set(k, "deleted".into());
    }
    let php_str = php.to_string_lossy();
    set("TEST_PHP_EXECUTABLE", php.as_os_str().to_owned());
    set(
        "TEST_PHP_EXECUTABLE_ESCAPED",
        escapeshellarg(&php_str).into(),
    );
    set(
        "TEST_PHP_CGI_EXECUTABLE",
        php_cgi.map_or_else(OsString::new, |p| p.as_os_str().to_owned()),
    );
    set(
        "TEST_PHP_CGI_EXECUTABLE_ESCAPED",
        escapeshellarg(&php_cgi.map_or_else(String::new, |p| p.to_string_lossy().into_owned()))
            .into(),
    );
    set(
        "TEST_PHP_FPM_EXECUTABLE",
        php_fpm.map_or_else(OsString::new, |p| p.as_os_str().to_owned()),
    );
    set("TEST_PHPDBG_EXECUTABLE", OsString::new());
    set("TEST_PHPDBG_EXECUTABLE_ESCAPED", "''".into());
    // run-tests.php: offline unless `--online` or the variable says otherwise.
    match online {
        Some(true) => set("SKIP_ONLINE_TESTS", "0".into()),
        Some(false) => set("SKIP_ONLINE_TESTS", "1".into()),
        None => {
            if std::env::var_os("SKIP_ONLINE_TESTS").is_none() {
                set("SKIP_ONLINE_TESTS", "1".into());
            }
        }
    }
    if !(std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal())
    {
        set("SKIP_IO_CAPTURE_TESTS", "1".into());
    }
    if skip_slow {
        set("SKIP_SLOW_TESTS", "1".into());
    }
    env
}

fn colorize(status: Status, enabled: bool) -> String {
    if !enabled {
        return status.label().to_string();
    }
    let color = match status {
        Status::Pass => "1;32",
        Status::Fail | Status::Bork | Status::Timeout => "1;31",
        _ => "1;33",
    };
    format!("\x1b[{color}m{}\x1b[0m", status.label())
}

/// Prints one result line. On a terminal (`live`) a PASS or SKIP line ends
/// in `\r` instead of `\n`, so they overwrite each other as a progress line and
/// only other results stay on screen; every line first clears the one it
/// overwrites. Piped or redirected output keeps one line per result, so
/// filters like `grep -v PASS` still see each result.
fn print_result(
    r: &TestResult,
    cli: &Cli,
    groups: &[String],
    color: bool,
    live: bool,
    show_diff: bool,
    srcdir: &Path,
) {
    if cli.quiet && matches!(r.result, Status::Pass | Status::Skip) {
        return;
    }
    if !group_shown(groups, r.result) {
        return;
    }
    let mut out = std::io::stdout().lock();
    if live {
        let _ = write!(out, "\r\x1b[2K");
    }
    let text = format!(
        "{} {} [{}] {}",
        colorize(r.result, color),
        r.name,
        r.path,
        r.info
    );
    if live && matches!(r.result, Status::Pass | Status::Skip) {
        let _ = write!(out, "{text}\r");
        let _ = out.flush();
        return;
    }
    let _ = writeln!(out, "{text}");
    if show_diff && r.result.is_failure() {
        if let Some(diff) = &r.diff {
            let expect_section = detect_expect_section(srcdir, &r.path);
            let formatted = format_failure_diff(diff, expect_section, color);
            let _ = writeln!(
                out,
                "\n========DIFF========\n{}\n========DONE========",
                formatted.trim_end()
            );
        } else if r.result == Status::Timeout {
            let expect_section = detect_expect_section(srcdir, &r.path);
            let _ = writeln!(
                out,
                "\n========DIFF========\n--- {expect_section}\n+++ ACTUAL\n** ERROR: process timed out **\n========DONE========"
            );
        }
    }
}

/// Resolve the selected tests and the php-src root.
fn select_tests(cli: &Cli) -> Result<(Vec<PathBuf>, PathBuf), String> {
    let mut tests = collect(&cli.paths)?;
    let srcdir = match &cli.srcdir {
        Some(s) => s.canonicalize().map_err(|e| format!("--srcdir: {e}"))?,
        None => {
            if let Some(dir) = tests.first().and_then(|t| find_srcdir(t)) {
                dir
            } else {
                let cwd = std::env::current_dir()
                    .map_err(|_| "cannot determine php-src root; pass --srcdir")?;
                // The scope, baseline, environment and conflict lists are keyed by paths
                // relative to the php-src root, and tests run with it as their working
                // directory: a wrong root fails tests for no reason of theirs.
                eprintln!(
                    "warning: no run-tests.php above the tests, so the php-src root is unknown; \
                     using the current directory {} (pass --srcdir <php-src root>)",
                    cwd.display()
                );
                cwd
            }
        }
    };
    if !cli.filter.is_empty() {
        tests.retain(|t| {
            let s = shortname(t, &srcdir);
            cli.filter.iter().any(|f| s.contains(f.as_str()))
        });
    }
    if cli.file_cache().is_some() {
        // run-tests.php: "Automatically skip opcache tests in --file-cache and --preload
        // mode, because opcache generally expects these to run under a default
        // configuration."
        tests.retain(|t| !t.to_string_lossy().contains("ext/opcache"));
    }
    Ok((tests, srcdir))
}

fn shortname(path: &Path, srcdir: &Path) -> String {
    path.strip_prefix(srcdir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Load the scope file (explicit `--scope`, else the default one if present).
fn load_scope(cli: &Cli, srcdir: &Path) -> Result<Option<(Scope, PathBuf)>, String> {
    if cli.no_scope {
        return Ok(None);
    }
    let Some(path) = cli.scope.clone().or_else(|| Scope::find_default(srcdir)) else {
        return Ok(None);
    };
    let scope = Scope::load(&path)
        .map_err(|e| format!("cannot read scope file {}: {e}", path.display()))?;
    Ok(Some((scope, path)))
}

/// Load the extra conflicts file (explicit `--extra-conflicts`, else the default one if
/// present).
fn load_extra_conflicts(cli: &Cli, srcdir: &Path) -> Result<ExtraConflicts, String> {
    if cli.no_extra_conflicts {
        return Ok(ExtraConflicts::default());
    }
    let Some(path) = cli
        .extra_conflicts
        .clone()
        .or_else(|| ExtraConflicts::find_default(srcdir))
    else {
        return Ok(ExtraConflicts::default());
    };
    ExtraConflicts::load(&path)
        .map_err(|e| format!("cannot read extra conflicts file {}: {e}", path.display()))
}

/// Load the environment file (explicit `--environment`, else the default one if present).
fn load_environment(cli: &Cli, srcdir: &Path) -> Result<Option<(Environment, String)>, String> {
    if cli.no_environment {
        return Ok(None);
    }
    let Some(path) = cli
        .environment
        .clone()
        .or_else(|| Environment::find_default(srcdir))
    else {
        return Ok(None);
    };
    let env = Environment::load(&path)
        .map_err(|e| format!("cannot read environment file {}: {e}", path.display()))?;
    let file_name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(Some((env, file_name)))
}

/// Remove failure artifacts (`.exp`, `.out`, `.diff`, `.php`) written for a test whose
/// failure was converted to `PASS` by the environment file.
fn remove_failure_artifacts(srcdir: &Path, rel_path: &str) {
    let full = srcdir.join(rel_path);
    let stem = full
        .to_str()
        .and_then(|s| s.strip_suffix("phpt"))
        .map(PathBuf::from);
    if let Some(prefix) = stem {
        let prefix = prefix.into_os_string();
        for ext in ["exp", "out", "diff", "php"] {
            let mut p = prefix.clone();
            p.push(ext);
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Split off out-of-scope tests, returning their (not run) results.
fn apply_scope(
    tests: &mut Vec<PathBuf>,
    srcdir: &Path,
    scope: Option<&(Scope, PathBuf)>,
) -> Vec<TestResult> {
    let Some((scope, scope_path)) = scope else {
        return Vec::new();
    };
    let (out, keep): (Vec<PathBuf>, Vec<PathBuf>) = std::mem::take(tests)
        .into_iter()
        .partition(|t| scope.is_out_of_scope(&shortname(t, srcdir)));
    *tests = keep;
    let file_name = scope_path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    out.iter()
        .map(|t| TestResult {
            path: shortname(t, srcdir),
            name: TestFile::load(t, false)
                .map(|f| f.name())
                .unwrap_or_default(),
            result: Status::OutOfScope,
            info: format!("reason: out of scope ({file_name})"),
            duration_ms: 0,
            diff: None,
            title: None,
            junit_message: None,
        })
        .collect()
}

/// Locate the PHP binary, build the base environment and probe extensions. The returned probe
/// cache directory must outlive the run.
fn make_runner(cli: &Cli, srcdir: &Path) -> Result<(Runner, RunGuards), String> {
    let given_php = cli
        .php
        .clone()
        .or_else(default_php)
        .ok_or("no PHP binary found: build php-cli (target/debug/php) or pass --php <path>")?;
    let php = given_php
        .canonicalize()
        .map_err(|e| format!("invalid PHP executable {}: {e}", given_php.display()))?;
    let php_cgi = if cli.no_cgi {
        None
    } else {
        find_php_cgi(cli.php_cgi.as_deref(), &given_php)?
    };
    let snapshot = if cli.no_snapshot {
        None
    } else {
        let mut binaries = vec![php.as_path()];
        binaries.extend(php_cgi.as_deref());
        Some(BinarySnapshot::create(&binaries)?)
    };
    let (php, php_cgi) = match &snapshot {
        Some(s) => (s.paths[0].clone(), s.paths.get(1).cloned()),
        None => (php, php_cgi),
    };
    let mut fpm_layout = None;
    let php_fpm = match find_php_fpm(cli.php_fpm.as_deref(), &given_php)? {
        Some(fpm) => match &snapshot {
            Some(s) => Some(s.add_as(&fpm, "fpm/php-fpm", false)?),
            None if fpm_layout_ok(&fpm) => Some(fpm),
            None => {
                let layout = BinarySnapshot::create(&[])?;
                let path = layout.add_as(&fpm, "fpm/php-fpm", true)?;
                fpm_layout = Some(layout);
                Some(path)
            }
        },
        None => None,
    };

    let mut env = base_env(
        &php,
        php_cgi.as_deref(),
        php_fpm.as_deref(),
        cli.skip_slow,
        cli.online(),
    );
    if cli.repeat > 1 {
        env.insert("SKIP_REPEAT".into(), "1".into());
    }
    for kv in &cli.env {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| format!("--env {kv}: expected KEY=VALUE"))?;
        env.insert(k.into(), v.into());
    }
    let e_all = probe_e_all(&php, &env, srcdir).unwrap_or(E_ALL);
    let mut ini_overwrites = default_ini_overwrites(e_all);
    if !probe_loads_ini_files(&php, &env, srcdir) {
        ini_overwrites.push(format!("extension_dir={NO_EXTENSION_DIR}"));
    }
    ini_overwrites.extend(cli.ini.iter().cloned());
    env.remove(&OsString::from("TEST_PHP_SHARED_CACHE_DIR"));
    let probe_cache = SharedProbeCache::create();
    if let Some(cache) = &probe_cache {
        env.insert(
            "TEST_PHP_SHARED_CACHE_DIR".into(),
            cache.0.clone().into_os_string(),
        );
    }
    let mut probe_ini = IniSettings::new();
    probe_ini.apply_lines(ini_overwrites.iter().map(String::as_str));
    let extensions = Extensions::probe(&php, &probe_ini.to_arguments(), &env, srcdir)
        .unwrap_or_else(|| {
            eprintln!(
                "warning: could not query loaded extensions from {}; tests with --EXTENSIONS-- \
                 will be skipped",
                php.display()
            );
            Extensions::default()
        });
    let runner = Runner::new(Config {
        php,
        php_cgi,
        srcdir: srcdir.to_path_buf(),
        timeout: Duration::from_secs(cli.timeout),
        env,
        ini_overwrites,
        write_artifacts: !cli.no_artifacts,
        extensions,
        repeat: cli.repeat,
        file_cache: cli.file_cache(),
    });
    Ok((
        runner,
        RunGuards {
            _probe_cache: probe_cache,
            _snapshot: snapshot,
            _fpm_layout: fpm_layout,
        },
    ))
}

/// Run all tests in parallel, printing result lines as they complete.
/// Results already recorded in the `--resume` log (unparsable lines are ignored).
fn load_resume_log(path: &Path) -> Result<Vec<TestResult>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn execute(
    cli: &Cli,
    runner: &Runner,
    tests: &[PathBuf],
    environment: Option<&(Environment, String)>,
    extra_conflicts: &ExtraConflicts,
    mut log: Option<&mut std::fs::File>,
    keep_diffs: bool,
) -> Vec<TestResult> {
    let mut resolver = ConflictResolver::default();
    let jobs: Vec<Job> = tests
        .iter()
        .map(|t| {
            let mut conflicts = resolver.conflicts_for(t);
            conflicts.extend_from_slice(extra_conflicts.keys_for(&runner.shortname(t)));
            Job {
                path: t.clone(),
                conflicts,
            }
        })
        .collect();
    let workers = cli.jobs.unwrap_or_else(|| {
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
    });
    let live = std::io::stdout().is_terminal();
    let color = !cli.no_color && std::env::var_os("NO_COLOR").is_none() && live;
    let show_diff = cli.show_diff || tests.len() == 1;
    let groups = show_only_groups(cli);
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    println!(
        "Running {} test{} with {} using {} worker{}",
        tests.len(),
        plural(tests.len()),
        runner.config().php.display(),
        workers,
        plural(workers)
    );
    let mut results: Vec<TestResult> = Vec::with_capacity(tests.len());
    run_jobs(
        jobs,
        workers,
        |job| runner.run_file(&job.path),
        |batch| {
            for mut r in batch {
                if let Some((env, file_name)) = environment {
                    if env.apply_one(&mut r, file_name) && !cli.no_artifacts {
                        remove_failure_artifacts(&runner.config().srcdir, &r.path);
                    }
                }
                print_result(
                    &r,
                    cli,
                    &groups,
                    color,
                    live,
                    show_diff,
                    &runner.config().srcdir,
                );
                // Diffs can be large; they were printed (and written to .diff) already. A `JUnit`
                // report embeds them, so they are kept for it.
                if !keep_diffs {
                    r.diff = None;
                }
                if let Some(log) = log.as_deref_mut() {
                    if let Ok(line) = serde_json::to_string(&r) {
                        let _ = writeln!(log, "{line}");
                    }
                }
                results.push(r);
            }
        },
    );
    if live {
        // Clear the last PASS/SKIP progress line before the summary.
        print!("\r\x1b[2K");
        let _ = std::io::stdout().flush();
    }
    results
}

/// Compare with (or update) the baseline and choose the exit code.
fn check_baseline(cli: &Cli, results: &[TestResult]) -> Result<ExitCode, String> {
    let Some(baseline_path) = &cli.baseline else {
        let failed = results.iter().any(|r| r.result.is_failure());
        return Ok(if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    };
    let baseline = Baseline::load(baseline_path)
        .map_err(|e| format!("cannot read baseline {}: {e}", baseline_path.display()))?;
    if cli.update_baseline {
        let updated = baseline.updated(results);
        updated
            .save(baseline_path)
            .map_err(|e| format!("cannot write baseline {}: {e}", baseline_path.display()))?;
        println!(
            "Baseline {} updated: {} known failures (was {}).",
            baseline_path.display(),
            updated.len(),
            baseline.len()
        );
        return Ok(ExitCode::SUCCESS);
    }
    let cmp = baseline.compare(results);
    for p in &cmp.new_failures {
        println!("NEW FAILURE {p}");
    }
    for p in &cmp.unexpected_passes {
        println!("UNEXPECTED PASS {p} (remove it from the baseline)");
    }
    println!(
        "Baseline: {} new failure(s), {} unexpected pass(es).",
        cmp.new_failures.len(),
        cmp.unexpected_passes.len()
    );
    Ok(if cmp.is_regression() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// The `--json` and `--junit` reports of a finished run.
fn write_reports(
    cli: &Cli,
    runner: &Runner,
    srcdir: &Path,
    results: &[TestResult],
    junit_path: Option<&Path>,
) -> Result<(), String> {
    if let Some(path) = &cli.json {
        let report = JsonReport::new(
            runner.config().php.to_string_lossy().into_owned(),
            srcdir.to_string_lossy().into_owned(),
            results,
        );
        let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    if let Some(path) = junit_path {
        std::fs::write(path, junit_xml(results, srcdir))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

/// run-tests.php before a priming run: `rmdir_recursive($cache_dir); mkdir($cache_dir,
/// recursive: true);`.
fn empty_file_cache() -> Result<(), String> {
    let dir = file_cache_dir();
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot empty {}: {e}", dir.display())),
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

fn run(cli: &Cli) -> Result<ExitCode, String> {
    let (mut tests, srcdir) = select_tests(cli)?;
    let scope = load_scope(cli, &srcdir)?;
    let environment = load_environment(cli, &srcdir)?;
    let extra_conflicts = load_extra_conflicts(cli, &srcdir)?;
    let out_of_scope = apply_scope(&mut tests, &srcdir, scope.as_ref());
    if cli.list {
        for t in &tests {
            println!("{}", shortname(t, &srcdir));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if tests.is_empty() && out_of_scope.is_empty() {
        println!("No tests found.");
        return Ok(ExitCode::SUCCESS);
    }
    if let Some((scope_obj, path)) = &scope {
        if !out_of_scope.is_empty() {
            println!(
                "{} test(s) out of scope per {} ({} prefixes); not run",
                out_of_scope.len(),
                path.display(),
                scope_obj.prefixes().len()
            );
        }
    }
    let (runner, _guards) = make_runner(cli, &srcdir)?;
    if cli.file_cache() == Some(FileCache::Prime) {
        empty_file_cache()?;
    }

    let mut previous = Vec::new();
    let mut log = None;
    if let Some(path) = &cli.resume {
        previous = load_resume_log(path)?;
        let selected: std::collections::HashSet<String> =
            tests.iter().map(|t| shortname(t, &srcdir)).collect();
        previous.retain(|r| selected.contains(&r.path));
        let done: std::collections::HashSet<&str> =
            previous.iter().map(|r| r.path.as_str()).collect();
        tests.retain(|t| !done.contains(shortname(t, &srcdir).as_str()));
        let reused = previous.len();
        if reused > 0 {
            println!(
                "Resuming: {reused} result(s) reused from {}",
                path.display()
            );
        }
        log = Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| format!("cannot open {}: {e}", path.display()))?,
        );
    }

    let junit_path = cli.junit.clone().or_else(|| {
        std::env::var_os("TEST_PHP_JUNIT")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    });
    if let Some(path) = &junit_path {
        // Like run-tests.php, fail before running anything if the report cannot be written.
        std::fs::File::create(path)
            .map_err(|e| format!("Failed to open {} for writing: {e}", path.display()))?;
    }
    let start = Instant::now();
    if let Some((env, file_name)) = &environment {
        env.apply(&mut previous, file_name);
    }
    let mut results = execute(
        cli,
        &runner,
        &tests,
        environment.as_ref(),
        &extra_conflicts,
        log.as_mut(),
        junit_path.is_some(),
    );
    results.append(&mut previous);
    results.extend(out_of_scope);
    let elapsed = start.elapsed().as_secs_f64();

    let total = totals(&results);
    println!();
    print!(
        "{}",
        dir_table(&by_dir(&results, cli.summary_depth), &total)
    );
    print!("{}", summary(&total, elapsed));
    print!("{}", missing_binaries(&results));
    if let Some(min_ms) = cli.show_slow {
        print!("{}", slow_summary(&results, min_ms));
    }

    write_reports(cli, &runner, &srcdir, &results, junit_path.as_deref())?;
    check_baseline(cli, &results)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_cgi_found_beside_php() {
        let dir =
            std::env::temp_dir().join(format!("phpt-runner-get-binary-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["php8.5", "php-cgi8.5", "php"] {
            std::fs::write(bin.join(name), "").unwrap();
        }
        let canon = |p: PathBuf| p.canonicalize().unwrap();
        assert_eq!(
            get_binary(&bin.join("php8.5"), "php-cgi", "sapi/cgi/php-cgi"),
            Some(canon(bin.join("php-cgi8.5")))
        );
        // `php` has no sibling `php-cgi` yet.
        assert_eq!(
            get_binary(&bin.join("php"), "php-cgi", "sapi/cgi/php-cgi"),
            None
        );
        // A php-src build tree wins: <dir>/../../sapi/cgi/php-cgi.
        let tree = dir.join("sapi/cli");
        std::fs::create_dir_all(dir.join("sapi/cgi")).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(dir.join("sapi/cgi/php-cgi"), "").unwrap();
        assert_eq!(
            get_binary(&tree.join("php"), "php-cgi", "sapi/cgi/php-cgi"),
            Some(canon(dir.join("sapi/cgi/php-cgi")))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cgi_executable_exported() {
        let env = base_env(
            Path::new("/x/php"),
            Some(Path::new("/x/php-cgi")),
            None,
            false,
            None,
        );
        assert_eq!(
            env[&OsString::from("TEST_PHP_CGI_EXECUTABLE")],
            "/x/php-cgi"
        );
        assert_eq!(
            env[&OsString::from("TEST_PHP_CGI_EXECUTABLE_ESCAPED")],
            "'/x/php-cgi'"
        );
        let env = base_env(Path::new("/x/php"), None, None, false, None);
        assert_eq!(env[&OsString::from("TEST_PHP_CGI_EXECUTABLE")], "");
        assert_eq!(
            env[&OsString::from("TEST_PHP_CGI_EXECUTABLE_ESCAPED")],
            "''"
        );
        assert_eq!(env[&OsString::from("TEST_PHP_FPM_EXECUTABLE")], "");
    }

    /// php-src's CI command line (`.github/actions/test-linux`) parses, option for option.
    #[test]
    fn run_tests_php_command_line_is_accepted() {
        let cli = Cli::try_parse_from([
            "phpt-runner",
            "-P",
            "-q",
            "--repeat",
            "2",
            "-d",
            "opcache.enable_cli=1",
            "-d",
            "opcache.jit=tracing",
            "-j4",
            "-g",
            "FAIL,BORK,LEAK,XLEAK",
            "--no-progress",
            "--offline",
            "--show-diff",
            "--show-slow",
            "1000",
            "--set-timeout",
            "120",
            "-x",
            "--file-cache-use",
            "Zend/tests",
        ])
        .expect("parses");
        assert!(cli.quiet && cli.show_diff && cli.skip_slow && cli.no_progress);
        assert!(cli.php_binary_self);
        assert_eq!(cli.repeat, 2);
        assert_eq!(cli.jobs, Some(4));
        assert_eq!(cli.timeout, 120);
        assert_eq!(cli.show_slow, Some(1000));
        assert_eq!(cli.show_only_groups, ["FAIL", "BORK", "LEAK", "XLEAK"]);
        assert_eq!(cli.online(), Some(false));
        assert_eq!(cli.file_cache(), Some(FileCache::Use));
        assert_eq!(cli.ini, ["opcache.enable_cli=1", "opcache.jit=tracing"]);

        let cli = Cli::try_parse_from(["phpt-runner", "--online", "--file-cache-prime", "t"])
            .expect("parses");
        assert_eq!(cli.online(), Some(true));
        assert_eq!(cli.file_cache(), Some(FileCache::Prime));
        assert_eq!(cli.timeout, 60);
        // The two members of each pair exclude each other.
        assert!(Cli::try_parse_from(["phpt-runner", "--online", "--offline", "t"]).is_err());
        assert!(Cli::try_parse_from([
            "phpt-runner",
            "--file-cache-prime",
            "--file-cache-use",
            "t"
        ])
        .is_err());
    }

    /// run-tests.php: `--online` and `--offline` set `SKIP_ONLINE_TESTS` to 0 and 1 whatever
    /// the environment says.
    #[test]
    fn online_and_offline_set_skip_online_tests() {
        let env = base_env(Path::new("/x/php"), None, None, false, Some(true));
        assert_eq!(env[&OsString::from("SKIP_ONLINE_TESTS")], "0");
        let env = base_env(Path::new("/x/php"), None, None, false, Some(false));
        assert_eq!(env[&OsString::from("SKIP_ONLINE_TESTS")], "1");
        let env = base_env(Path::new("/x/php"), None, None, true, None);
        assert_eq!(env[&OsString::from("SKIP_SLOW_TESTS")], "1");
    }

    /// run-tests.php `show_result()`: with `-g` only the listed result types are printed.
    #[test]
    fn show_only_groups_filters_result_lines() {
        let groups: Vec<String> = ["FAIL", "BORK", "LEAK", "XLEAK"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert!(group_shown(&groups, Status::Fail));
        assert!(group_shown(&groups, Status::Bork));
        // A timeout is a failed test in run-tests.php.
        assert!(group_shown(&groups, Status::Timeout));
        for hidden in [Status::Pass, Status::Skip, Status::Xfail, Status::Warn] {
            assert!(!group_shown(&groups, hidden), "{hidden:?}");
        }
        // Without the option everything is shown.
        assert!(group_shown(&[], Status::Pass));
    }

    /// run-tests.php's summary: `(%.3f s) name [file]`, slowest first, between rules.
    #[test]
    fn slow_summary_lists_the_slow_tests_slowest_first() {
        let result = |path: &str, name: &str, ms: u64, status: Status| TestResult {
            path: path.to_string(),
            name: name.to_string(),
            result: status,
            info: String::new(),
            duration_ms: ms,
            diff: None,
            title: None,
            junit_message: None,
        };
        let results = [
            result("a/quick.phpt", "quick", 12, Status::Pass),
            result("a/slow.phpt", "slow one", 1500, Status::Pass),
            result("a/slower.phpt", "slower one", 2250, Status::Fail),
            result("a/out.phpt", "not run", 0, Status::OutOfScope),
        ];
        let rule = "=====================================================================\n";
        assert_eq!(
            slow_summary(&results, 1000),
            format!(
                "\n{rule}SLOW TEST SUMMARY\n\
                 ---------------------------------------------------------------------\n\
                 (2.250 s) slower one [a/slower.phpt]\n(1.500 s) slow one [a/slow.phpt]\n{rule}"
            )
        );
        assert_eq!(slow_summary(&results, 5000), "");
    }

    #[test]
    fn fpm_layout_is_what_tester_inc_finds() {
        assert!(fpm_layout_ok(Path::new("/tmp/snap/fpm/php-fpm")));
        assert!(!fpm_layout_ok(Path::new("/x/target/debug/php-fpm")));
        assert!(!fpm_layout_ok(Path::new("/x/fpm/php-fpm8.5")));
        let env = base_env(
            Path::new("/x/php"),
            None,
            Some(Path::new("/s/fpm/php-fpm")),
            false,
            None,
        );
        assert_eq!(
            env[&OsString::from("TEST_PHP_FPM_EXECUTABLE")],
            "/s/fpm/php-fpm"
        );
    }

    #[test]
    fn snapshot_places_fpm_under_fpm_dir() {
        let src = std::env::temp_dir().join(format!("phpt-fpm-src-{}", std::process::id()));
        std::fs::write(&src, "x").unwrap();
        let snap = BinarySnapshot::create(&[]).unwrap();
        let p = snap.add_as(&src, "fpm/php-fpm", false).unwrap();
        assert!(fpm_layout_ok(&p));
        assert_eq!(std::fs::read(&p).unwrap(), b"x");
        let dir = snap.dir.clone();
        drop(snap);
        assert!(!dir.exists());
        let _ = std::fs::remove_file(&src);
    }
}
