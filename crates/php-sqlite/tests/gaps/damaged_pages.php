<?php // Pages whose content is damaged: SQLITE_CORRUPT (11), never the end of the process
$file = "$argv[1]/d.db";
$make = function () use ($file) {
    @unlink($file);
    $d = new SQLite3($file);
    $d->exec('PRAGMA page_size = 4096; CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT UNIQUE, much BLOB);'
        . 'CREATE TABLE w(k TEXT PRIMARY KEY, v) WITHOUT ROWID; BEGIN');
    for ($i = 1; $i <= 400; $i++) {
        $d->exec("INSERT INTO t VALUES($i, 'name$i', zeroblob(" . ($i % 100 ? 20 : 9000) . ")); INSERT INTO w VALUES('key$i', $i)");
    }
    $d->exec('COMMIT');
    $d->close();
};
$say = function (string $what, callable $do) {
    try {
        $r = $do();
        echo "  $what: ", json_encode($r), "\n";
    } catch (Throwable $e) {
        $code = $e instanceof PDOException ? $e->errorInfo[1] : $e->getCode();
        echo "  $what: ", get_class($e), " $code ", $e->getMessage(), "\n";
    }
};
$fill = [
    'ff' => fn($n) => str_repeat("\xff", $n),
    'zeroes' => fn($n) => str_repeat("\0", $n),
    'text' => fn($n) => str_pad('', $n, 'not a page of a database '),
];

foreach ($fill as $name => $bytes) {
    echo "$name\n";
    $make();
    $whole = file_get_contents($file);
    file_put_contents($file, substr($whole, 0, 4096) . $bytes(strlen($whole) - 4096));

    $d = new SQLite3($file, SQLITE3_OPEN_READONLY);
    $d->enableExceptions(true);
    $say('one row', fn() => $d->querySingle('SELECT name FROM t WHERE id = 7'));
    $say('by the index', fn() => $d->querySingle("SELECT id FROM t WHERE name = 'name7'"));
    $say('without rowid', fn() => $d->querySingle("SELECT v FROM w WHERE k = 'key7'"));
    $say('the schema', fn() => $d->querySingle("SELECT count(*) FROM sqlite_schema WHERE name IN ('t', 'w')"));
    $say('close', fn() => $d->close());

    $d = new PDO("sqlite:$file");
    $say('all rows', fn() => count($d->query('SELECT * FROM t')->fetchAll()));
    $say('insert', fn() => $d->exec("INSERT INTO t VALUES(1000, 'new', NULL)"));
    $say('begin', fn() => $d->beginTransaction());
    $say('update', fn() => $d->exec('UPDATE w SET v = v + 1'));
    $say('delete', fn() => $d->exec("DELETE FROM t WHERE name = 'name9'"));
    $say('commit', fn() => $d->commit());
    $d = null;

    // What PHPUnit does with such a file: it is emptied, and used again.
    $h = fopen($file, 'r+');
    ftruncate($h, 0);
    fclose($h);
    $d = new SQLite3($file);
    $d->enableExceptions(true);
    $say('made again', fn() => $d->exec('CREATE TABLE t(a UNIQUE); INSERT INTO t VALUES(1), (2)'));
    $say('read', fn() => $d->querySingle('SELECT sum(a) FROM t'));
    $say('check', fn() => $d->querySingle('PRAGMA integrity_check'));
    $d->close();
}

echo "the rows of another table are still read\n";
$make();
$d = new SQLite3($file);
$root = $d->querySingle("SELECT rootpage FROM sqlite_schema WHERE name = 'w'");
$d->close();
$h = fopen($file, 'r+');
fseek($h, ($root - 1) * 4096);
fwrite($h, str_repeat("\xff", 4096));
fclose($h);
$d = new SQLite3($file);
$d->enableExceptions(true);
$say('w', fn() => $d->querySingle('SELECT sum(v) FROM w'));
$say('t', fn() => $d->querySingle('SELECT count(*) FROM t'));
foreach (['SELECT sum(v) FROM w', 'UPDATE w SET v = v + 1', "INSERT INTO w VALUES('key0', 0)"] as $i => $q) {
    foreach (['COMMIT', 'ROLLBACK'] as $end) {
        echo "$q, $end\n";
        $say('begin', fn() => $d->exec("BEGIN; INSERT INTO t VALUES(NULL, 'new$i$end', NULL)"));
        $say('w', fn() => $q[0] == 'S' ? $d->querySingle($q) : $d->exec($q));
        $say('insert', fn() => $d->exec("INSERT INTO t VALUES(NULL, 'newer$i$end', NULL)"));
        $say('end', fn() => $d->exec($end));
        $say('t', fn() => $d->querySingle('SELECT count(*) FROM t'));
        $say('alone', fn() => $d->exec("BEGIN; INSERT INTO t VALUES(NULL, 'last$i$end', NULL); COMMIT"));
    }
}
$say('t', fn() => $d->querySingle('SELECT count(*) FROM t'));
echo "other connections\n";
$e = new SQLite3($file);
$e->enableExceptions(true);
$say('w', fn() => $d->exec('UPDATE w SET v = v + 1'));
$say('second', fn() => $e->exec("INSERT INTO t VALUES(NULL, 'second', NULL)"));
$say('w of the second', fn() => $e->querySingle('SELECT sum(v) FROM w'));
$say('first', fn() => $d->exec("INSERT INTO t VALUES(NULL, 'first', NULL)"));
$say('t', fn() => $d->querySingle('SELECT count(*) FROM t'));
$d->close();
$e->close();
