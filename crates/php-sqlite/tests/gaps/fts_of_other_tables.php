<?php // Full-text tables whose texts are in a table of the application: content=, with and without the triggers that keep them.
$file = $argv[1] . '/of.db';
$db = new SQLite3($file);
$db->enableExceptions(true);
function ask(SQLite3 $db, string ...$all): void
{
    foreach ($all as $sql) {
        echo $sql, "\n";
        try {
            $rows = $db->query($sql);
            while ($rows->numColumns() && $row = $rows->fetchArray(SQLITE3_NUM)) echo '  ', json_encode($row), "\n";
            if (!$rows->numColumns()) echo '  ', $db->changes(), ' ', $db->lastInsertRowID(), "\n";
            $rows->finalize();
        } catch (Exception $e) {
            echo '  ', preg_replace('/^Unable to \w+ statement: /', '', $e->getMessage()), "\n";
        }
    }
}
function index(SQLite3 $db, string ...$tables): void
{
    foreach ($tables as $t) {
        foreach (["SELECT * FROM {$t}_docsize", "SELECT hex(block) FROM {$t}_data ORDER BY id", "SELECT hex(root) FROM {$t}_segdir", "SELECT hex(value) FROM {$t}_stat"] as $sql) {
            try {
                $rows = @$db->query($sql);
                while ($rows && $row = $rows->fetchArray(SQLITE3_NUM)) echo "  $t ", json_encode(array_map(fn($v) => is_string($v) ? bin2hex($v) : $v, $row)), "\n";
            } catch (Exception) {
            }
        }
    }
}
ask($db, 'CREATE TABLE t(id INTEGER PRIMARY KEY, a, b, c)', "INSERT INTO t VALUES(1, 'first note', 'one', 0), (5, 'second note', 'two', 0), (9, NULL, 3.5, x'41')");
foreach (["fts5(a, b, content='t', content_rowid='id')", "fts4(content='t', a, b)", "fts4(content=t, notindexed=c)"] as $i => $module) {
    $v = "v$i";
    ask($db, "CREATE VIRTUAL TABLE $v USING $module", "SELECT name, sql FROM sqlite_schema WHERE name LIKE '$v%' ORDER BY name", "PRAGMA table_xinfo($v)");
    ask($db, "SELECT * FROM $v", "INSERT INTO $v($v) VALUES('rebuild')", "SELECT rowid, a FROM $v WHERE $v MATCH 'note' ORDER BY rowid", "SELECT rowid, * FROM $v WHERE b MATCH 'one'", "INSERT INTO $v($v) VALUES('integrity-check')");
    index($db, $v);
    ask($db, "UPDATE $v SET (a, b) = ('x', b || 'y') WHERE $v MATCH 'first'", "DELETE FROM $v WHERE a MATCH 'second'");
    index($db, $v);
    $x = $i == 2 ? ", 'x'" : '';
    ask($db, "INSERT INTO $v(rowid, a, b) VALUES(20, 'not in the table', 'there')", "INSERT INTO $v(a, b) VALUES('no id', 'here')", "INSERT INTO $v VALUES('no id', 'again'$x)", "INSERT INTO $v(a, rowid) VALUES('text id', '30')", "INSERT INTO $v(a, rowid) VALUES('text id', 'x')", "INSERT INTO $v(rowid, a) SELECT id + 50, a FROM t", "INSERT INTO $v DEFAULT VALUES");
    ask($db, "INSERT INTO $v(rowid, nix) VALUES(1, 2)", "INSERT INTO $v(rowid, a) VALUES(1, 2, 3)", "INSERT INTO $v VALUES(1)", "INSERT INTO $v(a) VALUES('x') ON CONFLICT DO NOTHING");
    index($db, $v);
    ask($db, "UPDATE $v SET a = 'another note' WHERE rowid = 5", "UPDATE $v SET rowid = 77 WHERE rowid = 1", "DELETE FROM $v WHERE rowid = 9", "SELECT * FROM t");
    index($db, $v);
    ask($db, "INSERT INTO $v($v, rowid, a, b) VALUES('delete', 20, 'not in the table', 'there')", "INSERT INTO $v($v) VALUES('delete-all')", "INSERT INTO $v($v) VALUES('rebuild')", "INSERT INTO $v($v) VALUES('optimize')", "INSERT INTO $v($v) VALUES('integrity-check')");
    index($db, $v);
    ask($db, 'BEGIN', "INSERT INTO $v(rowid, a) VALUES(3, 'gone again')");
    $db->exec('SAVEPOINT s');
    ask($db, "INSERT INTO $v(rowid, a) VALUES(4, 'gone too')", 'ROLLBACK TO s', 'ROLLBACK');
    index($db, $v);
}
echo "-- with triggers\n";
$db->exec("CREATE TRIGGER t_ai AFTER INSERT ON t BEGIN INSERT INTO v0(rowid, a, b) VALUES(new.id, new.a, new.b); INSERT INTO v1(docid, a, b) VALUES(new.id, new.a, new.b); END;
    CREATE TRIGGER t_ad AFTER DELETE ON t BEGIN INSERT INTO v0(v0, rowid, a, b) VALUES('delete', old.id, old.a, old.b); END;
    CREATE TRIGGER t_bd BEFORE DELETE ON t BEGIN DELETE FROM v1 WHERE docid = old.id; END;
    CREATE TRIGGER t_bu BEFORE UPDATE ON t BEGIN DELETE FROM v1 WHERE docid = old.id; END;
    CREATE TRIGGER t_au AFTER UPDATE ON t BEGIN INSERT INTO v0(v0, rowid, a, b) VALUES('delete', old.id, old.a, old.b); INSERT INTO v0(rowid, a, b) VALUES(new.id, new.a, new.b); INSERT INTO v1(docid, a, b) VALUES(new.id, new.a, new.b); END");
ask($db, "INSERT INTO t VALUES(2, 'a new row', 'b', 1), (3, 'and its words', 'b', 2)", "UPDATE t SET a = a || ' changed' WHERE id < 3", 'DELETE FROM t WHERE id IN (1, 9)', "UPDATE t SET a = 'replaced' WHERE id = 5", "UPDATE t SET id = id + 100 WHERE id = 3");
foreach (['v0', 'v1'] as $v) ask($db, "SELECT rowid, a FROM $v WHERE $v MATCH 'words OR changed OR replaced' ORDER BY rowid", "INSERT INTO $v($v) VALUES('integrity-check')", "SELECT count(*) FROM $v WHERE $v MATCH 'note'");
ask($db, "INSERT INTO v0(v0, rank) VALUES('integrity-check', 1)");
index($db, 'v0', 'v1');
echo "-- other names\n";
ask($db, 'ALTER TABLE v0 RENAME TO w', "INSERT INTO w(rowid, a) VALUES(7, 'x')", "INSERT INTO w(w, rowid, a) VALUES('delete', 7, 'x')", "INSERT INTO w(w, rank) VALUES('integrity-check', 1)", "SELECT snippet(w, 0, '<', '>', '', 5) FROM w WHERE w MATCH 'words'", 'DROP TABLE w', 'DROP TABLE v1', 'DROP TABLE v2', "SELECT name FROM sqlite_schema WHERE type = 'table'", 'SELECT count(*) FROM t');
ask($db, 'CREATE VIEW p AS SELECT id AS rowid, a || b AS ab FROM t', "CREATE VIRTUAL TABLE of_view USING fts5(ab, content=p)", "INSERT INTO of_view(of_view) VALUES('rebuild')", "SELECT * FROM of_view WHERE of_view MATCH 'rep*'", "CREATE VIRTUAL TABLE nix USING fts4(content=missing)", "CREATE VIRTUAL TABLE nix USING fts5(a, content=nix)", "INSERT INTO nix(rowid, a) VALUES(1, 'x')", 'DROP TABLE nix');
$db->close();
$db = new SQLite3(':memory:');
$db->enableExceptions(true);
$db->exec("CREATE TABLE t(ab); INSERT INTO t VALUES('of main'); ATTACH '$file' AS o; CREATE VIRTUAL TABLE o.x USING fts5(a, content=t, content_rowid=id)");
ask($db, "INSERT INTO x(x) VALUES('rebuild')", "SELECT rowid, a FROM x WHERE x MATCH 'words'", 'SELECT * FROM of_view', "UPDATE x SET a = 'y' WHERE rowid = 5", 'DELETE FROM o.x WHERE rowid = 2');
