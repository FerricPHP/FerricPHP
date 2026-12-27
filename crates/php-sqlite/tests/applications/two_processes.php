<?php // Other processes read and write a file that is open here.
$f = $argv[1] . '/p.db';
if (isset($argv[2])) { $d = new PDO("sqlite:$f"); $d->setAttribute(PDO::ATTR_TIMEOUT, 30); for ($i = 0; $i < 20; $i++) $d->exec("insert into t values($argv[2])"); echo $d->query("select count(*) from t where a = $argv[2]")->fetchColumn(); exit; }
$d = new PDO("sqlite:$f"); $d->exec('create table t(a)'); $d->exec('insert into t values(0)');
$run = []; for ($k = 1; $k <= 4; $k++) $run[] = popen(escapeshellarg(PHP_BINARY) . ' ' . escapeshellarg(__FILE__) . ' ' . escapeshellarg($argv[1]) . " $k 2>&1", 'r');
foreach ($run as $r) { echo stream_get_contents($r), "\n"; pclose($r); }
echo $d->query('select count(*) from t')->fetchColumn(), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
