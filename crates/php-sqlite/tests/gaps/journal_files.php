<?php // The files beside a database in each journal mode.
require __DIR__ . '/ask.php';
foreach (['delete', 'truncate', 'persist', 'memory', 'off', 'wal'] as $mode) {
    $f = "$argv[1]/$mode.db";
    $files = function () use ($f) { foreach (glob("$f*") as $g) echo '  ', basename($g); echo "\n"; };
    $d = new PDO("sqlite:$f");
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table t(a)');
    $d->exec('begin');
    $d->exec('insert into t values(1)');
    echo $mode, "\n"; $files();
    $d->exec('commit'); $files();
    $d = null; $files();
}
