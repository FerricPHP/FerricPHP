// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Single-process multi-connection and multi-process SQLite concurrency tests
//! covering `PDO` and `SQLite3` (simulating `php-server`, `php-fpm`, and
//! concurrent CLI/queue workers). Every script here passes under C PHP 8.5.

use std::path::Path;
use std::process::Command;

fn run_php(dir: &Path, script: &str) -> (bool, String, String) {
    let file = dir.join("test.php");
    std::fs::write(&file, script).expect("write php script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(&file)
        .arg(dir)
        .output()
        .expect("spawn php");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "php_sqlite_mp_{name}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// Single-process multi-connection: two handles (`PDO` + `SQLite3`) in one
/// process (like a lone `php-server` instance) share a database file, enforce
/// `BEGIN EXCLUSIVE` and rollback-mode write locking, and see each other's
/// commits via `PRAGMA data_version`.
#[test]
fn single_process_multi_connection() {
    let dir = temp_dir("single_proc");
    let script = r#"<?php
$f = $argv[1] . '/single.db';
$pdo = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
$pdo->exec('CREATE TABLE items (id INTEGER PRIMARY KEY, v TEXT)');
$pdo->exec("INSERT INTO items VALUES (1, 'init')");

$s3 = new SQLite3($f);
$s3->busyTimeout(0);
$s3->enableExceptions(true);

echo "s3_initial=", $s3->querySingle('SELECT count(*) FROM items'), "\n";
$v0 = (int) $pdo->query('PRAGMA data_version')->fetchColumn();

// SQLite3 writes, PDO sees both the new row and a changed data_version.
$s3->exec("INSERT INTO items VALUES (2, 'from_s3')");
$v1 = (int) $pdo->query('PRAGMA data_version')->fetchColumn();
echo "pdo_after_s3=", $pdo->query('SELECT count(*) FROM items')->fetchColumn(), " dv_changed=", ($v1 !== $v0 ? 'yes' : 'no'), "\n";

// Rollback-mode BEGIN EXCLUSIVE on PDO locks out SQLite3 reads.
$pdo->exec('BEGIN EXCLUSIVE');
try {
    $s3->querySingle('SELECT count(*) FROM items');
    echo "excl_read=UNLOCKED\n";
} catch (Exception $e) {
    echo "excl_read=LOCKED:", $s3->lastErrorCode(), "\n";
}
$pdo->exec('COMMIT');

// After COMMIT, SQLite3 reads cleanly again and integrity_check passes.
echo "after_commit=", $s3->querySingle('SELECT count(*) FROM items'), "\n";
echo "integrity=", $pdo->query('PRAGMA integrity_check')->fetchColumn(), "\n";
$s3->close();
$pdo = null;
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(
        stdout,
        "s3_initial=1\npdo_after_s3=2 dv_changed=yes\nexcl_read=LOCKED:5\nafter_commit=2\nintegrity=ok\n"
    );
}

/// Multi-process `SQLite3` (`SQLITE3_OPEN_READONLY` reader + RW writer with
/// `busyTimeout`) while parent process keeps the database open.
#[test]
fn multiprocess_sqlite3_readonly_and_writer() {
    let dir = temp_dir("s3_ro_rw");
    let script = r#"<?php
$f = $argv[1] . '/s3.db';
$mode = $argv[2] ?? 'parent';

if ($mode === 'ro') {
    $db = new SQLite3($f, SQLITE3_OPEN_READONLY);
    $db->enableExceptions(true);
    echo "ro_count=", $db->querySingle('SELECT count(*) FROM t');
    try {
        $db->exec('INSERT INTO t VALUES (999)');
        echo " ro_write=ALLOWED";
    } catch (Exception $e) {
        echo " ro_write=DENIED:", $db->lastErrorCode();
    }
    $db->close();
    exit(0);
}

if ($mode === 'rw') {
    $db = new SQLite3($f);
    $db->busyTimeout(15000);
    $db->enableExceptions(true);
    for ($i = 1; $i <= 10; $i++) {
        $db->exec("INSERT INTO t VALUES ($i)");
    }
    echo "rw_done=", $db->querySingle('SELECT count(*) FROM t');
    $db->close();
    exit(0);
}

$db = new SQLite3($f);
$db->busyTimeout(15000);
$db->enableExceptions(true);
$db->exec('CREATE TABLE t (a INT)');
$db->exec('INSERT INTO t VALUES (0)');

$run = function (string $m) use ($argv): string {
    $cmd = implode(' ', array_map('escapeshellarg', [PHP_BINARY, '-d', 'memory_limit=1G', __FILE__, $argv[1], $m])) . ' 2>&1';
    $p = popen($cmd, 'r');
    $out = trim(stream_get_contents($p));
    pclose($p);
    return $out;
};

echo $run('ro'), "\n";
echo $run('rw'), "\n";
echo "parent_sees=", $db->querySingle('SELECT count(*) FROM t'), "\n";
echo $run('ro'), "\n";
echo "integrity=", $db->querySingle('PRAGMA integrity_check'), "\n";
$db->close();
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(
        stdout,
        "ro_count=1 ro_write=DENIED:8\nrw_done=11\nparent_sees=11\nro_count=11 ro_write=DENIED:8\nintegrity=ok\n"
    );
}

/// Multi-process WAL mode with simultaneous writer and reader processes
/// (mixing `PDO` and `SQLite3`) plus clean shutdown leaving no stray sidecar
/// files (`-wal`, `-shm`, `-tshm`).
#[test]
fn multiprocess_wal_concurrent_readers_and_writers() {
    let dir = temp_dir("wal_concurrent");
    let script = r#"<?php
$f = $argv[1] . '/wal.db';
$role = $argv[2] ?? 'parent';

if (str_starts_with($role, 'writer:')) {
    $id = (int) substr($role, 7);
    if ($id % 2 === 0) {
        $d = new PDO("sqlite:$f");
        $d->setAttribute(PDO::ATTR_TIMEOUT, 30);
        for ($i = 0; $i < 25; $i++) {
            $d->exec("INSERT INTO log(worker, seq) VALUES ($id, $i)");
        }
        echo "w$id=", $d->query("SELECT count(*) FROM log WHERE worker = $id")->fetchColumn();
    } else {
        $s = new SQLite3($f);
        $s->busyTimeout(30000);
        $s->enableExceptions(true);
        for ($i = 0; $i < 25; $i++) {
            $s->exec("INSERT INTO log(worker, seq) VALUES ($id, $i)");
        }
        echo "w$id=", $s->querySingle("SELECT count(*) FROM log WHERE worker = $id");
        $s->close();
    }
    exit(0);
}

if (str_starts_with($role, 'reader:')) {
    $d = new PDO("sqlite:$f");
    $d->setAttribute(PDO::ATTR_TIMEOUT, 30);
    $prev = 0;
    $mono = true;
    for ($i = 0; $i < 20; $i++) {
        $c = (int) $d->query('SELECT count(*) FROM log')->fetchColumn();
        if ($c < $prev) {
            $mono = false;
        }
        $prev = $c;
        usleep(1000);
    }
    echo $mono && $prev >= 1 ? "r=ok" : "r=BAD:$prev";
    exit(0);
}

$d = new PDO("sqlite:$f");
$d->setAttribute(PDO::ATTR_TIMEOUT, 30);
$d->exec('PRAGMA journal_mode = WAL');
$d->exec('CREATE TABLE log (worker INT, seq INT)');
$d->exec('INSERT INTO log VALUES (0, 0)');

$spawn = function (string $r) use ($argv) {
    $cmd = implode(' ', array_map('escapeshellarg', [PHP_BINARY, '-d', 'memory_limit=1G', __FILE__, $argv[1], $r])) . ' 2>&1';
    return popen($cmd, 'r');
};

$procs = [];
for ($w = 1; $w <= 4; $w++) {
    $procs[] = $spawn("writer:$w");
    $procs[] = $spawn("reader:$w");
}
foreach ($procs as $p) {
    echo trim(stream_get_contents($p)), "\n";
    pclose($p);
}

echo "total=", $d->query('SELECT count(*) FROM log')->fetchColumn(), "\n";
echo "integrity=", $d->query('PRAGMA integrity_check')->fetchColumn(), "\n";
$d = null;

// After the last connection closes, no stray -wal/-shm/-tshm files should remain.
$left = array_values(array_filter(
    scandir($argv[1]),
    fn($n) => str_starts_with($n, 'wal.db')
));
sort($left);
echo "files=", implode(',', $left), "\n";
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(
        stdout,
        "w1=25\nr=ok\nw2=25\nr=ok\nw3=25\nr=ok\nw4=25\nr=ok\ntotal=101\nintegrity=ok\nfiles=wal.db\n"
    );
}

/// Cross-process `BEGIN IMMEDIATE` + `ROLLBACK` isolation and `ATTR_TIMEOUT`
/// waiting: an uncommitted insert in Process A is never visible to Process B,
/// blocks Process B's zero-timeout write with SQLITE_BUSY (5), and once
/// Process A rolls back, Process B's waiting write succeeds without A's row.
#[test]
fn multiprocess_rollback_isolation_and_timeout() {
    let dir = temp_dir("rollback_iso");
    let script = r#"<?php
$f = $argv[1] . '/iso.db';
$ready = $argv[1] . '/locked';
$role = $argv[2] ?? 'parent';

if ($role === 'holder') {
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $d->exec('BEGIN IMMEDIATE');
    $d->exec("INSERT INTO t VALUES ('rolled_back')");
    touch($ready);
    usleep(400_000);
    $d->exec('ROLLBACK');
    echo "holder_rolled_back";
    exit(0);
}

$d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
$d->exec('CREATE TABLE t (v TEXT)');
$d->exec("INSERT INTO t VALUES ('seed')");

$cmd = implode(' ', array_map('escapeshellarg', [PHP_BINARY, '-d', 'memory_limit=1G', __FILE__, $argv[1], 'holder'])) . ' 2>&1';
$p = popen($cmd, 'r');
for ($i = 0; $i < 200 && !file_exists($ready); $i++) {
    usleep(10_000);
}

// Uncommitted insert from holder must not be visible.
echo "during_count=", $d->query('SELECT count(*) FROM t')->fetchColumn(), "\n";

// Zero-timeout write must fail with SQLITE_BUSY (5).
try {
    $d->exec("INSERT INTO t VALUES ('fail_now')");
    echo "zero_timeout=UNEXPECTED_OK\n";
} catch (PDOException $e) {
    echo "zero_timeout=LOCKED:", $e->errorInfo[1], "\n";
}

// With timeout enabled, write waits for holder's ROLLBACK and then commits.
$d->setAttribute(PDO::ATTR_TIMEOUT, 15);
$d->exec("INSERT INTO t VALUES ('after_rollback')");
echo "holder=", trim(stream_get_contents($p)), "\n";
pclose($p);

$rows = $d->query('SELECT v FROM t ORDER BY rowid')->fetchAll(PDO::FETCH_COLUMN);
echo "rows=", implode(',', $rows), "\n";
echo "integrity=", $d->query('PRAGMA integrity_check')->fetchColumn(), "\n";
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(
        stdout,
        "during_count=1\nzero_timeout=LOCKED:5\nholder=holder_rolled_back\nrows=seed,after_rollback\nintegrity=ok\n"
    );
}

/// Persistent `PDO` connection held open across an external worker process
/// running schema migrations (`ALTER TABLE` + `CREATE INDEX` + `INSERT`) —
/// models `php-server` / `php-fpm` alongside `artisan migrate` / queue workers.
#[test]
fn multiprocess_persistent_pdo_and_worker_migration() {
    let dir = temp_dir("persistent_mig");
    let script = r#"<?php
$f = $argv[1] . '/app.db';
$role = $argv[2] ?? 'parent';

if ($role === 'worker') {
    $w = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 15]);
    $w->exec('ALTER TABLE jobs ADD COLUMN status TEXT DEFAULT "queued"');
    $w->exec('CREATE INDEX idx_jobs_status ON jobs(status)');
    $w->exec("INSERT INTO jobs(name, status) VALUES ('send_mail', 'done')");
    echo "worker_ok";
    exit(0);
}

$p = new PDO("sqlite:$f", null, null, [
    PDO::ATTR_PERSISTENT => true,
    PDO::ATTR_TIMEOUT => 15,
]);
$p->exec('CREATE TABLE jobs (id INTEGER PRIMARY KEY, name TEXT)');
$p->exec("INSERT INTO jobs(name) VALUES ('boot')");

$cmd = implode(' ', array_map('escapeshellarg', [PHP_BINARY, '-d', 'memory_limit=1G', __FILE__, $argv[1], 'worker'])) . ' 2>&1';
$h = popen($cmd, 'r');
echo trim(stream_get_contents($h)), "\n";
pclose($h);

$rows = $p->query('SELECT name, status FROM jobs ORDER BY id')->fetchAll(PDO::FETCH_NUM);
foreach ($rows as [$name, $status]) {
    echo "$name:$status\n";
}
echo "integrity=", $p->query('PRAGMA integrity_check')->fetchColumn(), "\n";
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(
        stdout,
        "worker_ok\nboot:queued\nsend_mail:done\nintegrity=ok\n"
    );
}

