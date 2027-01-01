<?php // A child page that says it has no cells is damage, and an empty table is not
$file = "$argv[1]/d.db";
$size = 4096;
$u = fn(string $s, int $at, string $how) => unpack($how, $s, $at)[1];
// The children of an interior page, or of none if it is a leaf.
$children = function (string $all, int $page) use ($size, $u): array {
    $at = ($page - 1) * $size + ($page === 1 ? 100 : 0);
    if (ord($all[$at]) > 5) {
        return [];
    }
    $of = [];
    for ($i = 0, $n = $u($all, $at + 3, 'n'); $i < $n; $i++) {
        $of[] = $u($all, ($page - 1) * $size + $u($all, $at + 12 + 2 * $i, 'n'), 'N');
    }
    $of[] = $u($all, $at + 8, 'N');
    return $of;
};
$say = function (string $what, callable $do) {
    try {
        $r = json_encode($do());
        echo "  $what: $r\n";
    } catch (Throwable $e) {
        echo "  $what: ", $e->getCode(), ' ', $e->getMessage(), "\n";
    }
};
$tables = [
    'rowid' => ['CREATE TABLE t(a INTEGER PRIMARY KEY, b)', 't'],
    'index' => ['CREATE TABLE t(a, b); CREATE INDEX i ON t(b, a)', 'i'],
    'table beside an index' => ['CREATE TABLE t(a, b); CREATE INDEX i ON t(b, a)', 't'],
    'without rowid' => ['CREATE TABLE t(a PRIMARY KEY, b) WITHOUT ROWID', 't'],
];
$queries = [
    'SELECT count(*) FROM t',
    'SELECT count(b) FROM t NOT INDEXED',
    'SELECT sum(length(b)) FROM t',
    'SELECT max(a) FROM t',
    'SELECT min(a) FROM t',
    'SELECT length(b) FROM t WHERE a = 50',
    'SELECT length(b) FROM t WHERE a = 2',
    'SELECT length(b) FROM t WHERE a = 99',
    "SELECT a FROM t WHERE b >= 'b050' ORDER BY b LIMIT 1",
    'SELECT group_concat(a) FROM (SELECT a FROM t ORDER BY a DESC)',
];
$writes = [
    "INSERT INTO t VALUES(1000, 'new')",
    'DELETE FROM t WHERE a = 50',
    "UPDATE t SET b = 'x'",
    'DELETE FROM t',
];
foreach ($tables as $name => [$sql, $object]) {
    @unlink($file);
    $d = new SQLite3($file);
    $d->exec("PRAGMA page_size = $size; $sql; BEGIN");
    for ($i = 1; $i <= 100; $i++) {
        $d->exec(sprintf("INSERT INTO t VALUES(%d, '%s')", $i, str_pad(sprintf('b%03d', $i), 400, 'x')));
    }
    $d->exec('COMMIT');
    $root = $d->querySingle("SELECT rootpage FROM sqlite_schema WHERE name = '$object'");
    $d->close();
    $whole = file_get_contents($file);
    $children_of_root = $children($whole, $root);
    $places = ['first' => $children_of_root[0], 'middle' => $children_of_root[intdiv(count($children_of_root), 2)], 'last' => end($children_of_root)];
    foreach ($places as $place => $page) {
        $at = ($page - 1) * $size;
        $kind = ord($whole[$at]);
        $other = $kind === 13 ? 10 : 13;
        foreach (['no cells' => [3, "\0\0"], 'the other kind' => [0, chr($other)]] as $how => [$offset, $bytes]) {
            echo "$name, $place child: $how\n";
            $damaged = substr_replace($whole, $bytes, $at + $offset, strlen($bytes));
            file_put_contents($file, $damaged);
            $d = new SQLite3($file);
            $d->enableExceptions(true);
            foreach ($queries as $q) {
                $say($q, fn() => $d->querySingle($q));
            }
            $d->close();
            foreach ($writes as $q) {
                file_put_contents($file, $damaged);
                $d = new SQLite3($file);
                $d->enableExceptions(true);
                $say($q, fn() => $d->exec($q));
                $d->close();
            }
        }
    }
    echo "$name, emptied\n";
    file_put_contents($file, $whole);
    $d = new SQLite3($file);
    $d->enableExceptions(true);
    $d->exec('DELETE FROM t WHERE a > 0');
    foreach ([...$queries, 'PRAGMA integrity_check', ...$writes] as $q) {
        $say($q, fn() => str_starts_with($q, 'SELECT') || $q[0] === 'P' ? $d->querySingle($q) : $d->exec($q));
    }
    $d->close();
}
