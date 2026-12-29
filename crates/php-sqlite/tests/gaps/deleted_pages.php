<?php // What is deleted, by secure_delete: how much of it is still in the file, in pages in use and in free ones.
require __DIR__ . '/ask.php';
foreach ([[1024, 'delete'], [4096, 'wal'], [65536, 'delete']] as [$size, $mode]) foreach ([0, 1, 'fast', null] as $level) {
    $f = "$argv[1]/$size-$mode-$level.db";
    $d = new PDO("sqlite:$f");
    $d->exec("pragma page_size = $size");
    ask($d, "pragma journal_mode = $mode");
    if ($level !== null) $d->exec("pragma secure_delete = $level");
    ask($d, 'pragma secure_delete');
    $d->exec('create table t(a integer primary key, b); create table u(a, b); create index i on u(b)');
    $d->beginTransaction();
    $s = $d->prepare('insert into t values(?, ?)');
    for ($i = 0; $i < 900; $i++) $s->execute([$i, str_repeat("gone$i,", 40)]);
    for ($i = 0; $i < 30; $i++) $s->execute([1000 + $i, str_repeat("long$i,", 12000)]);
    $d->exec("insert into u select a, 'word' || b from t where a < 500");
    $d->commit();
    $left = function (string $when) use ($f, $d, $size) {
        $d->query('pragma wal_checkpoint(truncate)')->fetchAll();
        $c = file_get_contents($f);
        $words = [];
        foreach (['gone', 'long', 'word'] as $w) $words[] = "$w " . (str_contains($c, $w) ? 'there' : 'not there');
        echo "$when: ", implode(', ', $words), ', ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
    };
    $d->exec('delete from t where a >= 1000'); $left('long rows');
    $d->exec('delete from t where a % 3 <> 1'); $left('two of three');
    $d->exec('drop table u'); $left('table dropped');
    $d->exec('delete from t'); $left('all rows');
    $d->exec("begin; insert into t values(1, 'x'); create table w(a); insert into w select 'w' || a from t; drop table w; commit"); $left('made and dropped');
    $d->exec("insert into t select value, zeroblob(3000) from json_each('[2,3,4,5,6,7]')"); $left('zeros');
    $d->exec('delete from t'); $left('all again');
    $s = null; $left = null; $d = null;
}
