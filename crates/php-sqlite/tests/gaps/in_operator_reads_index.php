<?php // IN (SELECT column FROM table) reads an index of that table, or its rowids, where SQLite does, and gives the same rows
$db = new SQLite3(':memory:');
$db->exec("ATTACH '{$argv[1]}/other.db' AS o");
function rows(string $sql): string
{
    global $db;
    $rows = @$db->query($sql);
    if (!$rows) return $db->lastErrorMsg();
    $all = [];
    while ($row = $rows->fetchArray(SQLITE3_NUM)) $all[] = implode(',', array_map('json_encode', $row));
    return implode(' ', $all);
}
function ask(string ...$all): void
{
    global $db;
    foreach ($all as $sql) {
        echo "  $sql\n    ", rows($sql), "\n";
        $plan = @$db->query("EXPLAIN QUERY PLAN $sql");
        while ($plan && $row = $plan->fetchArray(SQLITE3_ASSOC)) if (str_contains($row['detail'], 'IN-OPERATOR') || str_contains($row['detail'], 'LIST SUB')) echo '    ', preg_replace('/LIST SUBQUERY \d+/', 'LIST SUBQUERY', $row['detail']), "\n";
    }
}
$tables = [
    't(a INT, b INT)' => ['', 'i ON t(b)', 'i ON t(b DESC)', 'i ON t(b, a)', 'i ON t(a, b)', 'i ON t(b) WHERE b > 1', 'i ON t(b + 0)', 'i ON t(b COLLATE NOCASE)'],
    't(a INT, b INT UNIQUE)' => ['', 'i ON t(b DESC)'],
    't(b INTEGER PRIMARY KEY, a INT)' => ['', 'i ON t(b)'],
    't(a INT, b INT, PRIMARY KEY(b, a)) WITHOUT ROWID' => ['', 'i ON t(a)'],
    't(a INT, b INT PRIMARY KEY) WITHOUT ROWID' => [''],
    't(a TEXT, b TEXT COLLATE NOCASE)' => ['i ON t(b)', 'i ON t(b COLLATE BINARY)'],
    't(a, b REAL)' => ['i ON t(b)'],
    't(a, b)' => ['i ON t(b)', 'i ON t(b DESC)'],
];
$db->exec("CREATE TABLE x(id INTEGER PRIMARY KEY, n INT, s TEXT, v); INSERT INTO x VALUES(1, 1, '1', 1), (2, 2, 'b', '2'), (3, NULL, NULL, NULL), (4, 4, 'B', 4.0), (5, 9, '9', x'39'), (6, 3, '3.0', 3.5); CREATE INDEX xn ON x(n); CREATE INDEX xs ON x(s)");
foreach ($tables as $table => $indexes) foreach ($indexes as $index) foreach ([false, true] as $null) {
    $null = $null && !preg_match('/PRIMARY KEY/', $table);
    echo "$table $index", $null ? ' with NULL' : '', "\n";
    $db->exec("DROP TABLE IF EXISTS t; CREATE TABLE $table; INSERT INTO t(a, b) VALUES(1, 4), (2, 3), (3, 2), (4, 1)" . ($null ? ', (5, NULL)' : '') . ($index ? "; CREATE INDEX $index" : ''));
    ask('SELECT id FROM x WHERE n IN (SELECT b FROM t)', 'SELECT id FROM x WHERE +n IN (SELECT b FROM t)', 'SELECT id FROM x WHERE n NOT IN (SELECT b FROM t)', 'SELECT id, n IN (SELECT b FROM t), n NOT IN (SELECT b FROM t) FROM x',
        'SELECT id, s IN (SELECT b FROM t), v IN (SELECT b FROM t), +v IN (SELECT b FROM t) FROM x', 'SELECT id FROM x WHERE s IN (SELECT b FROM t)', 'SELECT id, (id, n) IN (SELECT a, b FROM t), (n, id) NOT IN (SELECT b, a FROM t) FROM x',
        'SELECT id FROM x WHERE id IN (SELECT b FROM t)', 'SELECT id FROM x WHERE id IN (SELECT rowid FROM t)', 'SELECT id FROM x WHERE v IN (SELECT rowid FROM t)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t) ORDER BY n DESC', 'SELECT a FROM t WHERE a IN (SELECT b FROM t)');
}
echo "others\n";
$db->exec('DROP TABLE t; CREATE TABLE t(a INT, b INT); CREATE INDEX i ON t(b); INSERT INTO t VALUES(1, 4), (2, 3), (3, 2), (4, 1); CREATE VIEW w AS SELECT b FROM t; CREATE TABLE o.t2(k INTEGER PRIMARY KEY, c INT UNIQUE); INSERT INTO o.t2 VALUES(1, 2), (2, 9), (7, 4); CREATE TABLE log(l)');
ask('SELECT id FROM x WHERE n IN (SELECT DISTINCT b FROM t)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t ORDER BY b DESC)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t LIMIT 2)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t WHERE 1)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t WHERE b > 0)',
    'SELECT id FROM x WHERE n IN (SELECT b + 0 FROM t)', 'SELECT id FROM x WHERE n IN (SELECT max(b) FROM t)', 'SELECT id FROM x WHERE n IN (SELECT b FROM w)', 'SELECT id FROM x WHERE n IN t', 'SELECT id FROM x WHERE n IN (SELECT b FROM t UNION SELECT 9)', 'SELECT id FROM x WHERE n IN (SELECT x.n FROM t)', 'SELECT id FROM x WHERE n IN (SELECT b FROM t GROUP BY b)',
    'SELECT id FROM x WHERE n IN (SELECT c FROM o.t2)', 'SELECT id FROM x WHERE +n IN (SELECT k FROM t2)', 'SELECT id FROM x WHERE n IN (SELECT c FROM t2) OR id IN (SELECT k FROM t2)', 'SELECT id, (SELECT count(*) FROM t WHERE b IN (SELECT c FROM t2) AND a < x.id) FROM x', 'SELECT id, CASE WHEN n IN (SELECT b FROM t) THEN 1 WHEN n IS NULL THEN 2 END FROM x',
    'SELECT x.id, y.id FROM x LEFT JOIN x y ON y.n IN (SELECT c FROM t2) AND y.id > x.id WHERE x.id > 2', 'SELECT x.id, t2.k FROM t2 RIGHT JOIN x ON t2.k = x.id WHERE x.n IN (SELECT c FROM t2)', 'SELECT sum(n) FROM x GROUP BY id HAVING id IN (SELECT k FROM t2)');
