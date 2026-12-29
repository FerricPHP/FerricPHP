<?php // In WAL mode a reader doesn't keep a writer of the same process out, and goes on with what it saw.
require __DIR__ . '/ask.php';
$open = fn() => new PDO("sqlite:$argv[1]/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
$a = $open(); $b = $open();
ask($a, 'pragma journal_mode = wal', 'create table t(a, b)', 'with recursive c(n) as (select 1 union all select n + 1 from c where n < 3000) insert into t select n, zeroblob(100) from c');
$s = $a->query('select a from t');
$sum = 0;
for ($i = 0; $i < 10; $i++) $sum += $s->fetchColumn();
ask($b, 'update t set a = a + 10000', 'delete from t where rowid > 1000', "insert into t values(1, 'x')", 'create table u(a)', 'select count(*), sum(a) from t');
while (($n = $s->fetchColumn()) !== false) { $sum += $n; $i++; }
var_dump($i, $sum);
$s = null;
ask($a, 'select count(*), sum(a) from t', 'select * from u', 'begin', 'select count(*) from t');
ask($b, 'insert into t values(2, 2)', 'insert into u values(1)', 'begin exclusive', 'insert into u values(2)');
ask($a, 'select count(*) from t', 'select * from u', 'insert into u values(3)');
ask($b, 'commit');
ask($a, 'select count(*) from t', 'commit', 'select count(*) from t', 'select * from u', 'pragma integrity_check');
ask($b, 'vacuum', 'pragma integrity_check', 'pragma journal_mode = delete');
$s = $a->query('select a from t'); $s->fetch();
ask($b, 'pragma journal_mode = wal');
$s = null;
ask($b, 'pragma journal_mode = wal', 'select count(*) from t');
