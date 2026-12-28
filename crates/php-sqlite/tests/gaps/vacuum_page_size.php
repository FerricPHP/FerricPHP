<?php // PRAGMA page_size and VACUUM: the file gets pages of the new size, but not in WAL mode; all rows stay.
require __DIR__ . '/ask.php';
$rows = 'select count(*), sum(length(b)), min(a), max(a) from t';
foreach (['delete', 'persist', 'wal'] as $mode) {
    foreach ([[4096, 512], [4096, 65536], [1024, 8192], [8192, 8192], [1024, 1000]] as [$from, $to]) {
        $f = "$argv[1]/$mode-$from-$to.db";
        $d = new PDO("sqlite:$f");
        $d->exec("pragma page_size = $from");
        ask($d, "pragma journal_mode = $mode");
        $d->exec('create table t(a, b); create index i on t(b); create view v as select a from t; pragma user_version = 7');
        $s = $d->prepare('insert into t values(?, ?)');
        $d->beginTransaction();
        for ($i = 0; $i < 400; $i++) $s->execute([$i, str_repeat(chr(65 + $i % 50), $i * 17 % 3000)]);
        $d->commit();
        $d->exec('delete from t where a % 4 = 1');
        ask($d, "pragma page_size = $to", 'pragma page_size', 'vacuum', 'pragma page_size', $rows);
        $d->exec("insert into t values(1000, 'after')");
        $e = new PDO("sqlite:$f");
        ask($e, 'select count(*) from v');
        $s = $d = $e = null;
        $d = new PDO("sqlite:$f");
        ask($d, 'pragma page_size', 'pragma integrity_check', $rows, 'pragma user_version', 'pragma journal_mode');
        $d->exec('insert into t select a + 2000, b from t');
        ask($d, 'pragma integrity_check', $rows);
        $d = null;
        echo implode(' ', array_map('basename', glob("$f*"))), ' ', filesize($f) % 512, "\n";
        $h = file_get_contents($f, false, null, 0, 100);
        echo bin2hex(substr($h, 16, 8)), ' ', unpack('N', $h, 28)[1] * (unpack('n', $h, 16)[1] === 1 ? 65536 : unpack('n', $h, 16)[1]) === filesize($f) ? 'size right' : 'size wrong', "\n";
    }
}
