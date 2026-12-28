<?php // A file that can't grow: the codes, the messages, and that everything goes on afterwards.
$file = $argv[1] . '/io_errors.sqlite';
pcntl_signal(SIGXFSZ, SIG_IGN);
$fill = 'INSERT INTO t(b) WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40) SELECT zeroblob(900) FROM n';
foreach (['delete', 'wal'] as $mode) {
    foreach (['', '-wal', '-journal', '-shm'] as $e) @unlink($file . $e);
    $d = new SQLite3($file);
    $d->exec("PRAGMA journal_mode = $mode");
    $d->exec('CREATE TABLE t(a INTEGER PRIMARY KEY, b)');
    $d->exec($fill);
    $hard = posix_getrlimit(POSIX_RLIMIT_FSIZE)[1];
    posix_setrlimit(POSIX_RLIMIT_FSIZE, 400_000, $hard === 'unlimited' ? POSIX_RLIMIT_INFINITY : $hard);
    $full = 1;
    while (@$d->exec($fill)) $full++;
    echo "$mode: ", $d->lastErrorCode(), ' ', $d->lastExtendedErrorCode(), ' ', $d->lastErrorMsg(), "\n";
    echo json_encode($d->querySingle('SELECT count(*) FROM t') === 40 * $full), ' ', $d->querySingle('PRAGMA integrity_check'), "\n";
    $d->exec('BEGIN');
    $d->exec("UPDATE t SET b = 'x' WHERE a = 1");
    $d->exec('ROLLBACK');
    echo $d->querySingle('SELECT typeof(b) FROM t WHERE a = 1'), "\n";
    $p = new PDO("sqlite:$file");
    try {
        for ($i = 0; $i < 9; $i++) $p->exec($fill);
    } catch (PDOException $e) {
        echo $e->getMessage(), ' ', json_encode($e->errorInfo), "\n";
    }
    $p = null;
    posix_setrlimit(POSIX_RLIMIT_FSIZE, $hard === 'unlimited' ? POSIX_RLIMIT_INFINITY : $hard, $hard === 'unlimited' ? POSIX_RLIMIT_INFINITY : $hard);
    echo json_encode($d->exec($fill)), ' ', $d->querySingle('PRAGMA integrity_check'), "\n";
    $d->close();
}
