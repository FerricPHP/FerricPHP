// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A child process that ends with the connection its parent had open in a
//! transaction. This is ours alone: with `SQLite` the child's end rolls back
//! what the parent has written so far, and the parent gets "disk I/O error"
//! (which is why it tells applications not to do this). Here the transaction
//! stays the parent's. What works with `SQLite` too is in `gaps/forked.php`.

const SCRIPT: &str = r#"chdir($argv[1]);
foreach (['delete', 'wal'] as $mode) foreach (['nothing', 'read', 'rollback'] as $child) {
    $f = "$mode-$child.db";
    $d = new PDO("sqlite:$f");
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table t(a); insert into t values(0); begin; insert into t values(1)');
    $p = pcntl_fork();
    if ($p === 0) {
        try {
            if ($child === 'read') $d->query('select count(*) from t')->fetchAll();
            if ($child === 'rollback') $d->exec('rollback');
        } catch (PDOException) {
        }
        $d = null;
        exit(0);
    }
    pcntl_waitpid($p, $status);
    $d->exec('insert into t values(2)');
    $d->exec('commit');
    $d = null;
    $d = new PDO("sqlite:$f");
    echo "$mode, $child: ", $d->query('select group_concat(a) from t')->fetchColumn(), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
    $d = null;
}"#;

const WANT: &str = "delete, nothing: 0,1,2 ok
delete, read: 0,1,2 ok
delete, rollback: 0,1,2 ok
wal, nothing: 0,1,2 ok
wal, read: 0,1,2 ok
wal, rollback: 0,1,2 ok
";

#[test]
fn a_child_leaves_the_transaction_to_its_parent() {
    let dir = std::env::temp_dir().join(format!("php_sqlite_fork_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", SCRIPT, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), WANT);
}

/// In WAL mode others go on reading while somebody writes: the child of the one
/// that does, too. It does not wait for the transaction it has a copy of, and
/// the parent's rows are not there yet.
#[test]
fn a_child_does_not_wait_for_the_transaction_of_its_parent() {
    const SCRIPT: &str = r#"chdir($argv[1]);
$d = new PDO('sqlite:a.db');
$d->query('pragma journal_mode = wal')->fetchAll();
$d->exec('create table t(a); insert into t values(0); begin; insert into t values(1)');
$p = pcntl_fork();
if ($p === 0) {
    $e = new PDO('sqlite:a.db');
    echo json_encode($e->query('select a from t')->fetchAll(PDO::FETCH_COLUMN)), "\n";
    $start = hrtime(true);
    try {
        $d->query('select a from t')->fetchAll();
    } catch (PDOException) {
    }
    echo hrtime(true) - $start < 20e9 ? 'at once' : 'waited', "\n";
    $d = $e = null;
    exit(0);
}
pcntl_waitpid($p, $status);
$d->exec('commit');
echo json_encode($d->query('select a from t')->fetchAll(PDO::FETCH_COLUMN)), "\n";"#;
    let dir = std::env::temp_dir().join(format!("php_sqlite_fork_wal_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", SCRIPT, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    let out = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out, "[0]\nat once\n[0,1]\n");
}
