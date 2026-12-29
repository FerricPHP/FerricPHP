<?php // VACUUM with and without another page size, with one connection and beside another: what each of them and the file have
// afterwards. scripts/test-wasm.mjs runs it in WebAssembly, where the connections share an engine that has no VACUUM in place.
$dir = $argv[1] ?? sys_get_temp_dir();
function all($db) { $db->querySingle('SELECT count(*) FROM sqlite_schema'); return [$db->querySingle('PRAGMA page_size'), $db->querySingle('PRAGMA journal_mode'), $db->querySingle('SELECT count(*) || " " || sum(length(x)) FROM t'), substr($db->querySingle('PRAGMA integrity_check'), 0, 60)]; }
function on_disk($f) { copy($f, "$f.copy"); if (is_file("$f-wal")) copy("$f-wal", "$f.copy-wal"); $c = new SQLite3("$f.copy"); $c->enableExceptions(true); $r = all($c); $c->close(); foreach (['', '-wal', '-shm', '-journal'] as $s) @unlink("$f.copy$s"); return $r; }
foreach (['delete', 'wal'] as $mode) foreach ([0, 1024, 8192] as $size) foreach ([3, 100] as $n) foreach ([1, 2] as $conns) {
    $f = "$dir/vacuum.db"; foreach (['', '-wal', '-shm', '-journal'] as $s) @unlink($f . $s);
    echo "$mode, page size $size, $n rows, $conns connections\n";
    try {
        $a = new SQLite3($f); $a->enableExceptions(true); $a->querySingle("PRAGMA journal_mode=$mode"); $a->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, x); CREATE INDEX i ON t(x)');
        for ($i = 0; $i < 2 * $n; $i++) $a->exec("INSERT INTO t(x) VALUES('$i' || hex(zeroblob(450)))"); $a->exec("DELETE FROM t WHERE id > $n");
        $s = $a->prepare('SELECT count(*) FROM t'); $s->execute()->fetchArray();
        if ($conns == 2) { $b = new SQLite3($f); $b->enableExceptions(true); $t = $b->prepare('SELECT max(id) FROM t'); echo json_encode($t->execute()->fetchArray(SQLITE3_NUM)), "\n"; $t->reset(); }
        if ($size) $a->exec("PRAGMA page_size=$size");
        $a->exec('VACUUM'); echo json_encode(all($a)), json_encode(on_disk($f)), ' ', $a->querySingle('PRAGMA freelist_count'), "\n";
        if ($conns == 2) { echo json_encode(all($b)), json_encode($t->execute()->fetchArray(SQLITE3_NUM)); $t->reset(); $b->exec("INSERT INTO t(x) VALUES('b')"); echo json_encode(all($a)), "\n"; }
        $a->exec("INSERT INTO t(x) VALUES('a')"); echo json_encode($s->execute()->fetchArray(SQLITE3_NUM)), json_encode(all($a)), json_encode(on_disk($f)), "\n"; $s->close();
        if ($conns == 2) { echo json_encode(all($b)), "\n"; $t->close(); $b->close(); } $a->close();
        $a = new SQLite3($f); $a->enableExceptions(true); echo json_encode(all($a)), "\n"; $a->close();
    } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
$f = "$dir/vacuum.db"; @unlink($f); $a = new PDO("sqlite:$f"); $a->exec('PRAGMA auto_vacuum=FULL'); $a->exec('CREATE TABLE t(x)'); for ($i = 0; $i < 50; $i++) $a->exec('INSERT INTO t VALUES(zeroblob(3000))'); $a->exec('DELETE FROM t WHERE rowid > 5'); echo $a->query('PRAGMA auto_vacuum')->fetchColumn(), ' ', $a->query('PRAGMA freelist_count')->fetchColumn(), "\n"; $a->query('VACUUM'); echo $a->query('PRAGMA integrity_check')->fetchColumn(), "\n"; $a = null;
unlink($f); $a = new PDO("sqlite:$f"); $a->exec('PRAGMA auto_vacuum=INCREMENTAL'); $a->exec('CREATE TABLE t(x)'); for ($i = 0; $i < 9; $i++) $a->exec('INSERT INTO t VALUES(zeroblob(3000))'); $a->exec('DELETE FROM t WHERE rowid > 1'); $a->exec('PRAGMA incremental_vacuum'); echo $a->query('PRAGMA freelist_count')->fetchColumn(), ' ', $a->query('SELECT count(*) FROM t')->fetchColumn(), ' ', $a->query('PRAGMA integrity_check')->fetchColumn(), "\n"; $a = null; unlink($f);
foreach (['', ':memory:'] as $f) { $a = new SQLite3($f); $a->enableExceptions(true); try { $a->exec('CREATE TABLE t(x); INSERT INTO t VALUES(1), (2); DELETE FROM t WHERE x = 1; PRAGMA page_size=8192'); $a->exec('VACUUM'); echo $a->querySingle('SELECT x FROM t'), ' ', $a->querySingle('PRAGMA integrity_check'), "\n"; } catch (Throwable $e) { echo $e->getMessage(), "\n"; } }
