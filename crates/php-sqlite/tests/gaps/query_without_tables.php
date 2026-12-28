<?php
// Queries that are open on a database without a table: a new one, which has no
// page yet, and one whose only table was dropped. They have rows all the same,
// and keep them when another query ends or a statement is run beside them.

error_reporting(E_ALL & ~E_DEPRECATED);
$dir = $argv[1];

$queries = [
    "SELECT 'a' UNION ALL SELECT 'b' UNION ALL SELECT 'c'",
    'WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 4) SELECT x FROM c',
    "SELECT name FROM sqlite_master UNION ALL SELECT 'd' UNION ALL SELECT 'e' UNION ALL SELECT 'f'",
];
$ways = [
    'nothing',
    'SELECT 1',
    'CREATE TABLE t(x)',
    'CREATE TABLE t(x, x)',
    'CREATE TEMP TABLE t(x)',
    'PRAGMA user_version = 5',
    'BEGIN; CREATE TABLE t(x); INSERT INTO t VALUES(1); COMMIT',
    'BEGIN; CREATE TABLE t(x); ROLLBACK',
    'BEGIN; COMMIT',
];

$files = 0;
foreach (['memory', 'delete', 'wal'] as $mode) {
    foreach (['new' => '', 'emptied' => 'CREATE TABLE t(x); INSERT INTO t VALUES(1); DROP TABLE t'] as $state => $before) {
        foreach ([2, 3] as $many) {
            foreach ($ways as $way) {
                echo "$mode, $state, $many open, $way:";
                foreach (array_keys($queries) as $first) {
                    $file = "$dir/" . ++$files . '.db';
                    $db = new PDO($mode === 'memory' ? 'sqlite::memory:' : "sqlite:$file");
                    if ($mode === 'wal') {
                        $db->query('PRAGMA journal_mode = WAL')->fetchAll();
                    }
                    $before && $db->exec($before);
                    $open = [];
                    for ($i = 0; $i < $many; $i++) {
                        $open[$i] = $db->query($queries[($first + $i) % count($queries)], PDO::FETCH_COLUMN, 0);
                        $open[$i]->fetch();
                    }
                    $open[0] = null;
                    try {
                        $way === 'nothing' || $db->exec($way);
                    } catch (PDOException $e) {
                        echo ' ', $e->getMessage();
                    }
                    echo ' ';
                    for ($row = 0; $row < 4; $row++) {
                        for ($i = 1; $i < $many; $i++) {
                            try {
                                echo $open[$i]->fetch() ?: '-';
                            } catch (PDOException $e) {
                                echo '(', $e->getMessage(), ')';
                            }
                        }
                    }
                    $open = null;
                    echo '/', $db->query('SELECT count(*) FROM sqlite_master')->fetchColumn();
                    $db = null;
                    array_map('unlink', glob("$file*"));
                }
                echo "\n";
            }
        }
    }
}
