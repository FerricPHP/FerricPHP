<?php // ANALYZE counts at once in the transaction that it runs in, and for other connections after COMMIT; ROLLBACK takes it back. And window functions beside LIMIT.
$dir = $argv[1] ?? sys_get_temp_dir();
@unlink("$dir/analyze.db");
$d = new SQLite3("$dir/analyze.db");
$d->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a INTEGER, b INTEGER); CREATE INDEX t_ab ON t(a, b);
    INSERT INTO t WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 400) SELECT x, 3 - x / 200, x % 10 FROM n");
function rows(SQLite3 $d, string $query): string {
    $shown = '';
    $all = @$d->query($query);
    while ($all && $row = @$all->fetchArray(SQLITE3_NUM)) $shown .= ' ' . implode('/', $row);
    return $shown . ($d->lastErrorCode() && $d->lastErrorCode() != 101 ? ' ' . $d->lastErrorMsg() : '');
}
$query = 'SELECT id FROM t WHERE b = 5 LIMIT 3';
$other = new SQLite3("$dir/analyze.db");
echo 'before:', rows($d, $query), "\n";
foreach (['ROLLBACK', 'COMMIT'] as $end) {
    $d->exec('BEGIN; ANALYZE');
    echo 'in the transaction:', rows($d, $query), ', another connection:', rows($other, $query), "\n";
    $d->exec($end);
    $new = new SQLite3("$dir/analyze.db");
    echo "after $end:", rows($d, $query), ', another connection:', rows($other, $query), ', a new one:', rows($new, $query), "\n";
    $new->close();
}
$d->exec("CREATE TABLE n(id INTEGER PRIMARY KEY, v TEXT, n); INSERT INTO n VALUES (1, 'first', 1), (2, 'second', 2), (3, 'third', 0), (4, 'x', 1)");
foreach (['ORDER BY id) FROM n ORDER BY id LIMIT 2', 'ORDER BY id) FROM n LIMIT 2', 'ORDER BY id) FROM n', 'ORDER BY id DESC) FROM n LIMIT 1', 'ORDER BY id) FROM n ORDER BY id DESC LIMIT 1',
    'PARTITION BY n>0 ORDER BY id) FROM n ORDER BY n>0 DESC, id LIMIT 1', 'PARTITION BY n=0 ORDER BY id DESC) FROM n ORDER BY n=0 LIMIT 3', 'ORDER BY id) FROM n ORDER BY id, v LIMIT 2'] as $rest) {
    echo "$rest:", rows($d, "SELECT id, nth_value(v, n) OVER ($rest"), "\n";
}
unlink("$dir/analyze.db");
