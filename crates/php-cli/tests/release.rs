// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The request VM's release: discarded on the exit path (`Vm::discard`,
//! php-src's fast shutdown), dropped when another request follows
//! (`--repeat`, `-l` over several files). Everything a script left behind
//! must still reach its destination.

use std::path::PathBuf;
use std::process::{Command, Output};

fn php(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(args)
        .output()
        .expect("spawn php")
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("php-cli-release-{}-{name}", std::process::id()))
}

#[test]
fn exit_status_and_output_survive_the_discard() {
    let out = php(&["-r", "echo 'x'; exit(3);"]);
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(out.stdout, b"x");
}

#[test]
fn streams_left_open_by_statics_globals_and_closures_are_complete_at_exit() {
    let files: Vec<PathBuf> = ["class", "static", "global"]
        .iter()
        .map(|n| temp(&format!("{n}.txt")))
        .collect();
    let script = temp("streams.php");
    let (class, stat, global) = (files[0].display(), files[1].display(), files[2].display());
    std::fs::write(
        &script,
        format!(
            "<?php
class Keep {{ public static $f; }}
Keep::$f = fopen('{class}', 'w'); fwrite(Keep::$f, \"class\\n\");
function holder() {{ static $f; $f = fopen('{stat}', 'w'); fwrite($f, \"static\\n\"); }}
holder();
$g = fopen('{global}', 'w'); fwrite($g, \"global\\n\");
register_shutdown_function(function () use ($g) {{ fwrite($g, \"shutdown\\n\"); }});
echo 'done';
"
        ),
    )
    .unwrap();
    let out = php(&[script.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        out.stdout,
        b"done",
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let contents: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    assert_eq!(contents, ["class\n", "static\n", "global\nshutdown\n"]);
    for f in files.iter().chain(std::iter::once(&script)) {
        let _ = std::fs::remove_file(f);
    }
}

#[test]
fn repeat_runs_the_request_again_in_a_fresh_vm() {
    let out = php(&[
        "--repeat",
        "2",
        "-r",
        "echo defined('X') ? 'again' : 'first'; define('X', 1);",
    ]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Executing for the first time...\nfirstFinished execution, repeating...\nfirst"
    );
}

/// Each repeat is a request of its own, whose objects are numbered from 1
/// as in php-src (`php8.5 --repeat 3` prints 2 every time): the objects the
/// previous run's function and method statics held are freed with its VM,
/// not handed out again to the next run's `new` in the order the drop freed
/// them (2, then 1, then 3 before this was fixed).
#[test]
fn repeat_numbers_each_requests_objects_from_one() {
    let out = php(&[
        "--repeat",
        "3",
        "-r",
        "function f($v = null) { static $x = null; if ($v !== null) { $x = $v; } return $x; } \
         class K { function m($v = null) { static $y = null; if ($v !== null) { $y = $v; } return $y; } } \
         f(new stdClass); (new K)->m(new stdClass); echo spl_object_id(new stdClass), \"\\n\";",
    ]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Executing for the first time...\n2\nFinished execution, repeating...\n2\n\
         Finished execution, repeating...\n2\n"
    );
}

/// The request's stream wrapper and filter registrations end with it
/// (`php_shutdown_stream_hashes()`): the second run registers `test://` and
/// the filter again and finds `data://` back, as `php8.5 --repeat 2` does.
/// Before, the second run got "Protocol test:// is already defined", "Unable
/// to unregister protocol data://" and `false` three times.
#[test]
fn repeat_starts_from_the_startup_stream_wrappers_and_filters() {
    let out = php(&[
        "--repeat",
        "2",
        "-r",
        "class W { public $context; function stream_open($p, $m, $o, &$op) { return true; } \
         function stream_eof() { return true; } } \
         var_dump(stream_wrapper_register(\"test\", \"W\")); \
         var_dump(stream_wrapper_unregister(\"data\")); \
         echo in_array(\"data\", stream_get_wrappers()) ? \"data\" : \"no data\", \"\\n\"; \
         class F extends php_user_filter {} \
         var_dump(stream_filter_register(\"myfilter\", \"F\"));",
    ]);
    assert!(out.status.success());
    let run = "bool(true)\nbool(true)\nno data\nbool(true)\n";
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("Executing for the first time...\n{run}Finished execution, repeating...\n{run}")
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// `PHP_RSHUTDOWN(basic)` puts back the value each `putenv()` name had
/// before the request (`BG(putenv_ht)`, `php_putenv_destructor`), and
/// `php_stream_error_state_cleanup()` drops the stored stream errors: the
/// second run sees what the first saw. php8.5 prints `bool(false)` and
/// `string(4) "orig"` in both runs; the stored errors are php-src master's
/// (main/streams/stream_errors.c).
#[test]
fn repeat_starts_from_the_startup_environment_and_no_stored_stream_errors() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "--repeat", "2", "-r"])
        .arg(
            "var_dump(getenv('PHP_CLI_RELEASE_UNSET')); \
             putenv('PHP_CLI_RELEASE_UNSET=value'); putenv('PHP_CLI_RELEASE_UNSET='); \
             var_dump(getenv('PHP_CLI_RELEASE_PRESET')); \
             putenv('PHP_CLI_RELEASE_PRESET=a'); putenv('PHP_CLI_RELEASE_PRESET=b'); \
             var_dump(count(stream_last_errors())); \
             $c = stream_context_create(['stream' => ['error_mode' => StreamErrorMode::Silent, \
             'error_store' => StreamErrorStore::All]]); \
             fopen('php://nonexistent', 'r', false, $c); \
             var_dump(count(stream_last_errors()));",
        )
        .env_remove("PHP_CLI_RELEASE_UNSET")
        .env("PHP_CLI_RELEASE_PRESET", "orig")
        .output()
        .expect("spawn php");
    assert!(out.status.success());
    let run = "bool(false)\nstring(4) \"orig\"\nint(0)\nint(1)\n";
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("Executing for the first time...\n{run}Finished execution, repeating...\n{run}")
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// php-src starts its modules before `do_cli()` reads its arguments: what
/// a module reports at startup comes first, once, whatever the run then
/// does. Output of php8.5 for each command line (its version banner aside).
#[test]
fn module_startup_warnings_come_before_everything_a_run_prints() {
    let warning = "\nWarning: PHP Startup: session.gc_probability must be greater than or equal \
                   to 0 in Unknown on line 0\n";
    let bad = ["-d", "session.gc_probability=-1"];
    // A script that cannot be opened.
    let out = php(&[bad[0], bad[1], "/nonexistent/php-cli-release.php"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), warning);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "Could not open input file: /nonexistent/php-cli-release.php\n"
    );
    assert_eq!(out.status.code(), Some(1));
    // `-v`.
    let out = php(&[bad[0], bad[1], "-v"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.starts_with(&format!("{warning}PHP ")), "{text}");
    // `--repeat`: ahead of the first line, and not again for the second run.
    let out = php(&[bad[0], bad[1], "--repeat", "2", "-r", "echo \"run\\n\";"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "{warning}Executing for the first time...\nrun\nFinished execution, repeating...\nrun\n"
        )
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn lint_checks_every_file_given() {
    let good = temp("good.php");
    let bad = temp("bad.php");
    std::fs::write(&good, "<?php echo 1;").unwrap();
    std::fs::write(&bad, "<?php echo ;").unwrap();
    let out = php(&["-l", good.to_str().unwrap(), bad.to_str().unwrap()]);
    let s = String::from_utf8_lossy(&out.stdout);
    let good_line = format!("No syntax errors detected in {}\n", good.display());
    let bad_line = format!("Errors parsing {}\n", bad.display());
    assert!(s.contains(&good_line), "{s}");
    assert!(s.contains(&bad_line), "{s}");
    assert_eq!(out.status.code(), Some(255));
    let _ = std::fs::remove_file(&good);
    let _ = std::fs::remove_file(&bad);
}

/// `php -l` is `php_lint_script`: the whole compile, with the diagnostics
/// reported by the engine. A compile error the compiler (not the parser)
/// raises fails the lint, with the fatal error backtrace
/// `fatal_error_backtraces=On` gives a frameless fatal error (`#0 {main}`),
/// and `display_errors=stderr` takes php_error_cb's stderr format.
#[test]
fn lint_reports_compile_errors_through_the_engine() {
    let file = temp("isset.php");
    std::fs::write(&file, "<?php function f() { return isset(f()); }").unwrap();
    let path = file.to_str().unwrap();
    let message = format!(
        "Fatal error: Cannot use isset() on the result of an expression (you can use \"null !== expression\" instead) in {path} on line 1\nStack trace:\n#0 {{main}}\n"
    );
    let out = php(&["-l", path]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("\n{message}Errors parsing {path}\n")
    );
    assert_eq!(out.status.code(), Some(255));
    let out = php(&["-d", "display_errors=stderr", "-l", path]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("Errors parsing {path}\n")
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), message);
    assert_eq!(out.status.code(), Some(255));
    let _ = std::fs::remove_file(&file);
}

/// `mb_regex_set_options()` sets module globals (`MBREX(regex_default_options)`,
/// `_syntax`) that `PHP_GINIT(mb_regex)` initialises once per thread and no
/// request resets: php8.5's second run finds the first run's options.
#[test]
fn repeat_keeps_the_default_mbregex_options() {
    let out = php(&[
        "--repeat",
        "2",
        "-r",
        "var_dump(@mb_regex_set_options()); @mb_regex_set_options('i');",
    ]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Executing for the first time...\nstring(2) \"pr\"\n\
         Finished execution, repeating...\nstring(2) \"ir\"\n"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// `OPENSSL_G(errors)` is a thread global no RSHUTDOWN empties: the error a
/// run queued and did not read is the next run's first
/// `openssl_error_string()` (php8.5 prints `bool(false)`, then
/// `string(44) "error:1E08010C:DECODER routines::unsupported"` with
/// OpenSSL 3).
#[test]
fn repeat_keeps_the_unread_openssl_errors() {
    let out = php(&[
        "--repeat",
        "2",
        "-r",
        "var_dump(openssl_error_string()); @openssl_pkey_get_private('junk');",
    ]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (first, second) = text
        .split_once("Finished execution, repeating...\n")
        .expect("two runs");
    assert_eq!(first, "Executing for the first time...\nbool(false)\n");
    assert!(
        second.starts_with("string(") && second.contains("\"error:"),
        "{text}"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// `stream_wrapper_register()`'s `stream factory` resource is the
/// request's (php-src frees it with the regular list): each run lists only
/// its own, under the number the run gave it. Output of php8.5.
#[test]
fn repeat_starts_without_the_previous_runs_stream_factories() {
    let out = php(&[
        "--repeat",
        "2",
        "-r",
        "class W { public $context; } var_dump(count(get_resources('stream factory'))); \
         stream_wrapper_register('foo', 'W'); \
         var_dump(array_keys(get_resources('stream factory')));",
    ]);
    assert!(out.status.success());
    let run = "int(0)\narray(1) {\n  [0]=>\n  int(4)\n}\n";
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("Executing for the first time...\n{run}Finished execution, repeating...\n{run}")
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// Runs `code` as the script `name` with `args`; what it printed, without
/// empty lines.
fn run_script(name: &str, code: &str, options: &[&str], args: &[&str]) -> String {
    let script = temp(name);
    std::fs::write(&script, code).unwrap();
    let out = php(&[options, &[script.to_str().unwrap()], args].concat());
    std::fs::remove_file(&script).unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    lines.join("\n")
}

/// `zend_objects_store_free_object_storage()`: the connections are closed
/// (the last one of an SQLite database removes its log), the transaction is
/// rolled back and the archive is written, though the objects are in cycles
/// and in the frame of a suspended generator, whose `finally` doesn't run
/// after a fatal error. What is expected is what PHP 8.5 does.
#[test]
fn objects_in_cycles_are_released_at_the_end_of_the_request() {
    const CODE: &str = r#"<?php
class K { public $me; public $held; }
function cycle($o) { $k = new K; $k->me = $k; $k->held = $o; }
[, $dir, $end] = $argv;
if (is_dir("$dir/a")) { // the next request
    $open = array_filter(scandir('/proc/self/fd'), fn($n) => str_starts_with((string) @readlink("/proc/self/fd/$n"), $dir));
    echo 'left open: ', count($open), "\n";
    exit(0);
}
mkdir("$dir/a");
$db = new SQLite3("$dir/a/function"); // the function holds its connection
$db->exec('pragma journal_mode = wal; create table t(a); insert into t values(1)');
$db->createFunction('f', function () use ($db) { return 1; });
$pdo = new PDO("sqlite:$dir/a/transaction");
$pdo->exec('pragma journal_mode = wal');
$pdo->exec('create table t(a)');
$pdo->beginTransaction();
$pdo->exec('insert into t values(1)');
cycle($pdo);
$zip = new ZipArchive;
$zip->open("$dir/a/zip", ZipArchive::CREATE);
$zip->addFromString('x', 'hello');
$gen = (function () use ($zip) { yield 1; yield $zip; })();
$gen->current();
unset($db, $pdo, $zip);
echo "$end\n";
if ($end == 'fatal') eval('class K {}');
"#;
    for end in ["end", "fatal"] {
        for options in [&[][..], &["--repeat", "2"]] {
            let dir = temp(&format!("objects-{end}-{}", options.len()));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.to_str().unwrap();
            let out = run_script("objects.php", CODE, options, &[path, end]);
            assert!(out.contains(end), "{out}");
            assert_eq!(out.contains("Cannot redeclare class K"), end == "fatal");
            assert_eq!(out.ends_with("left open: 0"), !options.is_empty(), "{out}");
            let mut left: Vec<String> = std::fs::read_dir(dir.join("a"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            left.sort();
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(
                left,
                ["function", "transaction", "zip"],
                "{end} {options:?}"
            );
        }
    }
}

/// `xmlwriter_object_dtor()`: the writer goes before the object's
/// `__destruct`, and at the end of the request with the destructors, when
/// what it writes to is still open.
#[test]
fn xmlwriter_objects_write_when_they_are_destroyed() {
    const CODE: &str = r#"<?php
class W extends XMLWriter {
    public $me;
    function __destruct() {
        try { $this->text('late'); } catch (Error $e) { echo '[', $e->getMessage(), "]\n"; }
    }
}
function writer($class, $name) {
    $w = new $class;
    $w->openUri('php://output');
    $w->startElement($name);
    $w->text('x');
    return $w;
}
function keep($w) { static $kept; $kept = $w; }
$w = writer('W', 'released');
unset($w);
$w = writer('XMLWriter', 'global');
keep(writer('XMLWriter', 'static'));
$c = writer('W', 'cycle');
$c->me = $c;
unset($c);
echo "end\n";
"#;
    assert_eq!(
        run_script("writers.php", CODE, &[], &[]),
        "<released>x[Invalid or uninitialized XMLWriter object]
end
<global>x<static>x<cycle>x[Invalid or uninitialized XMLWriter object]"
    );
}

/// `EG(persistent_list)` goes when the process ends: what a closed `SQLite`
/// connection leaves is its database alone.
#[test]
fn persistent_connections_are_closed_when_the_process_ends() {
    let code = "<?php
$dir = $argv[1]; $end = $argv[2];
echo basename($dir), ' ', $end, ': ', count(glob(\"$dir/*\")), PHP_EOL;
$db = new PDO(\"sqlite:$dir/a\", null, null, [PDO::ATTR_PERSISTENT => true]);
$db->exec('pragma journal_mode = wal');
$db->exec('create table if not exists t(a)');
$db->sqliteCreateFunction('f', fn($x) => [$x, $db][0]);
$db->exec('insert into t values (f(1))');
$db->beginTransaction();
$db->exec('insert into t values (2)');
$other = new PDO(\"sqlite:$dir/b\", null, null, [PDO::ATTR_PERSISTENT => 'other']);
$other->exec('pragma journal_mode = wal');
$other->exec('create table if not exists t(a)');
if ($end === 'unset') { unset($db, $other); }
if ($end === 'exit') { exit(3); }
if ($end === 'fatal') { eval('class PDO {}'); }
";
    for end in ["end", "unset", "exit", "fatal"] {
        for repeat in ["1", "2"] {
            let dir = temp(&format!("persistent-{end}-{repeat}"));
            std::fs::create_dir_all(&dir).unwrap();
            let script = dir.with_extension("php");
            std::fs::write(&script, code).unwrap();
            php(&[
                "--repeat",
                repeat,
                script.to_str().unwrap(),
                dir.to_str().unwrap(),
                end,
            ]);
            let mut left: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            left.sort();
            let rows = php(&[
                "-r",
                "echo implode(',', (new PDO(\"sqlite:$argv[1]/a\"))->query('select a from t')->fetchAll(PDO::FETCH_COLUMN));",
                dir.to_str().unwrap(),
            ]);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_file(&script);
            assert_eq!(left, ["a", "b"], "{end}, {repeat} requests");
            let rows = String::from_utf8_lossy(&rows.stdout).into_owned();
            assert_eq!(rows, ["1", "1,1"][usize::from(repeat == "2")], "{end}");
        }
    }
}

/// The process of a `popen()` stream is waited for when the stream is
/// released, not in `pclose()` only.
#[test]
fn a_released_popen_stream_waits_for_its_process() {
    const CODE: &str = r#"<?php
class K { public $me; public $held; }
[, $f] = $argv;
$p = popen("sleep 0.2; echo first > $f", 'w');
unset($p);
echo file_get_contents($f);
$k = new K;
$k->me = $k;
$k->held = popen("sleep 0.2; echo second > $f", 'w');
unset($k);
"#;
    let file = temp("popen.txt");
    let out = run_script("popen.php", CODE, &[], &[file.to_str().unwrap()]);
    assert_eq!(out, "first");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "second\n");
    std::fs::remove_file(&file).unwrap();
}
