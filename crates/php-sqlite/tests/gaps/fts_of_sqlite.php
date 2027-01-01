<?php
// Full-text tables that SQLite made: a write changes their index too, which is
// in the tables behind them, and SQLite finds nothing wrong after it.
// The file was made by php8.5:
//   PRAGMA page_size = 512;
//   CREATE TABLE t(k INTEGER PRIMARY KEY, a);
//   INSERT INTO t VALUES(1, 'first note'), (2, 'other note');
//   CREATE VIRTUAL TABLE three USING fts3(a, b);
//   CREATE VIRTUAL TABLE four USING fts4(a, b, tokenize=porter);
//   CREATE VIRTUAL TABLE five USING fts5(a, b);
//   CREATE VIRTUAL TABLE [a "name"] USING fts4([a b]);
//   CREATE VIRTUAL TABLE of_t USING fts5(a, content='t', content_rowid='k');
//   CREATE TABLE own_content(id INTEGER PRIMARY KEY, a);
//   INSERT INTO own_content SELECT k, a FROM t;
//   CREATE VIRTUAL TABLE own USING fts4(content='own_content', a);
// and in each full-text table the rows of t, with 'x' for b.
$made = __DIR__ . '/fts_of_sqlite.db';
$file = $argv[1] . '/made.db';
copy($made, $file);
$db = new SQLite3($file);
$db->enableExceptions(true);