/// `VACUUM` in a process that is killed the moment the file gets smaller:
/// nothing that was committed is lost.
#[test]
fn vacuum_loses_nothing() {
    let dir = temp_dir("vacuum");
    let db = dir.join("a.db");
    let count = "echo (new SQLite3($argv[1] . '/a.db'))->querySingle(\"SELECT count(*) || ' ' || \
                 (SELECT integrity_check FROM pragma_integrity_check) FROM t\");";
    let fill = r#"<?php
$d = new SQLite3($argv[1] . '/a.db');
$d->exec('CREATE TABLE t(a, b); INSERT INTO t WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r WHERE x < 4000) SELECT x, zeroblob(3000) FROM r; DELETE FROM t WHERE a > 3000');
"#;
    assert_eq!(run_php(&dir, fill), (true, String::new(), String::new()));
    let len = || std::fs::metadata(&db).map_or(0, |m| m.len());
    let full = len();
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", "(new SQLite3($argv[1]))->exec('VACUUM');"])
        .arg(&db)
        .spawn()
        .expect("spawn php");
    while len() >= full && child.try_wait().expect("wait").is_none() {}
    let _ = child.kill();
    let _ = child.wait();
    assert!(len() < full, "the file was not vacuumed");
    let (_, out, _) = run_php(&dir, &format!("<?php {count}"));
    assert_eq!(out, "3000 ok");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `SQLite3::backup()` of a file while another process writes to it: each copy
/// has whole transactions, and everything that was committed before it.
#[test]
fn backup_beside_a_writer_is_whole() {
    let dir = temp_dir("backup");
    let script = r#"<?php
$f = $argv[1] . '/a.db';
$d = new SQLite3($f);
$d->busyTimeout(60000);
$d->exec('CREATE TABLE t(i, b); CREATE TABLE c(v); INSERT INTO c VALUES (0)');
$write = '$d = new SQLite3($argv[1]); $d->busyTimeout(60000); $d->enableExceptions(true); for ($i = 1; $i <= 600; $i++) $d->exec("BEGIN IMMEDIATE; INSERT INTO t VALUES ($i, zeroblob(700)); UPDATE c SET v = $i; COMMIT");';
$writer = proc_open([PHP_BINARY, '-n', '-r', $write, $f], [], $pipes);
[$copies, $bad, $last] = [0, 0, 0];
do {
    $running = proc_get_status($writer)['running'];
    @unlink("$f.copy");
    $to = new SQLite3("$f.copy");
    if (!$d->backup($to)) { echo 'backup: ', $d->lastErrorMsg(), "\n"; break; }
    ["a" => $rows, "b" => $count] = $to->querySingle('SELECT (SELECT count(*) FROM t) AS a, (SELECT v FROM c) AS b', true);
    $to->close();
    $copies++;
    $bad += $rows !== $count || $rows < $last;
    $last = $rows;
} while ($running);
echo "bad: $bad, the last has $last, several: ", $copies > 3 ? 'yes' : "no, $copies", "\n";
"#;
    let (ok, stdout, stderr) = run_php(&dir, script);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert_eq!(stdout, "bad: 0, the last has 600, several: yes\n");
}
