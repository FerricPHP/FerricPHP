<?php
// A SELECT that has not come to its end reads: the mode is changed when it has.
$file = tempnam(sys_get_temp_dir(), 'gap');
function answer(SQLite3 $db, string $sql): string
{
    try {
        return var_export($db->querySingle($sql), true);
    } catch (Exception $e) {
        return $e->getMessage();
    }
}
$db = new SQLite3($file);
$db->enableExceptions(true);
$db->exec('CREATE TABLE t(a); INSERT INTO t VALUES (1), (2), (3)');
foreach (['wal', 'persist', 'truncate', 'wal', 'delete'] as $mode) {
    $rows = $db->query('SELECT a FROM t');
    $rows->fetchArray();
    echo "$mode: ", answer($db, "PRAGMA journal_mode=$mode"), "\n";
    echo 'now ', answer($db, 'PRAGMA journal_mode'), ', next row ', $rows->fetchArray()[0], "\n";
    unset($rows);
    echo "$mode: ", answer($db, "PRAGMA journal_mode=$mode"), "\n";
    $db->exec('INSERT INTO t VALUES (4)');
    echo answer($db, 'SELECT count(*) FROM t'), ' ', answer($db, 'PRAGMA integrity_check'), "\n";
}
$db->close();
array_map('unlink', glob("$file*"));
