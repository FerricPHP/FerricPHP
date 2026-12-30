<?php // Pages SQLite filled with text that isn't UTF-8. (The file is made here: valid texts are changed where VACUUM has packed them.)
$f = "$argv[1]/full.db";
function make(string $f, string $ddl): void {
    @unlink($f);
    $d = new SQLite3($f);
    $d->exec("PRAGMA page_size = 1024; $ddl; BEGIN");
    for ($i = 0; $i < 400; $i++) {
        $n = $i * 7919 % 400;
        $d->exec(sprintf("INSERT INTO t(a, b) VALUES('%d QQ', '%04d cafQ QQQQ')", $n % 9, $n));
    }
    $d->exec('COMMIT; VACUUM');
    $d->close();
    file_put_contents($f, str_replace(['cafQ QQQQ', ' QQ'], ["caf\xe9 \xe9\xe9\xe9\xe9", " \xe9\xe9"], file_get_contents($f)));
}
function show($d, string $sql): void {
    $r = @$d->query($sql);
    if (!$r) { echo $sql, ' => ', $d->lastErrorMsg(), "\n"; return; }
    $all = [];
    while ($x = $r->fetchArray(SQLITE3_NUM)) $all[] = implode(' ', $x);
    echo $sql, ' => ', implode(', ', $all), "\n";
}
$queries = [
    'SELECT id FROM t ORDER BY b LIMIT 5', 'SELECT id FROM t ORDER BY +b DESC LIMIT 5', 'SELECT hex(min(+b)), hex(max(b)) FROM t',
    'SELECT typeof(a), typeof(b), length(b), count(*) FROM t GROUP BY 1, 2, 3', "SELECT id FROM t WHERE b = CAST(X'3031353920636166e920e9e9e9e9' AS TEXT)",
    "SELECT a.id, b.id FROM t a JOIN t b ON a.a = b.a WHERE a.id = 5 ORDER BY 2 LIMIT 4", 'SELECT count(DISTINCT a) FROM t', "SELECT count(*) FROM t WHERE b LIKE '01%'",
];
foreach (['CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, b TEXT UNIQUE); CREATE INDEX i ON t(a, b)', 'CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, b TEXT); CREATE INDEX i ON t(b) WHERE id > 9'] as $ddl) {
    make($f, $ddl);
    echo "-- $ddl\n";
    $before = md5_file($f);
    foreach ([SQLITE3_OPEN_READWRITE, SQLITE3_OPEN_READONLY] as $flags) {
        $d = new SQLite3($f, $flags);
        foreach ($queries as $sql) show($d, $sql);
        $d->exec('BEGIN');
        show($d, $queries[0]);
        $d->exec('COMMIT');
        $d->close();
        echo $before === md5_file($f) ? 'the file is as it was' : 'the file has changed', "\n";
    }
    $d = new SQLite3($f);
    // What is undone, with the room that was made for it.
    $d->exec("BEGIN; DELETE FROM t WHERE id % 5 = 1; UPDATE t SET b = b || 'x' WHERE id % 5 = 2");
    show($d, "SELECT count(*), sum(b LIKE '%x') FROM t");
    $d->exec('ROLLBACK');
    show($d, "SELECT count(*), sum(b LIKE '%x') FROM t");
    $d->close();
    echo $before === md5_file($f) ? 'the file is as it was' : 'the file has changed', "\n";
    // The first statement of a transaction that comes to such a page may be a later one.
    $d = new SQLite3($f);
    var_dump($d->exec("BEGIN; CREATE TABLE log(x); INSERT INTO log VALUES(1); DELETE FROM t WHERE id % 6 = 3; COMMIT"));
    $s = $d->prepare('UPDATE t SET b = ? WHERE id = ?');
    $s->bindValue(1, "new \xfc");
    $s->bindValue(2, 7);
    var_dump((bool) $s->execute(), $d->changes());
    $s->close();
    show($d, 'SELECT count(*), sum(id) FROM t');
    show($d, "SELECT id, hex(b) FROM t WHERE b >= 'new' ORDER BY b");
    show($d, 'SELECT count(*) FROM log');
    show($d, 'PRAGMA integrity_check');
    $d->close();
}
