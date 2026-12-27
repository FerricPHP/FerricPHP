<?php // What pragmas answer after they were set, and the names of their columns.
$d = new PDO('sqlite::memory:', null, null, [PDO::ATTR_TIMEOUT => 3]);
$q = fn($sql) => print($sql . ': ' . json_encode($d->query($sql)->fetchAll(PDO::FETCH_ASSOC)) . "\n");
$q('PRAGMA synchronous');
foreach (['off', 'NORMAL', 'full', 'EXTRA', '3', '1', '2', '7', 'bogus', "'extra'"] as $v) {
    $d->exec("PRAGMA synchronous = $v");
    echo "$v ";
    $q('PRAGMA synchronous');
}
$d->exec('PRAGMA main.synchronous(0); create table t(a)');
$q('PRAGMA main.synchronous');
$q('PRAGMA busy_timeout');
$q('PRAGMA busy_timeout = 1234');
$q('select a as busy_timeout from t union select 1');
