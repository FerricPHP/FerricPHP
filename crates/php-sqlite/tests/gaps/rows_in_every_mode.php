<?php // Rows of every kind of value in every way to read them: each is a table of its own, and reading one changes nothing.
$file = "$argv[1]/rows.db";
$d = new Pdo\Sqlite("sqlite:$file", null, null, [PDO::ATTR_DEFAULT_FETCH_MODE => PDO::FETCH_ASSOC]);
$hash = fn (string $v) => strlen($v) > 60 ? strlen($v) . ' ' . md5($v) : $v;
$show = function (mixed $v) use (&$show, $hash): string {
    return match (true) {
        is_array($v) => '[' . implode(', ', array_map(fn ($k, $v) => "$k => " . $show($v), array_keys($v), $v)) . ']',
        is_object($v) => $v::class . $show((array) $v),
        is_string($v) => "'" . $hash(preg_match('/^[\x20-\x7e]*$/', $v) ? $v : bin2hex($v)) . "'",
        default => var_export($v, true),
    };
};
$d->exec("CREATE TABLE t(id INTEGER PRIMARY KEY, a, b TEXT, c BLOB, d REAL);
    INSERT INTO t VALUES (1, NULL, NULL, NULL, NULL), (2, 9007199254740993, '', x'', 0.1), (3, -9223372036854775808, 'a', x'61', -0.0),
        (4, 9223372036854775807, 'h\u{e9}llo', x'00ff', 1e300), (5, 2.0, printf('%.*c', 100000, 'x'), zeroblob(70000), 9007199254740993),
        (6, 'text', CAST(x'ff41fe' AS TEXT), CAST('t' AS BLOB), 5), (7, x'31', printf('%.*c', 3000, 'é'), 'no blob', 'no real')");
$twenty = implode(', ', array_map(fn ($i) => "id * $i AS c$i", range(1, 20)));
$queries = ['all' => 'SELECT * FROM t', 'one column' => 'SELECT b FROM t', 'twenty' => "SELECT $twenty FROM t WHERE id < 4",
    'twice' => 'SELECT a, b, a, id AS b FROM t', 'numbers as names' => 'SELECT id AS "1", a AS "0", b AS "-3", d AS "" FROM t WHERE id < 5', 'none' => 'SELECT * FROM t WHERE 0'];
foreach ($queries as $name => $sql) {
    echo "== $name\n";
    foreach (['ASSOC' => PDO::FETCH_ASSOC, 'NUM' => PDO::FETCH_NUM, 'BOTH' => PDO::FETCH_BOTH, 'OBJ' => PDO::FETCH_OBJ, 'NAMED' => PDO::FETCH_NAMED] as $m => $mode) {
        $s = $d->query($sql);
        $all = $s->fetchAll($mode);
        echo "$m ", implode("\n    ", array_map($show, $all)), "\n";
        $s->execute();
        $each = [];
        while ($row = $s->fetch($mode)) $each[] = $row;
        $s->setFetchMode($mode);
        $s->execute();
        var_dump($each == $all, iterator_to_array($s, false) == $all);
    }
    $r = (new SQLite3($file))->query($sql);
    foreach (['ASSOC' => SQLITE3_ASSOC, 'NUM' => SQLITE3_NUM, 'BOTH' => SQLITE3_BOTH] as $m => $mode) {
        echo "SQLite3 $m";
        while ($row = $r->fetchArray($mode)) echo ' ', $show($row), "\n   ";
        echo "\n";
        $r->reset();
    }
}
echo "== with ATTR_STRINGIFY_FETCHES and ATTR_ORACLE_NULLS\n";
foreach ([[true, PDO::NULL_NATURAL], [false, PDO::NULL_EMPTY_STRING], [false, PDO::NULL_TO_STRING], [true, PDO::NULL_TO_STRING]] as [$strings, $nulls]) {
    $d->setAttribute(PDO::ATTR_STRINGIFY_FETCHES, $strings);
    $d->setAttribute(PDO::ATTR_ORACLE_NULLS, $nulls);
    foreach ($d->query('SELECT * FROM t WHERE id < 4') as $row) echo $show($row), "\n";
}
$d->setAttribute(PDO::ATTR_STRINGIFY_FETCHES, false);
$d->setAttribute(PDO::ATTR_ORACLE_NULLS, PDO::NULL_NATURAL);
echo "== the row stays what it was\n";
$s = $d->query('SELECT id, a, b, c, d FROM t WHERE id IN (2, 5, 6)');
$s->bindColumn(2, $bound);
$s->bindColumn('b', $text, PDO::PARAM_STR);
$rows = [];
while ($row = $s->fetch(PDO::FETCH_NUM)) {
    foreach (range(0, 4) as $i) {
        $m = $s->getColumnMeta($i);
        echo $m['name'], ' ', $m['native_type'], ' ', $m['sqlite:decl_type'] ?? '-', ' ', implode(',', $m['flags']), '; ';
    }
    echo $show([$bound, $text]), "\n";
    $rows[] = $row;
    $row[1] .= ' changed';
    $ref = &$rows[0];
    $ref[3] = 'changed too';
    unset($ref);
}
echo implode("\n", array_map($show, $rows)), "\n";
echo "== a function that writes while the row is made, and a write between two rows\n";
$d->createFunction('touch', function (int $id) use ($d) {
    static $w;
    $w ??= $d->prepare('UPDATE t SET b = b || id, d = ? WHERE id = ?');
    $w->execute([$id * 10, $id]);
    return "touched $id";
});
foreach ([PDO::FETCH_ASSOC, PDO::FETCH_NUM] as $mode) {
    $s = $d->query('SELECT id, b, touch(id) AS f, d, b AS again FROM t WHERE id IN (2, 3)');
    while ($row = $s->fetch($mode)) {
        echo $show($row), "\n";
        $d->exec("UPDATE t SET b = 'between' WHERE id = 3");
    }
}
echo $show($d->query('SELECT id, b, d FROM t WHERE id IN (2, 3)')->fetchAll()), "\n";
echo "== a column more while the statement is there\n";
$s = $d->prepare('SELECT * FROM t WHERE id = 3');
$s->execute();
echo $show($s->fetchAll()), "\n";
$d->exec("ALTER TABLE t ADD COLUMN e DEFAULT 'new'");
$s->execute();
echo $show($s->fetchAll()), "\n", $show($d->query('SELECT * FROM t WHERE id = 3')->fetchAll()), "\n";
