<?php // PRAGMA journal_mode = wal writes the first page of a new database: other processes find it in WAL mode, and may be the first to write.
require __DIR__ . '/ask.php';
$n = 0;
$new = function (...$sql) use (&$n, &$f, $argv) { $f = "$argv[1]/" . $n++ . '.db'; echo "a new file\n"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); ask($d, ...$sql); return $d; };
// The header without the version of SQLite.
$file = function () use (&$f) { clearstatcache(); echo '  ', filesize($f), ' bytes, ', bin2hex(substr(file_get_contents($f, false, null, 0, 108), 16, 80)), ', log ', @filesize("$f-wal") ?: 'none', "\n"; };
$d = $new('pragma journal_mode = wal'); $file();
process($f, 'pragma journal_mode', 'create table b(a)', 'insert into b values(1)');
ask($d, 'select * from b', 'create table t(a)', 'insert into t values(2)', 'pragma journal_mode');
process($f, 'select * from t', 'pragma integrity_check');
$d = $new('pragma page_size = 1024', 'pragma journal_mode = wal', 'pragma page_size'); $file();
ask($d, 'create table t(a)', 'insert into t values(1)', 'pragma wal_checkpoint');
$d = $new('pragma journal_mode = wal', 'pragma journal_mode = delete'); $file();
$d = $new('pragma journal_mode = truncate'); $file();
$d = $new('begin', 'pragma journal_mode = wal', 'commit'); $file();
$r = new PDO("sqlite:$f"); ask($r, 'begin', 'select count(*) from sqlite_master');
ask($d, 'pragma journal_mode = wal', 'pragma journal_mode'); $file();
ask($r, 'commit');
ask($d, 'pragma journal_mode = wal', 'create table t(a)', 'insert into t values(1)'); $file();
$d = $new(); $d->exec("attach '$f.b' as [an other]"); ask($d, 'pragma journal_mode = wal'); $file(); $f .= '.b'; $file();
ask($d, 'create table [an other].t(a)', 'insert into t values(3)', 'pragma [an other].wal_checkpoint(nonsense)');
process($f, 'select * from t');
