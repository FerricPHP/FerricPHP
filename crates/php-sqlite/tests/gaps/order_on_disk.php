<?php
// Rows with equal keys come in the order in which they were read, also when a sort
// has more rows than fit into its memory, which is the size of the cache: 2 MB if
// nothing else is set.
$db = new PDO('sqlite::memory:');
$db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, k INTEGER, s TEXT);
    WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40000)
    INSERT INTO t SELECT i, i % 7, printf(\'%0100d\', i) FROM n');

$queries = [
    'ORDER BY' => 'SELECT k, id, s FROM t ORDER BY k',
    'ORDER BY, descending' => 'SELECT k, id, s FROM t ORDER BY k DESC',
    'ORDER BY, two keys' => 'SELECT k % 2, id, s FROM t ORDER BY length(s), k % 2',
    'a subquery with ORDER BY' => 'SELECT k, id FROM (SELECT k, id, s FROM t ORDER BY k LIMIT 39990) WHERE s > 0',
    'row_number()' => 'SELECT k, row_number() OVER (PARTITION BY k), id, s FROM t',
    'GROUP BY' => 'SELECT k, group_concat(id), max(s) FROM t GROUP BY k',
    'GROUP BY, two keys' => 'SELECT k, group_concat(id), max(s) FROM t GROUP BY k % 3, k',
];
foreach ([null, 100, 100000] as $cache) {
    echo $cache === null ? "The cache as it is\n" : "A cache of $cache pages\n";
    if ($cache !== null) {
        $db->exec("PRAGMA cache_size = $cache");
    }
    foreach ($queries as $name => $sql) {
        $rows = $db->query($sql)->fetchAll(PDO::FETCH_NUM);
        echo "  $name: ", count($rows), ' rows, ', md5(serialize($rows)), "\n";
        foreach ($rows as $i => $row) {
            if (str_starts_with($name, 'GROUP BY')) {
                $ids = array_map(intval(...), explode(',', $row[1]));
            } elseif ($i > 0 && $rows[$i - 1][0] === $row[0]) {
                $ids = [(int) end($rows[$i - 1]), (int) end($row)];
            } else {
                continue;
            }
            $sorted = $ids;
            sort($sorted);
            if ($ids !== $sorted) {
                echo "    not in the order of the table from row $i on\n";
                break;
            }
        }
    }
}
