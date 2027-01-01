<?php // An index with damaged cells can be dropped and built again, as long as its pages can be told
$file = "$argv[1]/d.db";
$size = 4096;
$u = fn(string $s, int $at, string $how) => unpack($how, $s, $at)[1];
$say = function (string $what, callable $do) {
    try {
        $r = json_encode($do());
        echo "  $what: $r\n";
    } catch (Throwable $e) {
        echo "  $what: ", $e->getCode(), ' ', $e->getMessage(), "\n";
    }
};
$run = function (string $sql) use ($file) {
    $d = new SQLite3($file);
    $d->enableExceptions(true);
    try {
        return str_starts_with($sql, 'SELECT') || str_starts_with($sql, 'PRAGMA') ? $d->querySingle($sql) : $d->exec($sql);
    } finally {
        $d->close();
    }
};
// Each makes t(a) with an index i on a, of one page, of many, and of cells with overflow pages.
$made = [
    'of 3' => fn($i) => $i,
    'of 500' => fn($i) => "entry $i " . str_repeat('x', 40),
    'of 20 long' => fn($i) => "entry $i " . str_repeat('x', 9000),
];
foreach ($made as $name => $value) {
    @unlink($file);
    $d = new SQLite3($file);
    $d->exec("PRAGMA page_size = $size; CREATE TABLE t(a); CREATE INDEX i ON t(a); BEGIN");
    $s = $d->prepare('INSERT INTO t VALUES(?)');
    for ($i = 1; $i <= (int) explode(' ', $name)[1]; $i++) {
        $s->bindValue(1, $value($i));
        $s->execute();
        $s->reset();
    }
    $s->close();
    $d->exec('COMMIT');
    $root = $d->querySingle("SELECT rootpage FROM sqlite_schema WHERE name = 'i'");
    $d->close();
    $whole = file_get_contents($file);
    // The first leaf of the index.
    for ($page = $root; ($kind = ord($whole[($page - 1) * $size])) === 2;) {
        $page = $u($whole, ($page - 1) * $size + $u($whole, ($page - 1) * $size + 12, 'n'), 'N');
    }
    $at = ($page - 1) * $size;
    $cell = $at + $u($whole, $at + 8, 'n');
    $damage = [
        'none' => [],
        'a cell pointer to the last byte' => [$at + 8 => "\x0f\xff"],
        'a cell pointer past the page' => [$at + 8 => "\xff\xf0"],
        'a cell pointer into the header' => [$at + 8 => "\0\x02"],
        'a size of 16383' => [$cell => "\xff\x7f"],
        'a size of 9 bytes' => [$cell => str_repeat("\xff", 9)],
        'cells of zeroes' => [$cell => str_repeat("\0", 40)],
        'too many cells' => [$at + 3 => "\xff\xff"],
        'no kind' => [$at => "\0"],
    ];
    if (str_ends_with($name, 'long')) {
        // 9,000 bytes: minLocal is 489, of which this cell keeps 489 + (size - 489) % 4092 if that is at most 1002.
        $n = $u($whole, $cell, 'C');
        $length = ($n & 0x7f) << 7 | ord($whole[$cell + 1]);
        $local = 489 + ($length - 489) % 4092;
        $link = $cell + 2 + ($local <= 1002 ? $local : 489);
        $first = $u($whole, $link, 'N');
        $second = ($first - 1) * $size;
        $damage += [
            'an overflow page past the file' => [$link => "\0\x0f\xff\xff"],
            'no first overflow page' => [$link => "\0\0\0\0"],
            'the second overflow page past the file' => [$second => "\0\x0f\xff\xff"],
            'no second overflow page' => [$second => "\0\0\0\0"],
            'a last overflow page that goes on' => [($u($whole, $second, 'N') - 1) * $size => pack('N', $first)],
            'an overflow page that is the root' => [$link => pack('N', $root)],
        ];
    }
    foreach ($damage as $what => $bytes) {
        echo "$name: $what\n";
        $damaged = $whole;
        foreach ($bytes as $where => $with) {
            $damaged = substr_replace($damaged, $with, $where, strlen($with));
        }
        foreach (['REINDEX i', 'REINDEX', 'DROP INDEX i', 'DROP TABLE t', 'DELETE FROM t'] as $sql) {
            file_put_contents($file, $damaged);
            $say($sql, fn() => $run($sql));
            $say('pages free', fn() => $run('PRAGMA freelist_count'));
            $say('integrity', fn() => str_replace("\n", ' ', substr($run('PRAGMA integrity_check'), 0, 40)) === 'ok');
            if ($sql !== 'DROP TABLE t') {
                $say('rows', fn() => $run('SELECT count(*) FROM t NOT INDEXED'));
            }
        }
    }
}
