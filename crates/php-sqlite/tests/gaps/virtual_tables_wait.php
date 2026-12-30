<?php // How long CREATE, RENAME and DROP of virtual tables wait for a file that somebody else has locked, in a transaction and as the first of one.
$run = function (PDO $db, string $sql): string {
    $start = microtime(true);
    try {
        $db->exec($sql);
        $told = 'ok';
    } catch (PDOException $e) {
        $told = $e->errorInfo[1] . ' ' . $e->errorInfo[2];
    }
    return $told . (microtime(true) - $start > 0.25 ? ', waited' : '');
};
$ways = ['alone' => [], 'savepoint' => ['SAVEPOINT a'], 'transaction' => ['BEGIN'], 'read before' => ['BEGIN', 'SELECT count(*) FROM t; SELECT count(*) FROM o.t']];
$changes = fn(string $db) => ["CREATE VIRTUAL TABLE $db.n USING rtree(id, x0, x1)", "CREATE VIRTUAL TABLE IF NOT EXISTS $db.r USING rtree(id, x0, x1)", "ALTER TABLE $db.r RENAME TO s", "DROP TABLE $db.r", "DROP TABLE $db.f"];
$files = ['main' => "$argv[1]/m.db", 'o' => "$argv[1]/o.db"];
foreach (['delete', 'wal'] as $mode) {
    $others = [];
    foreach ($files as $name => $file) {
        $others[$name] = new PDO("sqlite:$file");
        $others[$name]->query("PRAGMA journal_mode = $mode")->fetchAll();
        $others[$name]->exec('CREATE TABLE t(a); CREATE VIRTUAL TABLE r USING rtree(id, x0, x1); CREATE VIRTUAL TABLE f USING fts5(x)');
    }
    foreach ($others as $name => $other) {
        foreach ($ways as $way => $before) {
            echo "$mode, $name is locked, $way\n";
            foreach ($changes($name) as $change) {
                $db = new PDO("sqlite:$files[main]");
                $db->exec("ATTACH '$files[o]' AS o");
                $db->exec('PRAGMA busy_timeout = 300');
                $db->query('SELECT * FROM t, o.t, r, o.r')->fetchAll();
                $other->exec('BEGIN IMMEDIATE');
                foreach ($before as $sql) {
                    $db->exec($sql);
                }
                echo "  $change: ", $run($db, $change), "\n";
                $other->exec('ROLLBACK');
                $db = null;
            }
        }
    }
    // One that reads a table for the first time does so before it writes.
    foreach (['main' => 'r', 'o' => 'o.r'] as $name => $table) {
        foreach (['', 'SELECT * FROM t', "SELECT * FROM $table", "INSERT INTO $table VALUES(NULL, 2, 3)", "DELETE FROM $table", "SELECT * FROM $name.f", "INSERT INTO $name.f VALUES(1)", "PRAGMA $name.table_info(r)", "PRAGMA $name.table_xinfo('F')", "DROP TABLE $table"] as $before) {
            echo "$mode, $name is locked, after '$before'\n";
            foreach ($changes($name) as $change) {
                $db = new PDO("sqlite:$files[main]");
                $db->exec("ATTACH '$files[o]' AS o");
                $db->exec('PRAGMA busy_timeout = 300');
                if (preg_match('/^(SELECT|PRAGMA)/', $before)) {
                    $db->query($before)->fetchAll();
                } elseif (!str_starts_with($before, 'DROP')) {
                    $db->exec($before ?: ';');
                }
                $others[$name]->exec('BEGIN IMMEDIATE');
                $db->exec('SAVEPOINT a');
                if (str_starts_with($before, 'DROP')) {
                    $run($db, $before);
                }
                echo "  $change: ", $run($db, $change), "\n";
                $others[$name]->exec('ROLLBACK');
                $db = null;
            }
            $others[$name]->exec('DELETE FROM r');
        }
    }
    $others = $other = null;
    array_map(unlink(...), glob("$argv[1]/*.db*"));
}
