<?php
// ALTER TABLE in a transaction, in a database with collations of the
// application: the texts, the comparisons and the indexes keep them, before
// COMMIT and after, and ROLLBACK brings back what there was.
$changes = [
    'add' => ['ALTER TABLE t ADD "z" VARCHAR(12) NULL DEFAULT NULL', 't', 'a'],
    'rename' => ['ALTER TABLE t RENAME TO t2', 't2', 'a'],
    'column' => ['ALTER TABLE t RENAME COLUMN a TO aa', 't', 'aa'],
    'drop' => ['ALTER TABLE t DROP COLUMN c', 't', 'a'],
];
function tries(PDO $db, string $table, string $column): void
{
    foreach ([
        "INSERT INTO $table($column) VALUES ('A')",
        "SELECT id FROM $table WHERE $column = 'b'",
        "SELECT id FROM $table WHERE b >= 'm' ORDER BY b",
    ] as $sql) {
        try {
            echo '  ', json_encode($db->query($sql)->fetchAll(PDO::FETCH_COLUMN)), "\n";
        } catch (PDOException $e) {
            echo '  ', $e->getMessage(), "\n";
        }
    }
}
foreach ($changes as $name => [$sql, $table, $column]) {
    foreach (['COMMIT', 'ROLLBACK', 'ROLLBACK TO s'] as $end) {
        echo "$name, $end\n";
        $db = new Pdo\Sqlite('sqlite::memory:');
        $db->createCollation('ci', 'strcasecmp');
        $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT COLLATE ci UNIQUE, b TEXT COLLATE ci, c TEXT COLLATE ci)');
        $db->exec('CREATE INDEX i ON t(b)');
        $db->exec("INSERT INTO t(a, b, c) VALUES ('a', 'M', 1), ('B', 'n', 2)");
        $db->exec('BEGIN');
        $db->exec('SAVEPOINT s');
        $db->exec($sql);
        tries($db, $table, $column);
        $db->exec($end);
        tries($db, ...($end === 'COMMIT' ? [$table, $column] : ['t', 'a']));
        foreach ($db->query('SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name') as [$text]) {
            echo "  $text\n";
        }
        echo '  ', $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";
    }
}
