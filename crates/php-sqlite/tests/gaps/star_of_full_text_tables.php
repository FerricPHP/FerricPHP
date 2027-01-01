<?php // `*` beside the rowid of a full-text table, in joins and under other names; and tables of one name in two databases.
$db = new SQLite3(':memory:');
$db->enableExceptions(true);
function ask(SQLite3 $db, string ...$all): void
{
    foreach ($all as $sql) {
        echo $sql, "\n";
        try {
            $rows = $db->query($sql);
            while ($rows->numColumns() && $row = $rows->fetchArray(SQLITE3_ASSOC)) echo '  ', json_encode($row), "\n";
        } catch (Exception $e) {
            echo '  ', preg_replace('/^Unable to \w+ statement: /', '', $e->getMessage()), "\n";
        }
    }
}
foreach (['fts5', 'fts4', 'fts3'] as $m) {
    $db->exec("CREATE VIRTUAL TABLE f USING $m(a, b); INSERT INTO f VALUES('one word', 'x'), ('two words', 'y'); CREATE TABLE IF NOT EXISTS t(id INTEGER PRIMARY KEY, c); INSERT OR IGNORE INTO t VALUES(1, 'c1'), (2, 'c2')");
    ask($db, 'SELECT rowid, * FROM f', 'SELECT *, rowid FROM f WHERE f MATCH \'word*\' ORDER BY rowid', 'SELECT f.*, f.rowid AS r FROM f', 'SELECT x.*, x.rowid FROM f AS x WHERE x.a MATCH \'two\'', 'SELECT * FROM f JOIN t ON t.id = f.rowid', 'SELECT t.*, f.rowid AS r, f.* FROM t, f WHERE t.id = f.rowid AND f MATCH \'one\'', 'SELECT * FROM t LEFT JOIN f ON f.rowid = t.id AND f.a = \'one word\'', 'SELECT * FROM (SELECT rowid, * FROM f) WHERE rowid = 2', 'SELECT * FROM f JOIN f AS g USING(a)', 'SELECT count(*) FROM (SELECT * FROM f NATURAL JOIN t)', 'INSERT INTO f SELECT * FROM f WHERE rowid = 1', 'SELECT rowid, * FROM f', 'INSERT INTO f SELECT * FROM t, f');
    $db->exec('DROP TABLE f');
}
$db->exec("ATTACH ':memory:' AS o; CREATE VIRTUAL TABLE main.v USING fts5(a); CREATE VIRTUAL TABLE o.v USING fts4(b, c); CREATE TEMP TABLE log(x); CREATE TABLE o.t(x); CREATE TRIGGER o.added AFTER INSERT ON t BEGIN INSERT INTO v(b) VALUES(new.x); END");
ask($db, "INSERT INTO v VALUES('of main')", "INSERT INTO o.v VALUES('of o', 'c')", "INSERT INTO o.t VALUES('by a trigger')", "SELECT * FROM v WHERE v MATCH 'of OR by'", "SELECT * FROM o.v WHERE b MATCH 'of OR by'", "INSERT INTO v(v) VALUES('integrity-check')", "INSERT INTO o.v(v) VALUES('integrity-check')", "BEGIN", "INSERT INTO o.v VALUES('more', 'of o')", "INSERT INTO v VALUES('more')", "UPDATE o.v SET b = 'less' WHERE b = 'more'", "DELETE FROM v WHERE v MATCH 'more'", "COMMIT", "INSERT INTO v(v) VALUES('integrity-check')", "INSERT INTO o.v(v) VALUES('integrity-check')", "DETACH o", "ATTACH ':memory:' AS p", "CREATE VIRTUAL TABLE p.v USING fts5(z)", "INSERT INTO p.v VALUES('in the third')", "INSERT INTO p.v(v) VALUES('integrity-check')", "SELECT * FROM p.v", "SELECT * FROM v");
