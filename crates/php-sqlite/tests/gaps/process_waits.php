<?php // A process waits for another one's transaction as long as its timeout says.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); $d->exec("create table t(a); insert into t values(1)");
$p = start_process($f, 0, 'begin immediate', 'insert into t values(2)', "ready $argv[1]/ready", 'wait 500', 'commit');
for ($i = 0; $i < 200 && !file_exists("$argv[1]/ready"); $i++) usleep(20000);
ask($d, 'insert into t values(3)');
$d->setAttribute(PDO::ATTR_TIMEOUT, 20);
ask($d, 'insert into t values(4)', 'select a from t order by a');
echo stream_get_contents($p);
