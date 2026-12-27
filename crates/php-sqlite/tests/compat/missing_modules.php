<?php // Files with a full-text or R*Tree table: their other tables can be read and written.
require __DIR__ . '/sound.php';
$files = require __DIR__ . '/files.php';
foreach (['fts3', 'fts4', 'fts5', 'rtree'] as $kind) {
    $f = "$argv[1]/$kind.db";
    file_put_contents($f, gzuncompress(base64_decode($files[$kind])));
    $d = new PDO("sqlite:$f");
    echo "$kind: ", $d->query('select a from t where id = 3')->fetchColumn(), "\n";
    $d->exec("insert into t(a) values('new')");
    $d->exec('create table u(b)');
    echo implode(' ', $d->query('select name from sqlite_master order by name')->fetchAll(PDO::FETCH_COLUMN)), "\n";
    $d = null;
    $d = new PDO("sqlite:$f");
    echo $d->query('select count(*) from t')->fetchColumn(), ' ', sound($f), ' ', bin2hex(substr(file_get_contents($f), 18, 2)), "\n";
}
