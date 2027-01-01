<?php // A whole number in a REAL column is stored as an integer if that takes less than 8 bytes, and read as a real
$dir = $argv[1];
$show = function (SQLite3 $d, string $sql) {
    echo "  $sql: ";
    try {
        $r = $d->query($sql);
        $rows = [];
        while ($r !== true && $r->numColumns() && $row = $r->fetchArray(SQLITE3_NUM)) {
            $rows[] = implode('|', array_map(fn($v) => var_export($v, true), $row));
        }
        echo implode(', ', $rows), "\n";
    } catch (Throwable $e) {
        echo $e->getMessage(), "\n";
    }
};
$open = function (string $file) {
    $d = new SQLite3($file);
    $d->enableExceptions(true);
    return $d;
};

echo "pages\n";
$d = $open("$dir/pages.db");
$d->exec('PRAGMA page_size = 4096; CREATE TABLE t(a REAL, b REAL, c REAL); BEGIN');
$s = $d->prepare('INSERT INTO t VALUES(?, ?, ?)');
for ($i = 0; $i < 20000; $i++) {
    foreach ([$i, $i * 2, -$i] as $n => $v) {
        $s->bindValue($n + 1, (float) $v, SQLITE3_FLOAT);
    }
    $s->execute();
    $s->reset();
}
$d->exec('COMMIT');
$show($d, 'PRAGMA page_count');
$d->exec('CREATE INDEX i ON t(b)');
$show($d, 'PRAGMA page_count');
$d->exec('UPDATE t SET a = a + 1, b = b + 1');
$show($d, 'PRAGMA page_count');
$d->exec('UPDATE t SET a = a + 0.5');
$show($d, 'PRAGMA page_count');
$d->exec('VACUUM');
$show($d, 'PRAGMA page_count');
$show($d, 'SELECT sum(a), sum(b), sum(c), typeof(max(b)) FROM t');
$show($d, 'PRAGMA integrity_check');
$d->close();

$values = ['0', '1', '-1', '1.5', '-0.0', '127', '128', '-128', '-129', '32767', '32768', '2147483647', '2147483648',
    '140737488355327', '140737488355328', '-140737488355328', '-140737488355329', '9007199254740992', '9007199254740993',
    '9e18', '9223372036854775807', '1e300', "'12'", "'12.0'", "'x'", "x'31'", 'NULL', '1e0', '9e999'];
$tables = [
    'rowid' => 'CREATE TABLE t(id INTEGER PRIMARY KEY, a REAL, b DOUBLE, n NUMERIC, x)',
    'without rowid' => 'CREATE TABLE t(a REAL, b DOUBLE, n NUMERIC, x, id INTEGER PRIMARY KEY) WITHOUT ROWID',
    'key of reals' => 'CREATE TABLE t(id INTEGER, a REAL, b DOUBLE, n NUMERIC, x, PRIMARY KEY(a, id)) WITHOUT ROWID',
    'strict' => 'CREATE TABLE t(id INTEGER PRIMARY KEY, a REAL, b REAL, n ANY, x ANY) STRICT',
    'generated' => 'CREATE TABLE t(id INTEGER PRIMARY KEY, a REAL, b REAL, n NUMERIC, x, v REAL AS (a + 1), s REAL AS (id) STORED)',
];
foreach ($tables as $name => $sql) {
    echo "$name\n";
    $file = "$dir/values.db";
    @unlink($file);
    $d = $open($file);
    $d->exec("PRAGMA page_size = 4096; $sql; CREATE INDEX ia ON t(a); CREATE INDEX ie ON t(b + 0.0)"
        . ($name === 'generated' ? '; CREATE INDEX iv ON t(v, s)' : ''));
    foreach ($values as $i => $v) {
        foreach (["INSERT INTO t(id, a, b, n, x) VALUES($i, $v, $v, $v, $v)"] as $q) {
            try {
                $d->exec($q);
            } catch (Exception $e) {
                echo "  $v: ", $e->getMessage(), "\n";
            }
        }
    }
    $d->exec('CREATE INDEX later ON t(b, a)');
    foreach ([
        'SELECT id, a, typeof(a), b, n, typeof(n), x FROM t NOT INDEXED ORDER BY id',
        'SELECT a, typeof(a) FROM t INDEXED BY ia WHERE a > -1000 ORDER BY a, id',
        'SELECT b, a, typeof(b), typeof(a) FROM t INDEXED BY later WHERE b > 100 ORDER BY b, a, id',
        'SELECT id FROM t WHERE a = 12 ORDER BY id',
        'SELECT id FROM t WHERE a > 4.5 ORDER BY id',
        'SELECT id FROM t WHERE b + 0.0 = 1 ORDER BY id',
        'SELECT a, count(*), typeof(a) FROM t GROUP BY a ORDER BY a',
        'SELECT DISTINCT a / 2 FROM t ORDER BY 1',
        'SELECT max(a), min(a), typeof(min(a)), total(b) FROM t WHERE typeof(a) = \'real\' AND a < 1e200',
        'SELECT group_concat(a, \' \') FROM (SELECT a FROM t ORDER BY id)',
        'SELECT x.a, y.b FROM t x JOIN t y ON x.a = y.a AND x.id < y.id ORDER BY x.id, y.id',
        'SELECT a || \'\', a + 0, CAST(a AS TEXT), CAST(a AS INTEGER) FROM t WHERE id < 8 ORDER BY id',
    ] as $q) {
        $show($d, $q);
    }
    if ($name === 'generated') {
        $show($d, 'SELECT v, s, typeof(v), typeof(s) FROM t ORDER BY id');
        $show($d, 'SELECT v, s, typeof(v) FROM t INDEXED BY iv WHERE v = 2');
    }
    foreach ([
        'UPDATE t SET x = 1 WHERE id = 0 RETURNING a, b, x',
        'UPDATE t SET a = 7, b = 7.0 WHERE id = 1 RETURNING a, typeof(a), b',
        'UPDATE t SET a = b + 1 WHERE id = 2 RETURNING quote(a), b',
        'INSERT INTO t(id, a, b) VALUES(100, 3, 4) RETURNING a, typeof(a), b',
        'INSERT INTO t(id, a, b) SELECT id + 200, a, b FROM t WHERE id < 4 RETURNING quote(a)',
        'REPLACE INTO t(id, a, b) VALUES(100, 5, 6) RETURNING a, b',
        'DELETE FROM t WHERE a = 7 RETURNING a, b',
        'SELECT id, quote(a), quote(b) FROM t WHERE id >= 100 OR id < 4 ORDER BY id, a',
        'PRAGMA integrity_check',
    ] as $q) {
        $show($d, $q);
    }
    $d->close();
    $h = fopen($file, 'r');
    echo '  bytes of the file: ', array_sum(array_map(fn($p) => strlen(rtrim($p, "\0")) > 0, str_split(stream_get_contents($h), 4096))), " pages\n";
}

