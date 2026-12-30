<?php // An index that lacks a row of its table: SQLITE_CORRUPT_INDEX (779), and nothing about the values of the row
$file = "$argv[1]/i.db";
$d = new SQLite3($file);
$d->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, b); CREATE INDEX i ON t(a)');
for ($i = 1; $i < 6; $i++) {
    $d->exec("INSERT INTO t VALUES($i, 'name$i', $i)");
}
$d->close();
$sound = file_get_contents($file);
$first = strpos($sound, 'name3');

$say = function (string $sql) use (&$d) {
    $r = @$d->exec($sql);
    echo "  $sql: ", json_encode($r), " {$d->lastErrorCode()} {$d->lastExtendedErrorCode()} {$d->lastErrorMsg()}\n";
};
// 'name3' in the row, then in the index
foreach (['row' => $first, 'index' => strpos($sound, 'name3', $first + 1)] as $where => $at) {
    foreach (['DELETE FROM t WHERE id = 3', "UPDATE t SET a = 'z' WHERE id = 3"] as $sql) {
        echo "$where\n";
        file_put_contents($file, substr_replace($sound, 'name9', $at, 5));
        $d = new SQLite3($file);
        $say($sql);
        $say('UPDATE t SET b = 7 WHERE id = 3');
        $say('DELETE FROM t WHERE id = 4');
        echo '  ', json_encode($d->querySingle('SELECT count(*), sum(b) FROM t', true)), "\n";
        $d->close();

        $d = new PDO("sqlite:$file");
        try {
            $d->exec($sql);
        } catch (PDOException $e) {
            echo '  PDO: ', json_encode($e->errorInfo), ' ', $e->getMessage(), "\n";
        }
        $d = null;
    }
}
