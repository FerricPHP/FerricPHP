<?php // Files that the engine before Turso 0.9.0-pre.13 wrote (engine_before/make.php) are read, changed and checked.
require __DIR__ . '/ask.php';
$dir = $argv[1];
foreach (glob(__DIR__ . '/engine_before/*.db*') as $f) copy($f, "$dir/" . basename($f));
$d = new PDO("sqlite:$dir/tables.db");
$look = fn() => ask($d, 'PRAGMA integrity_check', 'SELECT type, name, sql FROM sqlite_master ORDER BY name',
    'SELECT count(*), sum(n), sum(r), count(x), sum(length(s)), sum(length(b)) FROM t',
    'SELECT i, n, r, typeof(r), quote(s), quote(x) FROM t WHERE i IN (1, 2, 3, 4, 40, 200)',
    'SELECT i FROM t INDEXED BY t_r WHERE r = 7', 'SELECT i FROM t INDEXED BY t_r WHERE r BETWEEN 11 AND 13.5',
    "SELECT i, n FROM t INDEXED BY t_s WHERE s = 'NAME 31' COLLATE NOCASE", 'SELECT i FROM t WHERE n = 93',
    "SELECT b, c FROM w WHERE a = 'k3'", "SELECT a, b FROM w INDEXED BY w_c WHERE c = 'Name 55'",
    'SELECT a, twice FROM g', 'SELECT * FROM auto', 'SELECT * FROM sqlite_sequence', 'SELECT count(*), max(n) FROM v',
    'SELECT hex(s), hex(x), length(s) FROM t WHERE i = 200');
$look();
ask($d, "INSERT INTO t(n, r, s) VALUES(1000, 7, 'name 31'), (1001, 12, 'new')", 'INSERT INTO t(n) VALUES(93)',
    'UPDATE t SET r = r + 1 WHERE i < 10', 'DELETE FROM t WHERE i BETWEEN 50 AND 70', "REPLACE INTO w VALUES('k3', 13, 'changed')",
    "INSERT INTO w VALUES('k3', 23.0, 'twice')", "INSERT INTO auto(a) VALUES('four')", 'REINDEX', 'PRAGMA integrity_check');
$look();
ask($d, 'VACUUM', 'PRAGMA integrity_check', 'SELECT count(*), sum(n), sum(r) FROM t');
$d = new PDO("sqlite:$dir/modules.db");
ask($d, "SELECT rowid, a FROM f5 WHERE f5 MATCH 'two' ORDER BY rowid", "SELECT docid, a FROM f4 WHERE f4 MATCH 'two' ORDER BY docid",
    'SELECT id FROM r WHERE x0 <= 5 AND x1 >= 4 ORDER BY id', "INSERT INTO f5 VALUES('two six', 'x')", "INSERT INTO f4 VALUES('two six')",
    'INSERT INTO r VALUES(4, 1, 2)', 'DELETE FROM r WHERE id = 1', "SELECT rowid FROM f5 WHERE f5 MATCH 'two' ORDER BY rowid",
    "SELECT docid FROM f4 WHERE f4 MATCH 'two' ORDER BY docid", 'SELECT id FROM r ORDER BY id');
$d = new PDO("sqlite:$dir/wal.db");
ask($d, 'PRAGMA journal_mode', 'SELECT count(*), sum(r), max(a) FROM t', "SELECT r FROM t WHERE a = 'row 17'", "INSERT INTO t VALUES('after', 41)",
    'SELECT count(*), sum(r) FROM t', 'PRAGMA integrity_check');
