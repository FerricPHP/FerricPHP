<?php // Full-text tables that SQLite made are written to like our own: with the index, by name, by a trigger, in an attached file and under a new name. (fts_of_sqlite.php says how the file was made.)
$file = $argv[1] . '/made.db';
copy(__DIR__ . '/fts_of_sqlite.db', $file);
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
function sound(SQLite3 $db, string ...$tables): void
{
    foreach ($tables as $t) ask($db, "INSERT INTO $t($t) VALUES('integrity-check')");
    ask($db, 'PRAGMA integrity_check');
}
foreach (['three', 'four', 'five', '"a ""name"""'] as $t) {
    $a = $t[0] === '"' ? '"a b"' : 'a';
    ask($db, "INSERT INTO $t($a) VALUES('new note')");
    ask($db, "INSERT INTO $t(rowid, $a) SELECT k + 10, a FROM t");
    ask($db, "REPLACE INTO $t(rowid, $a) VALUES(1, 'new note')");
    ask($db, "UPDATE $t SET $a = 'newer note' WHERE rowid = 1");
    ask($db, "DELETE FROM $t WHERE $t MATCH 'first'");
    ask($db, "SELECT rowid, $a FROM $t WHERE $t MATCH 'note' ORDER BY rowid");
    ask($db, "INSERT INTO $t($t) VALUES('optimize')");
    sound($db, $t);
}
ask($db, "INSERT INTO five(five, rank) VALUES('merge', 16)");
ask($db, "WITH n(x) AS (SELECT 'new note') INSERT INTO main.five(a) SELECT x FROM n RETURNING a, rowid, a || '!' AS c");
ask($db, "INSERT INTO four(a, b) VALUES(1, 2.5) RETURNING *");
ask($db, "DELETE FROM five RETURNING a");
ask($db, "UPDATE four SET a = 1 RETURNING a");
ask($db, 'BEGIN');
ask($db, "INSERT INTO five(a) VALUES('third note')");
ask($db, "INSERT INTO four(a) VALUES('third note')");
ask($db, 'ALTER TABLE five RENAME TO six');
ask($db, 'ALTER TABLE four RENAME TO "new four"');
ask($db, "INSERT INTO six(a) VALUES('fourth note')");
ask($db, 'COMMIT');
sound($db, 'three', '"new four"', 'six');
ask($db, "SELECT a FROM six WHERE six MATCH 'third OR fourth' ORDER BY a");
ask($db, 'SELECT type, name, tbl_name FROM sqlite_schema ORDER BY name');
ask($db, 'ALTER TABLE six RENAME TO three');
ask($db, 'ALTER TABLE six RENAME COLUMN a TO c');
ask($db, 'ALTER TABLE six ADD COLUMN c');
$db->exec("CREATE TRIGGER added AFTER INSERT ON t BEGIN INSERT INTO six(rowid, a) VALUES(new.k + 100, new.a); END;
    CREATE TRIGGER gone AFTER DELETE ON t BEGIN DELETE FROM three WHERE docid = old.k; END;
    CREATE VIEW v AS SELECT k, a FROM t;
    CREATE TRIGGER other INSTEAD OF UPDATE ON v BEGIN UPDATE six SET a = new.a WHERE rowid = old.k + 100; END");
ask($db, "INSERT INTO t VALUES(4, 'by a trigger')");
ask($db, "UPDATE v SET a = 'by another' WHERE k = 4");
ask($db, 'DELETE FROM t WHERE k = 2');
sound($db, 'three', 'six');
ask($db, "SELECT rowid, a FROM six WHERE six MATCH 'by'");
$db->close();
$own = new SQLite3(':memory:');
$own->enableExceptions(true);
$own->exec("PRAGMA page_size = 512; CREATE VIRTUAL TABLE six USING fts5(a); ATTACH '$file' AS o");
ask($own, "INSERT INTO six VALUES('ours')");
ask($own, "INSERT INTO o.six(a) VALUES('of the other file')");
ask($own, "UPDATE o.three SET b = 'y' WHERE a MATCH 'note'");
ask($own, "SELECT count(*) FROM o.six WHERE o.six MATCH 'other'");
ask($own, 'SELECT * FROM main.six');
$own->close();
$db = new SQLite3($file);
$db->enableExceptions(true);
sound($db, 'three', 'six');
foreach (['three', 'six', '"new four"', '"a ""name"""'] as $t) ask($db, "DROP TABLE $t");
ask($db, 'SELECT name FROM sqlite_schema ORDER BY name');
