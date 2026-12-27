<?php // C's SQLite was killed while it wrote to the file: what it had changed is undone from its journal first.
require __DIR__ . '/sound.php';
$files = require __DIR__ . '/files.php';
$f = "$argv[1]/a.db";
$put = function () use ($f, $files) {
    foreach (['' => 'killed', '-journal' => 'killed_journal'] as $end => $n) file_put_contents($f . $end, gzuncompress(base64_decode($files[$n])));
};
$put();
$d = new PDO("sqlite:$f");
echo implode(' ', $d->query("select count(*), sum(a like 'old%') from t")->fetch(PDO::FETCH_NUM)), "\n";
$d = null;
echo sound($f), ' ', implode(' ', array_map('basename', glob("$f*"))), "\n";
$put();
$d = new PDO("sqlite:$f");
for ($i = 0; $i < 50; $i++) $d->exec("insert into t(a) values('more')");
$d = null;
$d = new PDO("sqlite:$f");
echo implode(' ', $d->query("select count(*), sum(a like 'old%'), sum(a = 'more') from t")->fetch(PDO::FETCH_NUM)), "\n";
$d = null;
echo sound($f), ' ', implode(' ', array_map('basename', glob("$f*"))), "\n";
