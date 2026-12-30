<?php // An INSERT that fails in the expression of an index or in the WHERE clause of a partial one, in a transaction: what the statement has done is taken back, the rest of the transaction stays.
$indexes = [
    'an expression' => 'CREATE INDEX i ON t(abs(a))',
    'a partial index' => 'CREATE INDEX i ON t(b) WHERE abs(a) > 0',
    'a unique one' => 'CREATE UNIQUE INDEX i ON t(abs(a))',
    'beside others' => 'CREATE INDEX i ON t(abs(a)); CREATE INDEX j ON t(b, a); CREATE UNIQUE INDEX k ON t(a)',
];
$file = sys_get_temp_dir() . '/index-expressions-' . getmypid() . '.db';
foreach (['delete', 'wal'] as $mode) {
    foreach (['INTEGER PRIMARY KEY', 'INTEGER PRIMARY KEY AUTOINCREMENT'] as $key) {
        foreach ($indexes as $name => $index) {
            foreach ([0, 1] as $foreign) {
                array_map(unlink(...), glob("$file*"));
                $db = new PDO("sqlite:$file");
                $db->query("PRAGMA journal_mode=$mode")->fetchAll();
                $db->exec("PRAGMA foreign_keys=$foreign");
                $db->exec("CREATE TABLE p(id INTEGER PRIMARY KEY);
                    CREATE TABLE t(id $key, a, b, p REFERENCES p DEFERRABLE INITIALLY DEFERRED);
                    CREATE INDEX h ON t(b); $index");
                echo "$mode, $key, $name, foreign keys $foreign:";
                $insert = $db->prepare('INSERT INTO t(a, b, p) VALUES(CAST(? AS INTEGER), ?, ?)');
                $steps = [
                    fn () => $db->exec('BEGIN'),
                    fn () => $insert->execute([1, 'one', null]),
                    fn () => $insert->execute([PHP_INT_MIN, 'two', 77]),
                    fn () => $db->exec("INSERT INTO t(a, b, p) VALUES(-9223372036854775807 - 1, 'three', 78)"),
                    fn () => $insert->execute([4, 'four', null]),
                    fn () => $db->exec('COMMIT'),
                ];
                foreach ($steps as $step) {
                    try {
                        $step();
                        echo ' ok';
                    } catch (PDOException $e) {
                        echo ' "', $e->errorInfo[2], '"';
                    }
                }
                unset($insert, $db, $steps, $step);
                $db = new PDO("sqlite:$file");
                echo ' -> ', $db->query("SELECT group_concat(id || ' ' || b, ', ') FROM t")->fetchColumn();
                echo ', ', $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
                unset($db);
            }
        }
    }
}
array_map(unlink(...), glob("$file*"));
