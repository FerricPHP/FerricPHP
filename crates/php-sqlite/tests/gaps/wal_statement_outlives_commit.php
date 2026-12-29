<?php // In WAL mode a SELECT goes on while its connection commits, and doesn't keep others from writing.
require __DIR__ . '/ask.php';
$open = fn() => new PDO("sqlite:$argv[1]/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
$a = $open(); $b = $open();
ask($a, 'pragma journal_mode = wal', 'create table t(a)', 'insert into t values(1), (2), (3)');
$s = $a->query('select a from t');
echo $s->fetchColumn(), "\n";
ask($a, 'insert into t values(4)');
ask($b, 'insert into t values(5)');
while (($v = $s->fetchColumn()) !== false) echo $v, "\n";
$s = null;
ask($b, 'insert into t values(6)', 'select a from t');
