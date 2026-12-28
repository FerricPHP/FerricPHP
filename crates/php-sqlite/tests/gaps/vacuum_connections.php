<?php // VACUUM with one connection and beside another: what each of them and the file have afterwards.
// scripts/test-wasm.mjs runs it, too: in WebAssembly the engine has no VACUUM of its own.
$dir = $argv[1] ?? sys_get_temp_dir();
$f = "$dir/vacuum.db";
$open = function (string $f) {
    $db = new SQLite3($f);
    $db->enableExceptions(true);
    return $db;
};
$rows = fn($db) => $db->querySingle('PRAGMA journal_mode') . ' ' . $db->querySingle("SELECT count(*) || ' ' || sum(length(x)) || ' ' || max(id) FROM t")
    . ' ' . substr($db->querySingle('PRAGMA integrity_check'), 0, 60);
$copy = function () use ($f, $open, $rows) {
    copy($f, "$f.copy");
    if (is_file("$f-wal")) copy("$f-wal", "$f.copy-wal");
    $db = $open("$f.copy");
    $has = $rows($db);
    $db->close();
    array_map('unlink', glob("$f.copy*"));
    return $has;
};
foreach (['delete', 'wal'] as $mode) foreach ([4096, 1024] as $size) foreach ([1, 2] as $connections) {
    echo "== $mode, pages of $size, $connections\n";
    $a = $open($f);
    $a->querySingle("PRAGMA journal_mode = $mode");
    $a->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, x); CREATE INDEX i ON t(x); BEGIN');
    for ($i = 0; $i < 60; $i++) $a->exec("INSERT INTO t(x) VALUES('$i' || hex(zeroblob(450)))");
    $a->exec('COMMIT; DELETE FROM t WHERE id > 20');
    $full = filesize($f);
    if ($connections == 2) {
        $b = $open($f);
        echo '  other: ', $rows($b), "\n";
    }
    $a->exec("PRAGMA page_size = $size");
    $count = $a->prepare('SELECT count(*) FROM t');
    $read = $count->execute();
    $read->fetchArray();
    $read->finalize();
    $a->exec('VACUUM; INSERT INTO t(x) VALUES(1)');
    echo '  ', $rows($a), ', free ', $a->querySingle('PRAGMA freelist_count'), ', the file: ', $copy(), "\n";
    if ($connections == 2) {
        $b->exec("INSERT INTO t(x) VALUES('b')");
        echo '  other: ', $rows($b), "\n";
        $b->close();
    }
    echo '  ', $count->execute()->fetchArray(SQLITE3_NUM)[0], "\n";
    $count->close();
    $a->close();
    $a = $open($f);
    echo '  again: ', $a->querySingle('PRAGMA page_size'), ' ', $rows($a), ', ', filesize($f) < $full ? 'smaller' : 'as large', "\n";
    $a->prepare('VACUUM')->execute();
    $read = $a->query('SELECT id FROM t');
    $read->fetchArray();
    try {
        $a->exec('VACUUM');
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
    $read->finalize();
    $a->close();
    array_map('unlink', glob("$f*"));
}
echo "== auto_vacuum\n";
foreach (['FULL', 'INCREMENTAL'] as $mode) {
    $a = $open($f);
    $a->exec("PRAGMA auto_vacuum = $mode; CREATE TABLE t(id INTEGER PRIMARY KEY, x)");
    for ($i = 0; $i < 20; $i++) $a->exec('INSERT INTO t(x) VALUES(zeroblob(3000))');
    $a->exec('DELETE FROM t WHERE id > 5');
    if ($mode === 'INCREMENTAL') $a->exec('PRAGMA incremental_vacuum');
    echo '  ', $a->querySingle('PRAGMA auto_vacuum'), ' ', $a->querySingle('PRAGMA freelist_count'), ' ', $rows($a), "\n";
    $a->exec('VACUUM');
    echo '  ', $rows($a), "\n";
    $a->close();
    array_map('unlink', glob("$f*"));
}
echo "== without a file, and without a table\n";
foreach (['', ':memory:', $f] as $name) {
    $a = $open($name);
    $a->exec('VACUUM');
    $a->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, x); INSERT INTO t(x) VALUES(1), (2); DELETE FROM t WHERE x = 1');
    $a->exec('VACUUM');
    echo '  ', $rows($a), "\n";
    $a->close();
}
unlink($f);
