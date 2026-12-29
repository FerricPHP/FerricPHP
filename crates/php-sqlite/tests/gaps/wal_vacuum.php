<?php // In WAL mode VACUUM doesn't wait for a reader of the same process.
require __DIR__ . '/ask.php';
$open = fn() => new PDO("sqlite:$argv[1]/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
$a = $open(); $b = $open();
ask($a, 'pragma journal_mode = wal', 'create table t(a)', 'insert into t values(1), (2)', 'begin', 'select count(*) from t');
ask($b, 'delete from t where a = 1', 'vacuum');
ask($a, 'select count(*) from t', 'commit', 'select count(*) from t', 'pragma integrity_check');
