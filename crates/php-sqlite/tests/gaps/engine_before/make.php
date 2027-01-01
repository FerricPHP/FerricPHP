<?php
// Wrote the files of this folder, on 1 January 2027, with the engine on Turso 0.9.0-pre.10
// (6a8126518). A newer engine can't write them the same way: don't run it again.
//   php make.php FOLDER
$dir = $argv[1];
$d = new SQLite3("$dir/tables.db");
$d->exec('PRAGMA page_size = 1024');
foreach ([
    'CREATE TABLE t(i INTEGER PRIMARY KEY, n INT, r REAL, s TEXT, b BLOB, x)',
    'CREATE INDEX t_r ON t(r)', 'CREATE INDEX t_s ON t(s COLLATE NOCASE, n DESC)', 'CREATE UNIQUE INDEX t_n ON t(n) WHERE n > 0',
    'CREATE TABLE w(a TEXT, b REAL, c, PRIMARY KEY(a, b DESC)) WITHOUT ROWID', 'CREATE INDEX w_c ON w(c)',
    'CREATE TABLE g(a, twice AS (a * 2), UNIQUE(a))', 'CREATE TABLE auto(i INTEGER PRIMARY KEY AUTOINCREMENT, a)',
    'CREATE VIEW v AS SELECT s, n FROM t WHERE n > 5', 'CREATE TRIGGER tr AFTER INSERT ON auto BEGIN INSERT INTO g VALUES(new.i * 10); END',
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 120) INSERT INTO t SELECT x, x * 3, CASE x % 3 WHEN 0 THEN x + 0.5 ELSE x END, CASE WHEN x % 2 THEN 'Name ' ELSE 'name ' END || x, CASE WHEN x % 40 THEN x'00ff' ELSE zeroblob(3000) END, CASE x % 4 WHEN 0 THEN NULL WHEN 1 THEN x * 1000000000000 WHEN 2 THEN 1e300 ELSE 'x' END FROM c",
    "INSERT INTO t VALUES(200, NULL, 9007199254740992.0, CAST(x'e4f6fc' AS TEXT), NULL, CAST(x'61ff62' AS TEXT))",
    "INSERT INTO w SELECT 'k' || (i % 10), r, s FROM t WHERE i < 100",
    "INSERT INTO auto(a) VALUES('one'), ('two'), ('three')", 'DELETE FROM auto WHERE i = 3', 'DELETE FROM t WHERE i BETWEEN 20 AND 29',
] as $q) $d->exec($q) || exit($d->lastErrorMsg());
$d->close();
$d = new SQLite3("$dir/modules.db");
$d->exec("CREATE VIRTUAL TABLE f5 USING fts5(a, b); INSERT INTO f5 VALUES('one two', 'three'), ('two four', 'five')");
$d->exec("CREATE VIRTUAL TABLE f4 USING fts4(a); INSERT INTO f4 VALUES('one two'), ('two four')");
$d->exec('CREATE VIRTUAL TABLE r USING rtree(id, x0, x1); INSERT INTO r VALUES(1, 0, 5), (2, 4, 9), (3, 20, 30)');
$d->close();
// One in WAL mode whose process is killed: the log has transactions that the file hasn't.
$child = pcntl_fork();
if ($child === 0) {
    $d = new SQLite3("$dir/wal.db");
    $d->exec('PRAGMA page_size = 1024; PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0; CREATE TABLE t(a PRIMARY KEY, r REAL)');
    for ($i = 1; $i <= 40; $i++) $d->exec("INSERT INTO t VALUES('row $i', $i)");
    $d->exec("BEGIN; INSERT INTO t VALUES('lost', 0)");
    posix_kill(getmypid(), SIGKILL);
}
pcntl_waitpid($child, $status);
@unlink("$dir/wal.db-shm");
echo implode(' ', array_map(fn($f) => basename($f) . ':' . filesize($f), glob("$dir/*.db*"))), "\n";
