<?php // Another process that has the file open sees by the change counter that it has to read it again.
$f = "$argv[1]/a.db";
$counter = fn() => unpack('N', file_get_contents($f), 24)[1];
$d = new PDO("sqlite:$f"); $d->exec('create table t(a)'); $d = null;
$old = $counter();
$d = new PDO("sqlite:$f"); $d->query('select * from t')->fetchAll(); $d = null;
echo 'after reading: ', $counter() === $old ? 'same' : 'changed', "\n";
$d = new PDO("sqlite:$f"); $d->exec('insert into t values(1)'); $d = null;
echo 'after writing: ', $counter() > $old ? 'higher' : 'not higher', "\n";
$d = new PDO("sqlite:$f"); $old = $counter();
for ($i = 0; $i < 3; $i++) { $d->exec("insert into t values($i)"); echo 'after a commit in the open file: ', $counter() > $old ? 'higher' : 'not higher', "\n"; $old = $counter(); }
$d->query('select * from t')->fetchAll(); echo 'after reading in the open file: ', $counter() === $old ? 'same' : 'changed', "\n";
