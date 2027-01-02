<?php // Which index an aggregate function with DISTINCT reads, which shows in the order of its values
$d = new SQLite3(':memory:');
$d->exec("CREATE TABLE t(a, b, c, d TEXT); CREATE INDEX i ON t(b)");
foreach ([2, 4, 1, 4, 3, 2] as $i => $x) $d->exec("INSERT INTO t VALUES($i, $x, 1, 'eeeeeeeeeeeeeeeee')");
$results = ['group_concat(DISTINCT b)', 'json_group_array(DISTINCT b)', "group_concat(DISTINCT b||'')", 'group_concat(DISTINCT b), b', 'b, group_concat(DISTINCT b)', 'group_concat(DISTINCT b), a',
    'b+1, count(DISTINCT b)', 'max(DISTINCT b), a', 'group_concat(DISTINCT b), count(*)'];
foreach ($results as $result) {
    foreach (['', ' HAVING max(b)>1', ' HAVING b>0', ' WHERE c>0', ' WHERE b>1'] as $rest) {
        echo "$result$rest: ", implode(' | ', $d->querySingle("SELECT $result FROM t$rest", true)), "\n";
    }
}
