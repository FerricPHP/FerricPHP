// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a database's journal mode shows a script, where the engine runs
//! every database in WAL mode: `PRAGMA journal_mode` reports and sets
//! `SQLite`'s modes (`delete` by default, `memory` in memory, never `wal`
//! for a temporary database, no change into or out of WAL mode inside a
//! transaction, ext/sqlite3's defensive mode refusing `off`), and the last
//! close leaves the file as `SQLite` leaves it: no `-wal` beside it, header
//! bytes 18 and 19 at 1 unless WAL mode was asked for, mode 0644. A
//! persistent PDO connection still open when the process ends leaves the
//! same. Expected output from php8.5 -n with pdo_sqlite and sqlite3.

fn php(script: &str, dir: &std::path::Path) -> String {
    let path = dir.join("script.php");
    std::fs::write(&path, script).expect("write script");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(&path)
        .arg(dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_file(&path);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const OPEN_AND_CLOSE: &str = r##"<?php
$d = $argv[1]; chdir($d);
function files($p) { clearstatcache(); $o = []; foreach (glob("$p*") as $f) $o[] = sprintf('%s:%o', $f, fileperms($f) & 0777); return implode(' ', $o); }
function hdr($f) { return bin2hex(substr(file_get_contents($f), 18, 2)); }
function q($db, $sql) { try { return $db->query($sql)->fetchColumn(); } catch (Throwable $e) { return get_class($e) . ': ' . $e->getMessage(); } }
$db = new PDO('sqlite:a.db'); $db->exec('CREATE TABLE t (id INT)'); $db->exec('INSERT INTO t VALUES (1)');
echo q($db, 'PRAGMA journal_mode'), ' ', q($db, 'PRAGMA journal_mode=off'), ' ', q($db, 'pragma MAIN.Journal_Mode = "TRUNCATE"'), ' ', q($db, "PRAGMA journal_mode('Persist')"), ' ', q($db, 'PRAGMA temp.journal_mode'), ' ', q($db, 'PRAGMA journal_mode=w'), ' ', q($db, 'PRAGMA journal_mode=bogus'), "\n";
$db->beginTransaction(); echo q($db, 'PRAGMA journal_mode=delete'), "\n"; $db->commit();
echo q($db, 'PRAGMA journal_mode=delete'), "\n";
$db->beginTransaction(); echo q($db, 'PRAGMA journal_mode=wal'), "\n"; $db->rollBack();
$db = null; echo files('a.db'), ' ', hdr('a.db'), "\n";
$db = new PDO('sqlite:a.db'); echo q($db, 'PRAGMA journal_mode'), ' ', q($db, 'SELECT count(*) FROM t'), "\n";
var_dump($db->exec('PRAGMA journal_mode=WAL')); $db2 = new PDO('sqlite:a.db'); echo q($db2, 'PRAGMA journal_mode'), "\n"; $db2 = null;
$db = null; echo files('a.db'), ' ', hdr('a.db'), "\n";
$db = new PDO('sqlite:a.db'); echo q($db, 'PRAGMA journal_mode'), "\n"; echo q($db, "PRAGMA journal_mode=''"), "\n"; $db = null; echo files('a.db'), ' ', hdr('a.db'), "\n";
$m = new PDO('sqlite::memory:'); echo q($m, 'PRAGMA journal_mode'), ' ', q($m, 'PRAGMA journal_mode=wal'), ' ', q($m, 'PRAGMA journal_mode=delete'), ' ', q($m, 'PRAGMA journal_mode=off'), ' ', q($m, 'PRAGMA journal_mode'), "\n";
$e = new PDO('sqlite:'); echo q($e, 'PRAGMA journal_mode'), ' ', q($e, 'PRAGMA journal_mode=wal'), ' ', q($e, 'PRAGMA journal_mode=truncate'), "\n";
$s = new SQLite3('c.db'); $s->exec('CREATE TABLE t (id INT)'); var_dump($s->querySingle('PRAGMA journal_mode'), $s->querySingle('PRAGMA journal_mode=memory'), $s->querySingle('PRAGMA journal_mode=off'));
$st = $s->prepare('PRAGMA journal_mode'); var_dump($st->readOnly(), $st->paramCount()); $r = $st->execute(); var_dump($r->columnName(0), $r->fetchArray(SQLITE3_NUM)); $r->finalize(); $st->close();
$s->close(); echo files('c.db'), ' ', hdr('c.db'), "\n";
$p = new PDO('sqlite:p.db', null, null, [PDO::ATTR_PERSISTENT => true]); $p->exec('CREATE TABLE t (a)'); for ($i = 0; $i < 20; $i++) $p->exec('INSERT INTO t VALUES (randomblob(3000))');
"##;

const AFTER_EXIT: &str = r##"<?php
$d = $argv[1]; chdir($d); clearstatcache();
$o = []; foreach (glob("p.db*") as $f) $o[] = sprintf('%s:%o', $f, fileperms($f) & 0777); echo implode(' ', $o), ' ', bin2hex(substr(file_get_contents('p.db'), 18, 2)), "\n";
$db = new PDO('sqlite:p.db'); echo $db->query('SELECT count(*) FROM t')->fetchColumn(), ' ', $db->query('PRAGMA journal_mode')->fetchColumn(), "\n";
"##;

#[test]
fn journal_mode_and_files_are_sqlites() {
    let dir = std::env::temp_dir().join(format!("php_journal_mode_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let out = php(OPEN_AND_CLOSE, &dir) + &php(AFTER_EXIT, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out,
        r##"delete off truncate persist delete wal wal
PDOException: SQLSTATE[HY000]: General error: 1 cannot change out of wal mode from within a transaction
delete
PDOException: SQLSTATE[HY000]: General error: 1 cannot change into wal mode from within a transaction
a.db:644 0101
delete 1
int(0)
wal
a.db:644 0202
wal
delete
a.db:644 0101
memory memory memory off off
delete delete truncate
string(6) "delete"
string(6) "memory"
string(6) "memory"
bool(false)
int(0)
string(12) "journal_mode"
array(1) {
  [0]=>
  string(6) "memory"
}
c.db:644 0101
p.db:644 0101
20 delete
"##
    );
}

/// Thread-local teardown closes a persistent connection. When another one was
/// opened before it, some of what the engine uses is gone by then: the process
/// aborted.
#[test]
fn persistent_connection_after_another_one() {
    let dir = std::env::temp_dir().join(format!("php_persistent_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let script = r#"$d = new PDO('sqlite::memory:');
$p = new PDO("sqlite:$argv[1]/p.db", null, null, [PDO::ATTR_PERSISTENT => true]);
$p->exec('CREATE TABLE t (a)'); echo "done\n";"#;
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", script, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    let printed = [out.stdout, out.stderr].concat();
    assert_eq!(String::from_utf8_lossy(&printed), "done\n");
    assert!(out.status.success(), "{:?}", out.status);
}
