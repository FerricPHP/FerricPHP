<?php
// A long transaction needs no directory for temporary files.
require __DIR__ . '/ask.php';
chdir($argv[1]);
putenv('TMPDIR=' . $argv[1] . '/missing');
$steps = ['create table t(v)', 'begin', ...array_fill(0, 12, 'insert into t values(zeroblob(1000000))'), 'commit', 'select count(*), sum(length(v)) from t', 'pragma integrity_check'];
foreach (['delete', 'wal'] as $mode) {
    process("$argv[1]/$mode.db", "pragma journal_mode = $mode", ...$steps);
}
echo implode(' ', glob('*')), "\n";
