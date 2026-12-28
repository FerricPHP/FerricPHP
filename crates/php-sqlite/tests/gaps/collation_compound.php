<?php
// ORDER BY ... COLLATE of a UNION, over columns with and without a collation
// of the application: what is equal follows the columns, the order the word.
$db = new Pdo\Sqlite('sqlite::memory:');
$db->createCollation('ci', 'strcasecmp');
$db->createCollation('back', fn ($a, $b) => strcmp($b, $a));
$db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT COLLATE ci, b TEXT)');
$db->exec('CREATE TABLE p(a TEXT, b TEXT)');
$db->exec("INSERT INTO t(a, b) VALUES ('b', 'Q'), ('A', 'r'), ('C', 'p')");
$db->exec("INSERT INTO p VALUES ('B', 'z'), ('a', 'Z'), ('d', 'y')");
foreach (['t', 'p'] as $first) {
    $second = $first === 't' ? 'p' : 't';
    foreach (['UNION', 'UNION ALL', 'EXCEPT', 'INTERSECT'] as $and) {
        foreach (['1 COLLATE ci, 2', 'a COLLATE back', 'b COLLATE ci DESC LIMIT 2', '2 COLLATE nocase', '3 COLLATE ci', '1 COLLATE nope'] as $by) {
            $sql = "SELECT a, b FROM $first $and SELECT a, b FROM $second ORDER BY $by";
            try {
                $rows = $db->query($sql)->fetchAll(PDO::FETCH_NUM);
                echo $sql, "\n  ", implode(' ', array_map(fn ($r) => implode('/', $r), $rows)), "\n";
            } catch (PDOException $e) {
                echo $sql, "\n  ", $e->getMessage(), "\n";
            }
        }
    }
}