function ask(SQLite3 $db, string $sql): void
{
    echo $sql, "\n";
    try {
        $all = $db->query($sql);
        while ($all->numColumns() && $row = $all->fetchArray(SQLITE3_NUM)) echo '  ', json_encode($row), "\n";
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
}
function same(string $file): void
{
    global $made;
    clearstatcache();
    echo file_get_contents($file) === file_get_contents($made) ? "the file is as it was\n" : "THE FILE IS CHANGED\n";
}
// What SQLite says of the full-text tables, where it is there to be asked.
function sqlite_says(string $file, string ...$tables): void
{
    $php = '/usr/bin/php8.5';
    $code = '$d = new PDO("sqlite:$argv[1]"); echo $d->query("PRAGMA integrity_check")->fetchColumn(), " "; foreach (array_slice($argv, 2) as $t) $d->exec("INSERT INTO \"$t\"(\"$t\") VALUES(\'integrity-check\')"); echo "ok";';
    if (!is_executable($php)) return;
    $said = shell_exec(implode(' ', array_map('escapeshellarg', [$php, '-d', 'memory_limit=1G', '-r', $code, $file, ...$tables])) . ' 2>&1');
    if (!str_contains($said, 'could not find driver') && $said !== 'ok ok') echo "SQLite says: $said\n";
}

foreach (['three', 'four', 'five', '"a ""name"""'] as $t) {
    $a = $t[0] === '"' ? '"a b"' : 'a';
    ask($db, "INSERT INTO $t($a) VALUES('new note')");
    ask($db, "INSERT INTO $t(rowid, $a) SELECT k + 10, a FROM t");
    ask($db, "REPLACE INTO $t(rowid, $a) VALUES(1, 'new note')");
    ask($db, "UPDATE $t SET $a = 'new note' WHERE rowid = 1");
    ask($db, "DELETE FROM $t WHERE $t MATCH 'first'");
    ask($db, "DELETE FROM $t");
    ask($db, "SELECT $a FROM $t WHERE $t MATCH 'first'");
}
foreach (['rebuild', 'optimize', 'integrity-check'] as $command) {
    ask($db, "INSERT INTO four(four) VALUES('$command')");
    ask($db, "INSERT INTO five(five) VALUES('$command')");
}
ask($db, "INSERT INTO five(five, rank) VALUES('merge', 16)");
ask($db, "WITH n(x) AS (SELECT 'new note') INSERT INTO main.five(a) SELECT x FROM n RETURNING a");
ask($db, "INSERT INTO of_t(rowid, a) VALUES(3, 'third note')");
ask($db, "INSERT INTO own_content VALUES(3, 'new note')");
ask($db, "INSERT INTO own(own) VALUES('rebuild')");
ask($db, 'ALTER TABLE five RENAME TO six');
ask($db, 'ALTER TABLE six RENAME TO five');
ask($db, 'CREATE VIRTUAL TABLE IF NOT EXISTS four USING fts4(a, b, tokenize=porter)');
ask($db, "CREATE VIRTUAL TABLE IF NOT EXISTS of_t USING fts5(a, content='t', content_rowid='k')");
ask($db, 'SELECT rowid, a, b FROM four');
same($file);

echo "-- in a transaction, which goes on\n";
ask($db, 'BEGIN');
ask($db, "INSERT INTO t VALUES(3, 'third note')");
ask($db, "INSERT INTO five(a) VALUES('third note')");
ask($db, 'ALTER TABLE five RENAME TO six');
ask($db, 'ALTER TABLE six RENAME TO five');
ask($db, 'COMMIT');
ask($db, 'SELECT k FROM t');
sqlite_says($file, 'three', 'four', 'five');

echo "-- by a trigger\n";
$db->exec("CREATE TRIGGER added AFTER INSERT ON t BEGIN INSERT INTO five(rowid, a) VALUES(new.k, new.a); END;
    CREATE TRIGGER gone AFTER DELETE ON t BEGIN DELETE FROM four WHERE rowid = old.k; END;
    CREATE VIEW v AS SELECT k, a FROM t;
    CREATE TRIGGER other INSTEAD OF UPDATE ON v BEGIN UPDATE five SET a = new.a WHERE rowid = old.k; END");
ask($db, "INSERT INTO t VALUES(4, 'fourth note')");
ask($db, 'DELETE FROM t WHERE k = 1');
ask($db, "UPDATE v SET a = 'new note' WHERE k = 1");
$db->exec('DROP TRIGGER added; DROP TRIGGER gone; DROP TRIGGER other; DROP VIEW v; DELETE FROM t WHERE k = 3');
ask($db, 'SELECT k, a FROM t');
ask($db, "INSERT INTO of_t(of_t) VALUES('rebuild')");
sqlite_says($file, 'three', 'four', 'five', 'of_t');

echo "-- one of ours, and one of SQLite's in its place\n";
$ours = $argv[1] . '/ours.db';
$own = new SQLite3($ours);
$own->enableExceptions(true);
$own->exec('PRAGMA page_size = 512; CREATE VIRTUAL TABLE five USING fts5(a, b); CREATE TABLE five_note(five, note)');
$own->close();
copy($made, $file2 = $argv[1] . '/theirs.db');
$own = new SQLite3(':memory:');
$own->enableExceptions(true);
$own->exec("PRAGMA page_size = 512; CREATE VIRTUAL TABLE five USING fts5(a, b); ATTACH '$ours' AS o");
$insert = $own->prepare("INSERT INTO o.five VALUES(?, 'x')");
$insert->bindValue(1, 'a note');
$insert->execute();
$insert->reset();
ask($own, "UPDATE o.five SET b = 'y' WHERE a MATCH 'note'");
ask($own, 'SELECT * FROM o.five');
$own->exec("DETACH o; ATTACH '$file2' AS o");
try {
    $insert->execute();
    echo "written\n";
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
$insert->close();
ask($own, "INSERT INTO five VALUES('ours', 'z')");
ask($own, "INSERT INTO o.five(a) VALUES('new note')");
ask($own, "INSERT INTO four(a) VALUES('new note')");
ask($own, 'DELETE FROM o.five');
ask($own, 'SELECT * FROM main.five');
$own->close();
same($file2);

echo "-- VACUUM and DROP\n";
ask($db, 'VACUUM');
ask($db, "INSERT INTO four(a) VALUES('new note')");
sqlite_says($file, 'three', 'four', 'five', 'of_t', 'own');
foreach (['BEGIN', 'SAVEPOINT s'] as $begin) {
    ask($db, $begin);
    ask($db, 'DROP TABLE five');
    ask($db, "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'five%'");
    ask($db, $begin === 'BEGIN' ? 'ROLLBACK' : 'ROLLBACK TO s');
    if ($begin !== 'BEGIN') ask($db, 'RELEASE s');
    ask($db, "SELECT a FROM five WHERE five MATCH 'first'");
}
sqlite_says($file, 'three', 'four', 'five', 'of_t', 'own');
foreach (['three', 'five', '"a ""name"""', 'of_t', 'own'] as $t) ask($db, "DROP TABLE $t");
echo (int) @filesize("$file-wal"), " bytes are left in a log\n";
ask($db, 'SELECT * FROM own_content');
ask($db, 'SELECT name FROM sqlite_schema ORDER BY name');
ask($db, 'CREATE VIRTUAL TABLE five USING fts5(a, b)');
ask($db, 'INSERT INTO five SELECT a, b FROM four');
ask($db, "SELECT a FROM five WHERE five MATCH 'other'");
ask($db, 'DROP TABLE five');
$db->close();
sqlite_says($file, 'four');

echo "-- module names in capitals, and R*Tree tables\n";
copy($made = __DIR__ . '/module_in_capitals.db', $file = $argv[1] . '/capitals.db');
$db = new SQLite3(':memory:');
$db->enableExceptions(true);
$db->exec("PRAGMA page_size = 512; ATTACH '$file' AS o");
$own = new SQLite3($file);
$own->enableExceptions(true);
foreach (['three', 'four', 'five'] as $t) {
    ask($own, "INSERT INTO $t(a) VALUES('new note')");
    ask($own, "UPDATE $t SET a = 'new note' WHERE a MATCH 'first'");
    ask($own, "DELETE FROM $t");
    ask($own, "INSERT INTO $t($t) VALUES('optimize')");
    ask($own, "CREATE VIRTUAL TABLE IF NOT EXISTS $t USING FTS5(a)");
    ask($db, "DELETE FROM o.$t");
}
same($file);
foreach (['r', 'i', 'small'] as $t) {
    ask($own, "INSERT INTO $t VALUES(3, 1, 2)");
    ask($own, "REPLACE INTO $t VALUES(1, 1, 2)");
    ask($own, "UPDATE $t SET x0 = -1 WHERE id = 1");
    ask($own, "DELETE FROM $t WHERE id = 1");
    ask($own, "ALTER TABLE $t RENAME TO other");
    ask($own, "CREATE VIRTUAL TABLE IF NOT EXISTS $t USING RTREE(id, x0, x1)");
    ask($db, "DELETE FROM o.$t");
}
$own->exec('CREATE TABLE t(a); CREATE TRIGGER gone AFTER DELETE ON t BEGIN DELETE FROM r; END; INSERT INTO t VALUES(1)');
ask($own, 'DELETE FROM t');
$own->exec('DROP TRIGGER gone; VACUUM');
sqlite_says($file, 'three', 'four', 'five');
$own->exec('DROP TABLE r; DROP TABLE five');
ask($own, "SELECT name FROM sqlite_schema WHERE name LIKE 'r%' OR name LIKE 'five%'");
$own->close();
$db->close();
sqlite_says($file, 'three', 'four');
