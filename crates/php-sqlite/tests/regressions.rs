// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! C-PHP-verified regression tests for SQLite features added beyond the
//! original `gaps` and `applications` suites. Every expected output below was
//! produced verbatim by `/usr/bin/php8.5` with `libsqlite3`.

fn run_php(script: &str, name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("php_sqlite_reg_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("test.php");
    std::fs::write(&path, script).expect("write script");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(&path)
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{name} failed (status {:?}): stdout={} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn instead_of_insert_update_delete_and_drop() {
    let out = run_php(
        r#"<?php
$d = new PDO('sqlite::memory:');
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->exec('CREATE TABLE base(id INTEGER PRIMARY KEY, name TEXT)');
$d->exec('CREATE TABLE log(op TEXT, val TEXT)');
$d->exec('CREATE VIEW v AS SELECT id, name FROM base');
$d->exec("CREATE TRIGGER t_ins INSTEAD OF INSERT ON v BEGIN INSERT INTO base VALUES(NEW.id, NEW.name); INSERT INTO log VALUES('ins', NEW.name); END");
$d->exec("CREATE TRIGGER t_upd INSTEAD OF UPDATE ON v WHEN NEW.name != '' BEGIN UPDATE base SET name = NEW.name WHERE id = OLD.id; INSERT INTO log VALUES('upd', OLD.name || '->' || NEW.name); END");
$d->exec("CREATE TRIGGER t_del INSTEAD OF DELETE ON v BEGIN DELETE FROM base WHERE id = OLD.id; INSERT INTO log VALUES('del', OLD.name); END");
$d->exec("INSERT INTO v VALUES(1, 'alice'), (2, 'bob')");
$d->exec("UPDATE v SET name = 'ALICE' WHERE id = 1");
$d->exec("UPDATE v SET name = '' WHERE id = 2");
$d->exec("DELETE FROM v WHERE id = 2");
echo json_encode($d->query('SELECT id, name FROM base ORDER BY id')->fetchAll(PDO::FETCH_NUM)), "\n";
echo json_encode($d->query('SELECT op, val FROM log ORDER BY rowid')->fetchAll(PDO::FETCH_NUM)), "\n";
$d->exec('DROP TRIGGER t_del');
try { $d->exec('DELETE FROM v WHERE id = 1'); echo "unexpected\n"; } catch (PDOException $e) { echo $e->errorInfo[1], "\n"; }
"#,
        "instead_of_crud",
    );
    assert_eq!(
        out,
        "[[1,\"ALICE\"]]\n\
         [[\"ins\",\"alice\"],[\"ins\",\"bob\"],[\"upd\",\"alice->ALICE\"],[\"del\",\"bob\"]]\n\
         1\n"
    );
}

#[test]
fn fts5_queries_update_delete_reopen_and_drop() {
    let out = run_php(
        r#"<?php
$f = $argv[1] . '/fts.db';
$d = new PDO("sqlite:$f");
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->exec('CREATE VIRTUAL TABLE docs USING fts5(title, body)');
$d->exec("INSERT INTO docs VALUES('Quick Fox', 'The quick brown fox jumps over the lazy dog')");
$d->exec("INSERT INTO docs VALUES('Lazy Cat', 'A lazy cat sleeps on the mat')");
$d->exec("INSERT INTO docs VALUES('Fox News', 'Foxes run fast in the forest')");
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'quick AND fox' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH '\"brown fox\"' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'fox* NOT news' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'cat OR forest' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'title:fox' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
$d->exec("UPDATE docs SET body = 'Updated sleepy feline' WHERE title = 'Lazy Cat'");
$d->exec("DELETE FROM docs WHERE title = 'Fox News'");
$d = null;
$d = new PDO("sqlite:$f");
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'feline' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
echo json_encode($d->query("SELECT title FROM docs WHERE docs MATCH 'forest' ORDER BY title")->fetchAll(PDO::FETCH_COLUMN)), "\n";
$d->exec('DROP TABLE docs');
echo json_encode($d->query("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")->fetchAll(PDO::FETCH_COLUMN)), "\n";
"#,
        "fts5_crud_drop",
    );
    assert_eq!(
        out,
        "[\"Quick Fox\"]\n\
         [\"Quick Fox\"]\n\
         [\"Quick Fox\"]\n\
         [\"Fox News\",\"Lazy Cat\"]\n\
         [\"Fox News\",\"Quick Fox\"]\n\
         [\"Lazy Cat\"]\n\
         []\n\
         []\n"
    );
}

#[test]
fn rtree_2d_update_delete_reopen_drop_and_i32() {
    let out = run_php(
        r#"<?php
$f = $argv[1] . '/rt.db';
$d = new PDO("sqlite:$f");
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->exec('CREATE VIRTUAL TABLE boxes USING rtree(id, minX, maxX, minY, maxY)');
$d->exec('INSERT INTO boxes VALUES(1, 0, 10, 0, 10), (2, 5, 15, 5, 15), (3, 20, 30, 20, 30)');
echo json_encode($d->query('SELECT id FROM boxes WHERE maxX >= 7 AND minX <= 7 AND maxY >= 7 AND minY <= 7 ORDER BY id')->fetchAll(PDO::FETCH_COLUMN)), "\n";
$d->exec('UPDATE boxes SET minX = 100, maxX = 110 WHERE id = 2');
$d->exec('DELETE FROM boxes WHERE id = 3');
$d = null;
$d = new PDO("sqlite:$f");
echo json_encode($d->query('SELECT id, minX, maxX FROM boxes ORDER BY id')->fetchAll(PDO::FETCH_NUM)), "\n";
$d->exec('DROP TABLE boxes');
$d->exec('CREATE VIRTUAL TABLE ibox USING rtree_i32(id, x0, x1)');
$d->exec('INSERT INTO ibox VALUES(1, -5, 10)');
echo json_encode($d->query('SELECT id, x0, x1 FROM ibox')->fetchAll(PDO::FETCH_NUM)), "\n";
"#,
        "rtree_2d_drop",
    );
    assert_eq!(
        out,
        "[1,2]\n\
         [[1,0,10],[2,100,110]]\n\
         [[1,-5,10]]\n"
    );
}

/// A table without `t_node`, as builds before it was in `SQLite`'s format
/// made it: the rows are still in `t_rowid`.
#[test]
fn rtree_of_an_older_build_says_so() {
    let out = run_php(
        r#"<?php
$f = $argv[1] . '/old.db';
$d = new PDO("sqlite:$f");
$d->exec('CREATE VIRTUAL TABLE r USING rtree(id, x0, x1)');
$d->exec('DROP TABLE r_node');
$d->exec('DROP TABLE r_parent');
$d->exec('DROP TABLE r_rowid');
$d->exec('CREATE TABLE r_rowid("id" INTEGER PRIMARY KEY, "x0" REAL, "x1" REAL)');
$d->exec('INSERT INTO r_rowid VALUES(1, 2, 3)');
$d = null;
$before = md5_file($f);
$d = new PDO("sqlite:$f");
foreach (['SELECT * FROM r', 'INSERT INTO r VALUES(4, 5, 6)', 'DELETE FROM r', 'SELECT * FROM r_rowid'] as $q) {
    try {
        echo json_encode($d->query($q)->fetchAll(PDO::FETCH_NUM)), "\n";
    } catch (PDOException $e) {
        echo $e->getMessage(), "\n";
    }
}
var_dump(md5_file($f) === $before);
$d->exec('DROP TABLE r');
echo json_encode($d->query('SELECT name FROM sqlite_schema')->fetchAll(PDO::FETCH_NUM)), "\n";
"#,
        "rtree_older_build",
    );
    let error = "SQLSTATE[HY000]: General error: 1 rtree table r was made by an older build: \
                 read it from r_rowid, then drop and create it again\n";
    assert_eq!(
        out,
        format!("{error}{error}{error}[[1,2,3]]\nbool(true)\n[]\n")
    );
}

#[test]
fn rawtext_disk_roundtrip_strict_and_collation() {
    let out = run_php(
        r#"<?php
$f = $argv[1] . '/raw.db';
$d = PDO::connect("sqlite:$f");
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT CHECK(typeof(a) = 'text')) STRICT");
$s = $d->prepare('INSERT INTO t VALUES(?, ?)');
$s->execute([1, "caf\xe9"]);
$s->execute([2, "a\xff"]);
$s->execute([3, "plain"]);
$d = null;
$d = PDO::connect("sqlite:$f");
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->createCollation('by_hex', fn($a, $b) => strcmp(bin2hex($a), bin2hex($b)));
foreach ($d->query('SELECT id, hex(a), length(a), typeof(a) FROM t ORDER BY id') as $r) {
    echo "$r[0]:$r[1]:$r[2]:$r[3]\n";
}
echo implode(',', array_map('bin2hex', $d->query('SELECT a FROM t ORDER BY a COLLATE by_hex')->fetchAll(PDO::FETCH_COLUMN))), "\n";
$d->exec("UPDATE t SET a = upper(a) || '!' WHERE id = 1");
echo bin2hex($d->query('SELECT a FROM t WHERE id = 1')->fetchColumn()), "\n";
echo $d->query('PRAGMA integrity_check')->fetchColumn(), "\n";
"#,
        "rawtext_disk",
    );
    assert_eq!(
        out,
        "1:636166E9:4:text\n\
         2:61FF:2:text\n\
         3:706C61696E:5:text\n\
         61ff,636166e9,706c61696e\n\
         434146e921\n\
         ok\n"
    );
}

/// Unlike C: the engine reads and writes only UTF-8, so a database in UTF-16 is
/// refused at once and by name, whichever way it is reached, and is not changed.
#[test]
fn utf16_is_refused() {
    let files = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../php-sqlite/tests/compat/files.php"
    );
    let script = r#"<?php
function t(string $what, callable $f): void {
    try { echo $what, ': ', json_encode($f()), "\n"; }
    catch (Exception $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
foreach (['UTF-16', 'UTF-16le', 'utf16be'] as $enc) {
    $d = new PDO('sqlite::memory:');
    t("new $enc", fn() => $d->exec("PRAGMA encoding = '$enc'"));
    t('stays', fn() => $d->query('PRAGMA encoding')->fetchColumn());
}
$s = new SQLite3(':memory:'); $s->enableExceptions(true);
t('SQLite3 new', fn() => $s->exec("PRAGMA encoding = 'UTF-16le'"));
$d->exec('CREATE TABLE t(a)');
t('ignored once there is a table', fn() => $d->exec("PRAGMA encoding = 'UTF-16le'"));
t('stays', fn() => $d->query('PRAGMA encoding')->fetchColumn());
$f = "$argv[1]/c.db";
file_put_contents($f, gzuncompress(base64_decode((require 'FILES')['utf16'])));
$old = md5_file($f);
t('PDO', fn() => new PDO("sqlite:$f"));
t('PDO read-only', fn() => new PDO("sqlite:$f", null, null, [Pdo\Sqlite::ATTR_OPEN_FLAGS => Pdo\Sqlite::OPEN_READONLY]));
t('SQLite3', fn() => new SQLite3($f));
t('SQLite3 read-only', fn() => new SQLite3($f, SQLITE3_OPEN_READONLY));
t('attach', fn() => $d->exec("ATTACH '$f' AS x"));
// The file is empty when it is opened, and gets its UTF-16 from somebody else then.
$g = "$argv[1]/g.db";
foreach ([false, true] as $read) {
    @unlink($g);
    $late = new PDO("sqlite:$g");
    if ($read) $late->query('SELECT * FROM sqlite_schema')->fetchAll();
    copy($f, $g);
    t('filled later, read', fn() => $late->query('SELECT a FROM t')->fetchAll());
    t('filled later, written', fn() => $late->exec('CREATE TABLE u(a)'));
    $late = null;
}
var_dump(md5_file($f) === $old, md5_file($g) === $old);
"#;
    let out = run_php(&script.replace("FILES", files), "utf16_refused");
    assert_eq!(out, include_str!("gaps/utf16_is_refused.expected"));
}

#[test]
fn without_rowid_composite_pk_and_errors() {
    let out = run_php(
        r#"<?php
$d = new PDO('sqlite::memory:');
$d->setAttribute(PDO::ATTR_ERRMODE, PDO::ERRMODE_EXCEPTION);
$d->exec('PRAGMA foreign_keys = ON');
$d->exec('CREATE TABLE kv(k1 TEXT, k2 INT, v TEXT, PRIMARY KEY(k1, k2)) WITHOUT ROWID');
$d->exec("INSERT INTO kv VALUES('a', 1, 'one'), ('b', 2, 'two')");
$d->exec("INSERT OR REPLACE INTO kv VALUES('a', 1, 'ONE')");
$d->exec("INSERT INTO kv VALUES('b', 2, 'TWO') ON CONFLICT(k1, k2) DO UPDATE SET v = excluded.v");
echo json_encode($d->query('SELECT k1, k2, v FROM kv ORDER BY k1, k2')->fetchAll(PDO::FETCH_NUM)), "\n";
try { $d->exec("INSERT INTO kv VALUES(NULL, 1, 'x')"); echo "null-ok\n"; } catch (PDOException $e) { echo "null-err:", $e->errorInfo[1], "\n"; }
try { $d->exec("CREATE TABLE bad(a TEXT) WITHOUT ROWID"); echo "bad-ok\n"; } catch (PDOException $e) { echo "bad-err:", $e->errorInfo[2], "\n"; }
try { $d->exec("CREATE TABLE bad2(a INTEGER PRIMARY KEY AUTOINCREMENT) WITHOUT ROWID"); echo "auto-ok\n"; } catch (PDOException $e) { echo "auto-err:", $e->errorInfo[2], "\n"; }
"#,
        "without_rowid_edges",
    );
    assert_eq!(
        out,
        "[[\"a\",1,\"ONE\"],[\"b\",2,\"TWO\"]]\n\
         null-err:19\n\
         bad-err:PRIMARY KEY missing on table bad\n\
         auto-err:AUTOINCREMENT not allowed on WITHOUT ROWID tables\n"
    );
}