foreach (['DELETE FROM t WHERE a IN (SELECT b FROM t WHERE b < 3)', 'DELETE FROM t WHERE a IN (SELECT b FROM t)', 'UPDATE t SET b = b + 1 WHERE a IN (SELECT b FROM t)', 'UPDATE t SET b = b + 10 WHERE b IN (SELECT b FROM t)', 'UPDATE t SET b = 100 + (a IN (SELECT b FROM t))', 'UPDATE t SET b = a IN (SELECT b FROM t) RETURNING a, b, a IN (SELECT b FROM t)',
    'INSERT INTO t SELECT b, a + 4 FROM t WHERE a IN (SELECT b FROM t) AND a + 4 NOT IN (SELECT b FROM t)', 'INSERT INTO t VALUES(7, 3 IN (SELECT b FROM t)) RETURNING a IN (SELECT b FROM t), b IN (SELECT b FROM t)', 'INSERT INTO t SELECT id, id FROM x WHERE id NOT IN (SELECT b FROM t)'] as $sql) foreach ([false, true] as $trigger) {
    $db->exec('SAVEPOINT s');
    if ($trigger) $db->exec('CREATE TRIGGER g AFTER DELETE ON t BEGIN INSERT INTO log SELECT old.a IN (SELECT b FROM t); END; CREATE TRIGGER h AFTER UPDATE ON t BEGIN INSERT INTO log SELECT new.a IN (SELECT b FROM t); END; CREATE TRIGGER k AFTER INSERT ON t BEGIN INSERT INTO log SELECT new.a IN (SELECT b FROM t); END');
    echo "  $sql\n    ", rows($sql), "\n    ", rows('SELECT * FROM t ORDER BY a, b'), '; ', rows('SELECT l FROM log'), '; ', rows('PRAGMA integrity_check'), "\n";
    $db->exec('ROLLBACK TO s; RELEASE s');
}
