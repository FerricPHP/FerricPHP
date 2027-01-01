<?php // Databases with pages of different sizes on one connection: rows go from one to the other, by the statements that copy trees too.
$dir = $argv[1];
foreach ([512, 4096, 65536] as $size) {
    $db = new SQLite3("$dir/$size.db");
    $db->exec("PRAGMA page_size = $size; CREATE TABLE t(id INTEGER PRIMARY KEY, a, b); CREATE INDEX i ON t(a); CREATE TABLE w(k PRIMARY KEY, v) WITHOUT ROWID;
        WITH n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 300) INSERT INTO t SELECT x, x * 7 % 100, substr(hex(zeroblob(1500)), 1, x * 10) || $size FROM n; INSERT INTO w SELECT a || '-' || id, b FROM t");
    $db->close();
}
function ask(SQLite3 $db, string ...$all): void
{
    foreach ($all as $sql) {
        echo $sql, "\n";
        $rows = @$db->query($sql);
        if (!$rows) echo '  ', $db->lastErrorMsg(), "\n";
        while ($rows && $rows->numColumns() && $row = $rows->fetchArray(SQLITE3_NUM)) echo '  ', json_encode($row), "\n";
    }
}
foreach ([[512, 65536], [65536, 512], [4096, 512], [0, 512], [0, 65536]] as [$one, $two]) {
    echo "== $one and $two\n";
    $a = "$dir/a.db";
    $b = "$dir/b.db";
    @unlink($a);
    if ($one) copy("$dir/$one.db", $a);
    copy("$dir/$two.db", $b);
    $db = new SQLite3($one ? $a : ':memory:');
    if (!$one) $db->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a, b); CREATE INDEX i ON t(a); CREATE TABLE w(k PRIMARY KEY, v) WITHOUT ROWID; INSERT INTO t VALUES(1, 2, 'x')");
    if (!@$db->exec("ATTACH '$b' AS o")) echo $db->lastErrorMsg(), "\n";
    ask($db, 'PRAGMA main.page_size', 'PRAGMA o.page_size');
    ask($db, 'SELECT count(*), sum(length(main.t.b)), sum(length(o.t.b)) FROM main.t JOIN o.t USING(a)', 'SELECT x.id, y.id FROM o.t x, main.t y WHERE x.b > y.b ORDER BY x.b DESC, y.b, x.id, y.id LIMIT 3', 'SELECT count(DISTINCT b), count(DISTINCT substr(b, 1, 2000)) FROM (SELECT b FROM o.t UNION ALL SELECT b FROM main.t)');
    ask($db, 'CREATE TABLE main.c(id INTEGER PRIMARY KEY, a, b)', 'INSERT INTO main.c SELECT * FROM o.t', 'CREATE TABLE o.c AS SELECT * FROM main.t', 'CREATE TABLE o.d(id INTEGER PRIMARY KEY, a, b)', 'INSERT INTO o.d SELECT * FROM main.t', 'CREATE INDEX o.e ON c(b, a)', 'BEGIN', "UPDATE o.c SET b = b || (SELECT max(b) FROM main.c WHERE c.a = a)", 'SAVEPOINT s', 'DELETE FROM main.c WHERE id % 3 = 0', 'DELETE FROM o.w', 'INSERT INTO o.w SELECT * FROM main.w', 'ROLLBACK TO s', 'UPDATE main.c SET b = (SELECT b FROM o.c WHERE c.id = id) WHERE id < 20', 'COMMIT');
    ask($db, 'INSERT INTO main.w SELECT k || \'o\', v FROM o.w', 'VACUUM', 'VACUUM o', 'PRAGMA main.integrity_check', 'PRAGMA o.integrity_check', 'SELECT count(*), sum(length(b)) FROM main.c', 'SELECT count(*), sum(length(b)) FROM o.c', 'SELECT count(*), sum(length(b)) FROM o.d', 'SELECT count(*), sum(length(v)) FROM main.w', 'PRAGMA o.page_size');
    $db->close();
    $db = new SQLite3($b);
    ask($db, 'PRAGMA integrity_check', 'PRAGMA page_size', 'SELECT count(*), sum(length(b)) FROM c');
    $db->close();
}
