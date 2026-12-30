<?php // CREATE, DROP and RENAME of virtual tables as the first statement of a savepoint: ROLLBACK TO and RELEASE know it.
$file = "$argv[1]/a.db";
$told = function (PDO $db, string $sql): string {
    try {
        return json_encode($db->query($sql)->fetchAll(PDO::FETCH_NUM));
    } catch (PDOException $e) {
        return $e->errorInfo[1] . ' ' . $e->errorInfo[2];
    }
};
$changes = ['DROP TABLE r', 'DROP TABLE f', 'CREATE VIRTUAL TABLE n USING rtree(id, x0, x1)', 'CREATE VIRTUAL TABLE IF NOT EXISTS r USING rtree(id, x0, x1)', 'ALTER TABLE r RENAME TO s'];
$ways = [
    'outside a transaction' => [['SAVEPOINT a'], ['ROLLBACK TO a', 'RELEASE a']],
    'two of them' => [['SAVEPOINT a', 'SAVEPOINT b'], ['ROLLBACK TO b', 'ROLLBACK TO a', 'RELEASE a']],
    'released' => [['SAVEPOINT a', 'SAVEPOINT b'], ['RELEASE b', 'ROLLBACK TO a', 'RELEASE a']],
    'in a transaction' => [['BEGIN', 'SAVEPOINT a'], ['ROLLBACK TO a', 'RELEASE a', 'COMMIT']],
    'after a write' => [['BEGIN', 'INSERT INTO t VALUES(1)', 'SAVEPOINT a'], ['ROLLBACK TO a', 'COMMIT']],
    'kept' => [['SAVEPOINT a'], ['RELEASE a']],
];
foreach (['delete', 'wal'] as $mode) {
    foreach ($ways as $way => [$before, $after]) {
        echo "\n$way, $mode\n";
        foreach ($changes as $change) {
            $db = new PDO("sqlite:$file");
            $db->query("PRAGMA journal_mode = $mode")->fetchAll();
            $db->exec("CREATE TABLE t(a);
                CREATE VIRTUAL TABLE r USING rtree(id, x0, x1); INSERT INTO r VALUES(1, 2, 3), (2, 4, 5);
                CREATE VIRTUAL TABLE f USING fts5(x); INSERT INTO f VALUES('one'), ('two')");
            $db = new PDO("sqlite:$file");
            echo "  $change:";
            foreach ([...$before, $change, ...$after] as $sql) {
                echo ' ', $told($db, $sql);
            }
            echo "\n   ";
            foreach ([$db, new PDO("sqlite:$file")] as $who) {
                foreach (['SELECT count(*) FROM r', "SELECT count(*) FROM f WHERE f MATCH 'one'", 'SELECT count(*) FROM t', "SELECT group_concat(name) FROM (SELECT name FROM sqlite_schema WHERE sql LIKE 'CREATE VIRTUAL%' ORDER BY name)"] as $sql) {
                    echo ' ', $told($who, $sql);
                }
            }
            echo ' ', $told($who, 'PRAGMA integrity_check'), "\n";
            $db = $who = null;
            array_map(unlink(...), glob("$file*"));
        }
    }
}
