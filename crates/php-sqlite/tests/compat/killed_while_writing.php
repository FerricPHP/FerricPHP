<?php // A process killed while it writes loses the open transaction and nothing else.
$f = "$argv[1]/a.db";
$child = <<<'P'
    $d = new PDO("sqlite:$argv[1]");
    $d->exec("PRAGMA cache_size=10; CREATE TABLE IF NOT EXISTS t(a, b)");
    $d->exec("INSERT INTO t VALUES('kept', zeroblob(5000)), ('kept', zeroblob(5000))");
    if ($argv[2] === 'open') {
        $d->beginTransaction();
        $d->exec("UPDATE t SET a = 'lost'");
        for ($i = 0; $i < 200; $i++) $d->exec("INSERT INTO t VALUES('lost', zeroblob(5000))");
    }
    echo "ready\n";
    sleep(60);
    P;
foreach (['open', 'committed', 'open'] as $how) {
    $p = proc_open([PHP_BINARY, '-r', $child, '--', $f, $how], [1 => ['pipe', 'w']], $pipes);
    echo $how, ': ', fgets($pipes[1]);
    proc_terminate($p, 9);
    fclose($pipes[1]);
    proc_close($p);
    $d = new PDO("sqlite:$f");
    echo json_encode($d->query('SELECT a, count(*) FROM t GROUP BY a')->fetchAll(PDO::FETCH_NUM)), ' ',
        $d->query('PRAGMA integrity_check')->fetchColumn(), "\n";
    $d = null;
}
