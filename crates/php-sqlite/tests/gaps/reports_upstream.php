<?php // The examples of open reports on the engine (their numbers in tursodatabase/turso): each does here what it does in SQLite.
$dir = $argv[1];
function ask(SQLite3 $db, string ...$all): void
{
    foreach ($all as $sql) {
        echo '  ', strlen($sql) > 110 ? substr($sql, 0, 110) . '...' : $sql, "\n";
        $rows = @$db->query($sql);
        if (!$rows) echo '    ', $db->lastErrorMsg(), "\n";
        while ($rows && $rows->numColumns() && $row = @$rows->fetchArray(SQLITE3_NUM)) echo '    ', json_encode($row), "\n";
        if ($rows && $db->lastErrorCode() && $db->lastErrorCode() < 100) echo '    ', $db->lastErrorMsg(), "\n";
    }
}
/** Makes a file, changes its bytes, and opens it again. */
function file_with(int $number, string $sql, ?callable $change = null): SQLite3
{
    global $dir;
    echo "#$number\n";
    $file = "$dir/$number.db";
    $db = new SQLite3($file);
    ini_set('sqlite3.defensive', 1);
    if (!@$db->exec($sql)) echo '  ', $db->lastErrorMsg(), "\n";
    $db->close();
    if ($change) file_put_contents($file, $change(file_get_contents($file)));
    return new SQLite3($file);
}
const MANY = 'WITH n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 40)';
ask(file_with(14577, 'PRAGMA auto_vacuum = full; CREATE TABLE t(a); CREATE TABLE u(x); DROP TABLE u'), 'PRAGMA integrity_check', 'PRAGMA page_count', 'PRAGMA auto_vacuum');
ask(file_with(14387, 'PRAGMA page_size = 512; PRAGMA auto_vacuum = 1; CREATE TABLE t(a); INSERT INTO t VALUES(zeroblob(400)), (zeroblob(400))'), 'PRAGMA integrity_check', 'INSERT INTO t SELECT zeroblob(3000) FROM t', 'DELETE FROM t WHERE rowid < 3', 'PRAGMA integrity_check', 'PRAGMA page_count');
ask(file_with(14509, "CREATE TABLE t(a TEXT); CREATE INDEX i ON t(a); INSERT INTO t VALUES('bb')", function (string $bytes) {
    $at = strrpos($bytes, "\x03\x11\x09bb");
    return substr($bytes, 0, $at + 1) . "\x7f" . substr($bytes, $at + 2);
}), "SELECT rowid FROM t WHERE a = 'bb'", "SELECT rowid FROM t WHERE a > 'aa' ORDER BY a", 'SELECT * FROM t', "INSERT INTO t VALUES('bc')");
foreach ([3, 2, 0, 500] as $pages) {
    echo "a count of $pages\n";
    @unlink("$dir/14117.db");
    ask(file_with(14117, 'CREATE TABLE t(a); INSERT INTO t ' . MANY . ' SELECT hex(zeroblob(1500)) FROM n', function (string $bytes) use ($pages) {
        return substr_replace(substr_replace($bytes, pack('N', $pages), 28, 4), "\0\0\0\0", 92, 4);
    }), 'PRAGMA page_count', 'CREATE TABLE u(b)', 'INSERT INTO u VALUES(hex(zeroblob(9000)))', 'DELETE FROM t WHERE rowid = 7', 'SELECT count(*), sum(length(a)) FROM t', 'PRAGMA integrity_check', 'PRAGMA page_count');
}
ask(file_with(11291, "CREATE TABLE t(a, b, PRIMARY KEY(a COLLATE nocase, b)) WITHOUT ROWID; INSERT INTO t VALUES('A', 1); CREATE TABLE r(a, b, PRIMARY KEY(a COLLATE rtrim)) WITHOUT ROWID; INSERT INTO r " . MANY . " SELECT char(65 + x % 26) || x || '  ', x FROM n"), "INSERT INTO t VALUES('a', 1)", "INSERT INTO r VALUES('C2', 9)", 'SELECT count(*) FROM t', "INSERT INTO r VALUES('c2', 9)", 'PRAGMA integrity_check', "SELECT b FROM r WHERE a = 'C2' COLLATE rtrim");
foreach (['a TEXT UNIQUE, UNIQUE(a COLLATE NOCASE)', 'a, b, UNIQUE(a, b), UNIQUE(a COLLATE NOCASE, b)', 'a TEXT, UNIQUE(a), UNIQUE(a COLLATE NOCASE), UNIQUE(a COLLATE RTRIM)', 'a TEXT PRIMARY KEY, UNIQUE(a COLLATE NOCASE)', 'a TEXT, UNIQUE(a COLLATE NOCASE), PRIMARY KEY(a)', 'a TEXT COLLATE NOCASE, UNIQUE(a COLLATE BINARY), PRIMARY KEY(a)', 'a TEXT, UNIQUE(a), PRIMARY KEY(a COLLATE NOCASE)', 'a TEXT, UNIQUE(a COLLATE BINARY), PRIMARY KEY(a DESC)'] as $i => $columns) {
    ask(file_with(14548 * 10 + $i, "CREATE TABLE t($columns); INSERT INTO t(a) VALUES('x')"), 'SELECT * FROM t', "INSERT INTO t(a) VALUES('X')", "INSERT INTO t(a) VALUES('x ')", 'SELECT name, tbl_name FROM sqlite_schema', 'PRAGMA integrity_check', 'PRAGMA index_list(t)');
}
ask(file_with(12728, 'CREATE TABLE Par(a UNIQUE); CREATE TABLE "Kid Two"(b REFERENCES Par(a)); CREATE INDEX Ix ON Par(a); INSERT INTO Par VALUES(1)'), 'ALTER TABLE Par RENAME TO q', 'ALTER TABLE "kid two" RENAME TO Kid', 'SELECT type, name, tbl_name, sql FROM sqlite_schema');
ask(new SQLite3("$dir/12728.db"), 'SELECT * FROM q', 'DROP TABLE Kid', 'DROP TABLE q', 'SELECT count(*) FROM sqlite_schema', 'PRAGMA integrity_check');
ask(file_with(11661, 'CREATE TABLE t(id INTEGER PRIMARY KEY, s TEXT); CREATE INDEX i ON t(julianday(s))'), "INSERT INTO t VALUES(1, 'now')", "INSERT INTO t VALUES(2, '2024-01-01')", "UPDATE t SET s = 'now' WHERE id = 2", "UPDATE t SET s = '2024-01-02' WHERE id = 2", 'PRAGMA integrity_check', "CREATE TABLE c(s TEXT CHECK (date(s) > '2000-01-01'))", "INSERT INTO c VALUES('now')", 'CREATE TABLE g(s TEXT, j REAL AS (julianday(s)))', "INSERT INTO g VALUES('now')", 'SELECT j > 0 FROM g', "CREATE INDEX p ON t(s) WHERE datetime(s, 'localtime') > ''", "INSERT INTO t VALUES(3, '2024-01-01')");
