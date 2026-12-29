<?php // PRAGMA data_version, the number itself: opening the log of a database in WAL mode counts.
require __DIR__ . '/ask.php';
chdir($argv[1]);
$f = "$argv[1]/b.db";
$a = new PDO("sqlite:$f");
$b = new PDO("sqlite:$f");
ask($a, 'pragma data_version', 'pragma journal_mode = wal', 'create table t(a)', 'pragma data_version');
ask($b, 'pragma data_version', 'insert into t values(1)', 'pragma data_version');
ask($a, 'pragma data_version', "attach 'b.db' as x", 'pragma x.data_version');
