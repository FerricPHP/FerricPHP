<?php
// UPDATE ... FROM and UPDATE and DELETE with LIMIT, on tables WITHOUT ROWID
// that this process made.
$db = new SQLite3($argv[1] . '/made.db');
$db->enableExceptions(true);
$db->exec("ATTACH '{$argv[1]}/other.db' AS \"the other\"");

function run(SQLite3 $db, string $sql, string $table = ''): void
{
    echo $sql, "\n";
    try {
        $rows = $db->query($sql);
        $all = [];
        while ($rows->numColumns() && $row = $rows->fetchArray(SQLITE3_NUM)) {
            $all[] = json_encode($row);
        }
        echo '  ', $db->changes(), ' changed ', implode(' ', $all), "\n";
    } catch (Exception $e) {
        echo '  ', $e->getMessage(), "\n";
    }
    if ($table !== '') {
        for ($rows = $db->query("SELECT * FROM $table ORDER BY 1, 2"), $all = []; $row = $rows->fetchArray(SQLITE3_NUM);) {
            $all[] = json_encode($row);
        }
        echo '  ', implode(' ', $all), "\n";
    }
}

$db->exec("
    CREATE TABLE one(k TEXT PRIMARY KEY, v, w UNIQUE) WITHOUT ROWID;
    CREATE TABLE two(v, \"the key\" INTEGER, k TEXT COLLATE NOCASE, PRIMARY KEY(k DESC, \"the key\")) WITHOUT ROWID;
    CREATE TABLE \"the other\".three(k INTEGER PRIMARY KEY, v) WITHOUT ROWID;
    CREATE TABLE src(k, v);
    INSERT INTO one VALUES ('a', 1, 'x'), ('b', 2, 'y'), ('c', 3, 'z'), ('d', 4, NULL);
    INSERT INTO two VALUES (1, 1, 'a'), (2, 2, 'A'), (3, 1, 'B'), (4, 1, 'c');
    INSERT INTO three VALUES (3, 'c'), (1, 'a'), (2, 'b');
    INSERT INTO src VALUES ('b', 20), ('A', 10), ('b', 21), ('q', 5);
");
run($db, 'UPDATE one SET v = src.v + one.v FROM src WHERE src.k = one.k', 'one');
run($db, 'UPDATE two AS t SET v = s.v FROM src AS s WHERE t.k = s.k AND "the key" = 1 RETURNING k, v', 'two');
run($db, "WITH s(k, n) AS (VALUES ('c', 'cc'), ('d', 'dd')) UPDATE one SET k = s.n FROM s WHERE s.k = one.k", 'one');
run($db, "UPDATE one SET w = 'x' FROM src WHERE one.k = src.k", 'one');
run($db, "UPDATE OR REPLACE one SET w = 'x' FROM src WHERE one.k = src.k", 'one');
run($db, 'UPDATE two SET v = -v ORDER BY v DESC LIMIT 2', 'two');
run($db, 'DELETE FROM two WHERE v < 0 RETURNING k, v ORDER BY k, "the key" LIMIT 1 OFFSET 1', 'two');
run($db, 'DELETE FROM one ORDER BY v DESC LIMIT 1', 'one');
run($db, 'UPDATE "the other".three SET v = v || k ORDER BY k DESC LIMIT 1', 'three');
run($db, 'DELETE FROM three LIMIT 1', 'three');
run($db, 'DELETE FROM three LIMIT 0', 'three');
$some = $db->prepare('DELETE FROM two WHERE k <> ? ORDER BY v LIMIT ?');
$some->bindValue(1, 'c');
$some->bindValue(2, 1, SQLITE3_INTEGER);
$some->execute();
run($db, 'SELECT count(*) FROM two', 'two');
run($db, 'PRAGMA integrity_check');
