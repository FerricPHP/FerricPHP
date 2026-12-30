<?php // Bytes that are no UTF-8, which only another process wrote: read from its -wal and from the database.
require __DIR__ . '/ask.php';
$file = "$argv[1]/a.db";
$d = new PDO("sqlite:$file");
ask($d, 'pragma journal_mode = wal', 'create table t(a integer primary key, b)', "insert into t(b) values('plain')");
// It is still there when they are read: nobody has moved them to the database.
$p = start_process($file, 0, "insert into t(b) values(cast(x'5ae97269' as text)), (cast(x'ff' as text)), ('Zürich')", "update t set b = cast(x'e974e9' as text) where a = 1", "ready $argv[1]/ready", 'wait 500');
while (!file_exists("$argv[1]/ready")) usleep(1000);
ask($d, 'select a, b from t', "select a from t where b > 'plain'", 'select max(b), min(b) from t', 'select hex(b), length(b) from t');
stream_get_contents($p);
ask($d, 'select a, b from t', 'pragma wal_checkpoint(truncate)', 'select a, b from t');
process($file, 'select a, b from t', "update t set b = b || cast(x'e8' as text) where a = 2");
ask($d, 'select a, b from t where a = 2');
