<?php
// What a query has left after each of its rows when something is rolled back
// then. A rollback of the schema ends it only if it comes to a table again.
$dir = $argv[1];
// Written by SQLite 3.46, for the tables WITHOUT ROWID.
$made = <<<'DB'
7VfNaxNBFJ+3M7vJppQ9FFl6G1EkC6EgolJRMKZLujQmdruhrSBh8yGEpk3a3XzeCh49+Ef5b3jwIlhQES2I9eCb2YDZIniV7f7Y
eW/eMPP247G/38zOdqUbdvjL/smhH/I7RCEA5DHnhJBlbEvkDzLY2EIM5N9YJmuzY1VMhgsRL0Uuxf+BrCqKzOA9gR/wFT5iJ0Wy
oDFGwFBnGhVemagKI7ox1UCEdCLqT+EzgZ/wHV2KRINRSowZU9BOGaCV9Qf4RfBKccWggKLn0vpfWVCqy/oz+CD4/xt8wk6KRG4C
DB3aVEWnt2TQVGTg56T+fyFwAefoUiQbKsVN30xYZcqojvoPr4hK3hF4C69hHXzsHpKbCXnb52rGNAw4vRH6zV5nMNBKrl30bO4V
n1RsPsgfcM/e8wq8V+AjXtq0S1s8P+IP+bpV4M9c52nR3edb9n7+AKdYFt91vM1a3eNubdfZuEU1kfuRTB0ELJY6yE94veps123r
OtPMuwaQ7lG7MwmOe3jabvjDsC/jRtC4HYjjcVY87j1FpnwhUw6HNJZyiCmdqmeXbXfx2Qp8aj0Aua4j14WhElsX5rvtvy/0C7xp
Rfx/Nv//sZMisXt/Q2+r1ICWImyTigF/of5nWP/z9Dslt/660ZbM35Iq0BQDfnT+Nwm8gTK6FBHWspp5bQVKkqXDcX+ELTfnVae6
Ye9xMchrVeHzI6uc0cyVFRhHFDzu46XHaRinRXITJ+HRJVk50jLm6iqc3o90JTzptsLIZuIKI8cw5ZzahYLJ7NUatnqlcknBUL52
PNcpodrF7vcb
DB;
$queries = [
    'SELECT id, a FROM t',
    'SELECT b, count(*) FROM t GROUP BY b',
    "SELECT b, group_concat(a, '-') || upper(b), CASE WHEN b = 'x' THEN 1 ELSE coalesce(NULL, 2) END FROM t GROUP BY b HAVING count(*) > 0",
    'SELECT b, sum(a) AS s FROM t GROUP BY b ORDER BY s DESC LIMIT 3',
    'SELECT u.y, count(DISTINCT a) FROM u JOIN t ON t.b = u.y GROUP BY u.y',
    'SELECT id, upper(b), a BETWEEN 2 AND 4, a IN (1, 2) FROM t ORDER BY b, id',
    'SELECT id FROM t ORDER BY b, id LIMIT 4',
    "SELECT id, b || 'q' FROM t ORDER BY b || id LIMIT 3 OFFSET 1",
    'SELECT b FROM t UNION SELECT y FROM u',
    'SELECT b FROM t INTERSECT SELECT y FROM u',
    'SELECT id FROM t EXCEPT SELECT x + 1 FROM u',
    'SELECT id FROM t UNION ALL SELECT x FROM u',
    'SELECT y, count(*) FROM u GROUP BY y UNION ALL SELECT b, count(*) FROM t GROUP BY b',
    'SELECT * FROM (SELECT b, count(*) AS n FROM t GROUP BY b) WHERE n > 0',
    'SELECT * FROM (SELECT id, b FROM t ORDER BY b, id LIMIT 4)',
    'WITH m AS MATERIALIZED (SELECT id, b FROM t) SELECT * FROM m',
    'WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c WHERE n < 4) SELECT n FROM c',
    'SELECT id, sum(a) OVER (PARTITION BY b ORDER BY id) FROM t',
    "SELECT value FROM json_each('[1,2,3]')",
    'PRAGMA table_info(t)',
    'SELECT count(*) FROM t',
    'SELECT k, v FROM p',
    'SELECT v, count(*) FROM p GROUP BY v',
    'SELECT k FROM p ORDER BY v, k LIMIT 3',
    'SELECT DISTINCT v FROM p',
    'SELECT v FROM p UNION SELECT x FROM u',
    'SELECT v, count(*) FROM u, p GROUP BY v',
    'SELECT x FROM u WHERE x IN (SELECT v FROM p)',
    'SELECT k, row_number() OVER (ORDER BY v, k) FROM p',
    'SELECT k, v FROM strict',
    "SELECT k, v FROM two WHERE k > ''",
    'SELECT k, v FROM two ORDER BY k',
    'SELECT k FROM two WHERE v > 0 ORDER BY v',
    'SELECT v, count(*) FROM two GROUP BY v',
];
// After a rollback of the schema they go on here, SQLite ends some of them.
$go_on = [
    'SELECT y, count(*) FROM u GROUP BY y UNION ALL SELECT b, count(*) FROM t GROUP BY b',
    'SELECT x FROM u WHERE x IN (SELECT v FROM p)',
    'SELECT k, v FROM two ORDER BY k',
    'SELECT k FROM two WHERE v > 0 ORDER BY v',
    'SELECT v, count(*) FROM two GROUP BY v',
];
$ways = [
    'BEGIN; CREATE TABLE n(x); ROLLBACK',
    'SAVEPOINT a; CREATE TABLE n(x); ROLLBACK TO a; RELEASE a',
    'BEGIN; CREATE TABLE n(x); INSERT OR ROLLBACK INTO s VALUES(1)',
    'CREATE TABLE n AS SELECT refuse(x) FROM u',
    'BEGIN; INSERT INTO s VALUES(9); ROLLBACK',
    'INSERT INTO s VALUES(9), (1)',
    'INSERT INTO s VALUES(1)',
];
$n = 0;
foreach ($queries as $query) {
    echo "$query\n";
    $seen = [];
    foreach (in_array($query, $go_on) ? array_slice($ways, 3) : $ways as $way) {
        for ($at = 1, $left = []; ; $at++) {
            $file = "$dir/" . ++$n . '.db';
            file_put_contents($file, gzinflate(base64_decode($made)));
            $db = new Pdo\Sqlite("sqlite:$file");
            $db->createFunction('refuse', fn($x) => $x > 1 ? throw new RuntimeException('refused') : $x);
            $rows = $db->query($query, PDO::FETCH_NUM);
            for ($i = 0; $i < $at && $row = $rows->fetch(); $i++);
            if ($i < $at) {
                break;
            }
            foreach (explode('; ', $way) as $sql) {
                try {
                    $db->exec($sql);
                } catch (Exception) {
                }
            }
            $more = [];
            try {
                while ($row = $rows->fetch()) {
                    $more[] = implode('/', array_map(fn($v) => $v ?? 'NULL', $row));
                }
            } catch (PDOException $e) {
                $more[] = $e->errorInfo[1] . ' ' . $e->errorInfo[2];
            }
            $left[] = implode(' ', $more) ?: '-';
        }
        $seen[implode(', ', $left)][] = $way;
    }
    foreach ($seen as $left => $ways_there) {
        echo '   ', implode("\n   ", $ways_there), "\n      $left\n";
    }
}