echo "keys, checks, triggers\n";
$d = $open(':memory:');
$d->exec('CREATE TABLE u(a REAL UNIQUE, b REAL CHECK(typeof(b) = \'real\'), c REAL DEFAULT 5, d REAL DEFAULT 5.5);
    CREATE TABLE log(what, old, new, kinds);
    CREATE TRIGGER ins AFTER INSERT ON u BEGIN INSERT INTO log VALUES(\'i\', NULL, quote(new.a), typeof(new.a) || typeof(new.c)); END;
    CREATE TRIGGER upd BEFORE UPDATE ON u BEGIN INSERT INTO log VALUES(\'u\', quote(old.a), quote(new.a), typeof(old.a) || typeof(new.a)); END;
    CREATE TRIGGER del AFTER DELETE ON u BEGIN INSERT INTO log VALUES(\'d\', quote(old.a), NULL, typeof(old.a)); END;
    CREATE TABLE p(k REAL PRIMARY KEY); CREATE TABLE c(k REAL REFERENCES p(k) ON UPDATE CASCADE); PRAGMA foreign_keys = ON');
foreach ([
    'INSERT INTO u(a, b) VALUES(5, 1)', 'INSERT INTO u(a, b) VALUES(5.0, 1)', "INSERT INTO u(a, b) VALUES('5', 1)",
    "INSERT INTO u(a, b) VALUES(6, 'x')", 'INSERT INTO u(a, b) VALUES(6, 2) ON CONFLICT(a) DO UPDATE SET b = 3',
    'INSERT INTO u(a, b) VALUES(6.0, 2) ON CONFLICT(a) DO UPDATE SET b = excluded.b + 3, a = 8 RETURNING a, b, c, d',
    'UPDATE u SET a = 9 WHERE a = 5', 'DELETE FROM u WHERE a = 9', 'SELECT * FROM u', 'SELECT * FROM log',
    'INSERT INTO p VALUES(1), (2.5)', 'INSERT INTO c VALUES(1.0), (2.5)', 'INSERT INTO c VALUES(3)', 'UPDATE p SET k = 4 WHERE k = 1',
    'SELECT k, typeof(k) FROM c', 'ALTER TABLE u ADD COLUMN e REAL DEFAULT 3', 'SELECT e, typeof(e) FROM u', 'ALTER TABLE u DROP COLUMN d',
    'SELECT * FROM u', 'CREATE TABLE copy AS SELECT a, b, c AS \'c\' FROM u', 'SELECT *, typeof(a) FROM copy', 'PRAGMA integrity_check',
] as $q) {
    $show($d, $q);
}
