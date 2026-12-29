<?php
// A file that SQLite made (php8.5), PRAGMA page_size = 512: keys with another of
// SQLite's own collations than their column, and two keys that differ only by it.
//   CREATE TABLE two(a PRIMARY KEY, b, UNIQUE(a COLLATE NOCASE));
//   CREATE TABLE mail(id INTEGER PRIMARY KEY, m UNIQUE, UNIQUE(m COLLATE NOCASE));
//   CREATE TABLE two_w(a PRIMARY KEY, b, UNIQUE(a COLLATE NOCASE)) WITHOUT ROWID;
//   CREATE TABLE w(a, n, PRIMARY KEY(a COLLATE NOCASE)) WITHOUT ROWID;
//   CREATE TABLE r(a TEXT COLLATE NOCASE, n INT, PRIMARY KEY(n, a COLLATE BINARY DESC)) WITHOUT ROWID;
//   CREATE INDEX wn ON w(n);
$file = $argv[1] . '/keys.db';
copy(__DIR__ . '/key_collations.db', $file);
$db = new SQLite3($file);
$db->enableExceptions(true);

function run(SQLite3 $db, string $sql): void
{
    echo $sql, "\n";
    try {
        for ($rows = $db->query($sql); $rows->numColumns() && $row = $rows->fetchArray(SQLITE3_NUM);) {
            echo '  ', json_encode($row), "\n";
        }
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
}

foreach (['two', 'mail', 'two_w', 'w', 'r'] as $table) {
    run($db, "SELECT * FROM $table");
}
$sql = [
    "INSERT INTO two VALUES('A', 4)", "INSERT INTO two VALUES('a', 4)", "INSERT OR REPLACE INTO two VALUES('A', 4)",
    "UPDATE mail SET m = 'c' WHERE m = 'a'", "UPDATE mail SET m = 'c' WHERE m = 'C'", "SELECT id FROM mail WHERE m = 'C' COLLATE NOCASE",
    "INSERT INTO two_w VALUES('A', 4)", "INSERT INTO two_w VALUES('A', 4) ON CONFLICT DO UPDATE SET b = b + 10", "DELETE FROM two_w WHERE a = 'C'",
    "INSERT INTO w VALUES('A', 4)", "INSERT INTO w VALUES('A', 4) ON CONFLICT DO UPDATE SET a = excluded.a", "UPDATE w SET n = 9 WHERE a = 'c'",
    "UPDATE w SET a = 'c' WHERE a = 'C'", "DELETE FROM w WHERE a = 'b' COLLATE NOCASE", "SELECT a FROM w WHERE n > 1 ORDER BY n",
    "INSERT INTO r VALUES('A', 1)", "INSERT INTO r VALUES('a', 1)", "SELECT a FROM r WHERE n = 1 AND a = 'B'", "DELETE FROM r WHERE a = 'b' AND n = 1",
    'CREATE TABLE new(a, b, UNIQUE(a), UNIQUE(a COLLATE NOCASE), PRIMARY KEY(b COLLATE NOCASE)) WITHOUT ROWID',
    "INSERT INTO new VALUES('x', 'k'), ('y', 'L')", "INSERT INTO new VALUES('X', 'm')", "INSERT INTO new VALUES('z', 'K')",
];
foreach ($sql as $one) {
    run($db, $one);
}
$db->close();
$db = new SQLite3($file);
$db->enableExceptions(true);
foreach (['two', 'mail', 'two_w', 'w', 'r', 'new'] as $table) {
    run($db, "SELECT * FROM $table");
}
run($db, "SELECT name FROM sqlite_schema WHERE type = 'index' ORDER BY name");
run($db, 'PRAGMA integrity_check');