echo "a table made in the transaction\n";
$db = new PDO('sqlite::memory:');
$db->exec('CREATE TABLE a(x); INSERT INTO a VALUES(1), (2), (3)');
foreach (['SELECT x FROM b', 'SELECT a.x, b.x FROM a, b', 'SELECT x, count(*) FROM b GROUP BY x', 'SELECT x FROM a'] as $query) {
    foreach (['ROLLBACK', 'INSERT OR ROLLBACK INTO b VALUES(8), (1)'] as $way) {
        $db->exec('BEGIN; CREATE TABLE b(x UNIQUE); INSERT INTO b VALUES(1), (2), (3)');
        $rows = $db->query($query);
        $rows->fetch();
        try {
            $db->exec($way);
        } catch (PDOException) {
        }
        try {
            $left = count($rows->fetchAll()) . ' more';
        } catch (PDOException $e) {
            $left = $e->errorInfo[2];
        }
        echo "$query, $way: $left\n";
        $rows = null;
    }
}

echo "an R*Tree\n";
$db->exec('CREATE VIRTUAL TABLE r USING rtree(id, a, b); INSERT INTO r VALUES(1, 1, 2), (2, 2, 3), (3, 3, 4)');
foreach (['BEGIN; CREATE TABLE n(x); ROLLBACK', 'BEGIN; DELETE FROM a; ROLLBACK', 'INSERT INTO a SELECT 1 FROM missing'] as $way) {
    $rows = $db->query('SELECT id FROM r', PDO::FETCH_COLUMN, 0);
    echo $rows->fetch();
    try {
        $db->exec($way);
    } catch (PDOException) {
    }
    echo ' ', implode(' ', $rows->fetchAll()), ", $way\n";
}
