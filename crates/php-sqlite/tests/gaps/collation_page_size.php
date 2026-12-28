<?php // PRAGMA page_size and VACUUM of a table sorted by a collation of the application: its indexes stay in order.
$ci = fn($a, $b) => strcasecmp($a, $b);
$open = function (string $file, bool $pdo) use ($ci) {
    if ($pdo) {
        $d = Pdo::connect("sqlite:$file");
        $d->createCollation('ci', $ci);
        return $d;
    }
    $d = new SQLite3($file);
    $d->createCollation('ci', $ci);
    return $d;
};
$all = function ($d, string $sql): string {
    $rows = [];
    $r = $d->query($sql);
    while ($row = $r instanceof PDOStatement ? $r->fetch(PDO::FETCH_NUM) : $r->fetchArray(SQLITE3_NUM)) $rows[] = implode(',', $row);
    return implode(' ', $rows);
};
$show = function (string $file, bool $size) use ($open, $all) {
    $d = $open($file, false);
    echo $all($d, 'PRAGMA integrity_check'), $size ? ', pages of ' . $all($d, 'PRAGMA page_size') : '', ': ', $all($d, 'SELECT a FROM t ORDER BY a');
    foreach (['B', 'a', 'C', 'b2', 'A1', 'z', 'Y', 'x'] as $v) echo ' ', $all($d, "SELECT count(*) FROM t WHERE a = '$v'");
    echo "\n";
};
$other = new SQLite3(':memory:');
$ways = [
    'closed' => 'PRAGMA page_size = 8192; VACUUM',
    'smaller' => 'PRAGMA page_size = 512; VACUUM',
    'twice' => 'PRAGMA page_size = 8192; VACUUM; INSERT INTO t VALUES(\'d\', 1, 1); PRAGMA page_size = 1024; VACUUM',
    'back' => 'PRAGMA page_size = 8192; VACUUM; PRAGMA page_size = 4096; VACUUM',
    'read since' => 'PRAGMA page_size = 8192; VACUUM; SELECT count(*) FROM t; PRAGMA user_version',
    // The size is that of C only where nothing is written after the VACUUM.
    'written since' => 'PRAGMA page_size = 8192; VACUUM; INSERT INTO t VALUES(\'D\', 1, 1); DELETE FROM t WHERE a = \'c\'; UPDATE t SET a = \'x1\' WHERE a = \'X\'',
];
foreach ([false, true] as $pdo) {
    foreach ($ways as $name => $sql) {
        foreach (['a COLLATE ci UNIQUE, b, c', 'a COLLATE ci, b, c, UNIQUE(b, a), UNIQUE(a, c)'] as $i => $columns) {
            $file = "$argv[1]/" . strtr($name, ' ', '_') . (int) $pdo . "$i.db";
            $d = $open($file, $pdo);
            $d->exec("CREATE TABLE t($columns)");
            foreach (['b', 'A', 'c', 'B2', 'a1', 'Z', 'y', 'X'] as $n => $v) $d->exec("INSERT INTO t VALUES('$v', $n % 2, $n)");
            foreach (explode('; ', $sql) as $one) $d->exec($one);
            if (!$pdo && $i) $d->close();
            $d = null;
            // What was compared there is no concern of this one.
            echo $pdo ? 'pdo' : 'sqlite3', " $name: ", $other->querySingle("SELECT 'goes on'"), ', ';
            $show($file, $name !== 'written since');
        }
    }
}
// As a prepared statement, with the pages as they are and with larger ones.
foreach ([0, 8192] as $size) {
    foreach (['query', 'prepare', 'SQLite3'] as $how) {
        $file = "$argv[1]/$how$size.db";
        $d = $open($file, $how !== 'SQLite3');
        $d->exec('CREATE TABLE t(a COLLATE ci UNIQUE, b)');
        foreach (['b', 'A', 'c', 'B2', 'a1', 'Z', 'y', 'X'] as $n => $v) $d->exec("INSERT INTO t VALUES('$v', $n)");
        if ($size) $d->exec("PRAGMA page_size = $size");
        $how === 'query' ? $d->query('VACUUM') : $d->prepare('VACUUM')->execute();
        echo "$how: ", $all($d, 'PRAGMA integrity_check'), ' ';
        $d = null;
        $show($file, true);
    }
}
// Two connections: the last one that closes has no such collation.
foreach ([false, true] as $write) {
    $file = "$argv[1]/two" . (int) $write . '.db';
    $d = $open($file, false);
    $d->exec("CREATE TABLE t(a COLLATE ci UNIQUE, b)");
    foreach (['b', 'A', 'c', 'B2', 'a1', 'Z', 'y', 'X'] as $n => $v) $d->exec("INSERT INTO t VALUES('$v', $n)");
    $e = new SQLite3($file);
    echo 'two: ', $e->querySingle('SELECT count(b) FROM t'), "\n";
    $d->exec('PRAGMA page_size = 8192');
    $d->exec('VACUUM');
    if ($write) $d->exec("INSERT INTO t VALUES('D', 9)");
    $d->close();
    $e->close();
    $show($file, !$write);
}
// Without the callback nothing is sorted, and the others go on writing.
foreach (['', 'PRAGMA page_size = 2048'] as $n => $sql) {
    $d = $open($file, false);
    $e = new SQLite3($file);
    if ($sql) $e->exec($sql);
    echo json_encode(@$e->exec('VACUUM')), ' ', $e->lastErrorMsg(), "\n";
    $d->exec("INSERT INTO t VALUES('E$n', 9)");
    echo $e->querySingle('SELECT count(b) FROM t'), "\n";
    $d->close();
    $e->close();
    $show($file, false);
}
