<?php
// A query that is open while its connection writes more than the 1,000 pages
// after which the engine copies its log into the database by itself: the query
// keeps its rows, and the connection sees what others write.

error_reporting(E_ALL & ~E_DEPRECATED);
$dir = $argv[1];

function database(string $file, string $mode): PDO
{
    $db = new PDO('sqlite:' . $file, null, null, [PDO::ATTR_TIMEOUT => 0]);
    if ($file !== ':memory:') {
        $db->query("PRAGMA journal_mode = $mode")->fetchAll();
    }
    $db->exec("CREATE TABLE a(id INTEGER PRIMARY KEY, n); CREATE TABLE b(v)");
    $db->exec("INSERT INTO a(n) VALUES('p'), ('q'), ('r'), ('s'), ('t')");
    $db->exec("CREATE TEMP TABLE ta AS SELECT * FROM a; CREATE TEMP TABLE tb(v)");
    $db->exec("ATTACH '" . ($file === ':memory:' ? $file : "$file-2") . "' AS o");
    $db->exec("CREATE TABLE o.oa AS SELECT * FROM a; CREATE TABLE o.ob(v)");
    return $db;
}

$writes = [
    'one large row' => function (PDO $db, string $to) {
        $db->exec("INSERT INTO $to VALUES(zeroblob(2000000))");
    },
    'a transaction of 1200 rows' => function (PDO $db, string $to) {
        $db->beginTransaction();
        $db->exec("INSERT INTO $to WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 1200)
            SELECT zeroblob(3000) FROM c");
        $db->commit();
    },
    'a prepared statement, 40 times' => function (PDO $db, string $to) {
        $insert = $db->prepare("INSERT INTO $to VALUES(zeroblob(?))");
        for ($i = 0; $i < 40; $i++) {
            $insert->execute([40000 + $i]);
        }
    },
    'rows that stay in spite of an error' => function (PDO $db, string $to) {
        $db->exec("CREATE UNIQUE INDEX IF NOT EXISTS " . strtr($to, ['b' => 'bu', 'ob' => 'o.obu', 'tb' => 'tbu'])
            . " ON $to(v) WHERE typeof(v) = 'integer'");
        try {
            $db->exec("INSERT OR FAIL INTO $to VALUES(zeroblob(2000000)), (1), (1)");
        } catch (PDOException $e) {
            $db->exec("DELETE FROM $to WHERE v = 1");
        }
    },
    'rows given back' => function (PDO $db, string $to) {
        $db->query("INSERT INTO $to VALUES(zeroblob(2000000)) RETURNING length(v)")->fetchAll();
    },
];

$files = 0;
foreach (['memory', 'delete', 'wal'] as $mode) {
    foreach (['a' => 'b', 'ta' => 'tb', 'oa' => 'ob', 'a, oa' => 'ob', 'a, ta' => 'b'] as $from => $to) {
        foreach ($writes as $name => $write) {
            $file = $mode === 'memory' ? ':memory:' : "$dir/" . ++$files . '.db';
            $db = database($file, $mode);
            $rows = '';
            $first = strtok($from, ',');
            $all = "SELECT $first.id, $first.n FROM $first";
            $query = str_contains($from, ',') ? "SELECT x.id, y.n FROM $first x JOIN " . strtok(', ') . ' y ON y.id = x.id' : $all;
            foreach ($db->query($query) as $row) {
                $rows .= $row[1];
                $write($db, $to);
                $rows .= $db->query("SELECT count(*) FROM $first")->fetchColumn();
            }
            $sum = $db->query("SELECT count(*), sum(length(v)) FROM $to")->fetch(PDO::FETCH_NUM);
            echo "$mode, $from, $to, $name: $rows; ", implode(' ', $sum), "\n";
            $db = null;
            if ($mode !== 'memory') {
                $db = new SQLite3($file);
                echo $db->querySingle('PRAGMA integrity_check') === 'ok' ? '' : "damaged\n";
                $db->close();
                array_map('unlink', glob("$file*"));
            }
        }
    }
}

echo "\nThe rows change that the query reads\n";
foreach (['UPDATE a SET n = zeroblob(2000000) WHERE id = 1', 'UPDATE a SET n = n || id', 'DELETE FROM a WHERE id = 5'] as $sql) {
    $db = database(':memory:', '');
    $rows = '';
    foreach ($db->query('SELECT id, n FROM a') as $row) {
        $rows .= $row[0] . strlen($row[1]) . ' ';
        $db->exec('INSERT INTO b VALUES(zeroblob(2000000))');
        $db->exec($sql);
    }
    echo "$sql: $rows\n";
}

echo "\nTwo connections in WAL mode\n";
$db = new SQLite3("$dir/two.db");
$db->querySingle('PRAGMA journal_mode = wal');
$db->exec("CREATE TABLE a(id INTEGER PRIMARY KEY, n); CREATE TABLE b(v)");
$db->exec("INSERT INTO a(n) VALUES('p'), ('q'), ('r'), ('s'), ('t')");
$other = new SQLite3("$dir/two.db");
for ($i = 0; $i < 6; $i++) {
    $db->exec('INSERT INTO b VALUES(zeroblob(2000000))');
    echo $other->querySingle('SELECT count(*) FROM b'), ' ';
    $other->exec("UPDATE a SET n = n || $i");
    echo $db->querySingle('SELECT group_concat(n) FROM a'), ' ';
    $other->exec('INSERT INTO b VALUES(zeroblob(2000000))');
    echo $db->querySingle('SELECT count(*) FROM b'), ' ';
    $db->exec("UPDATE a SET n = n || '-'");
    echo $other->querySingle('SELECT group_concat(n) FROM a'), "\n";
}
echo $db->querySingle('PRAGMA integrity_check'), "\n";
