<?php
// A query that is open while other statements of its connection begin and end:
// it keeps its rows, and the transaction it stands beside keeps what it wrote.

error_reporting(E_ALL & ~E_DEPRECATED);
$dir = $argv[1];

function database(string $file, string $mode, string $more): PDO
{
    $db = new PDO('sqlite:' . $file);
    if ($file !== ':memory:') {
        $db->query("PRAGMA journal_mode = $mode")->fetchAll();
    }
    $db->exec("CREATE TABLE a(id INTEGER PRIMARY KEY, n TEXT); CREATE TABLE b(v)");
    $db->exec("INSERT INTO a(n) VALUES('p'), ('q'), ('r'), ('s'), ('t')");
    $db->exec($more);
    return $db;
}

/** What is left of a query, `$beside` called after each of its rows. */
function rows(PDOStatement $query, callable $beside): string
{
    $rows = '';
    while ($row = $query->fetch(PDO::FETCH_NUM)) {
        $rows .= $row[1];
        $beside($row[0]);
    }
    return $rows;
}

/** A write of another process, and what it says. */
function elsewhere(string $file, string $sql): string
{
    $code = '$d = new SQLite3($argv[1]); echo @$d->exec($argv[2]) ? "written" : $d->lastErrorMsg();';
    $php = escapeshellarg(PHP_BINARY) . ' -d memory_limit=1G -r ' . escapeshellarg($code);
    return (string)exec("$php -- " . escapeshellarg($file) . ' ' . escapeshellarg($sql));
}

$additions = [
    'nothing' => 'SELECT 1',
    'temporary table' => 'CREATE TEMP TABLE t(v)',
    'temporary table, dropped' => 'CREATE TEMP TABLE t(v); DROP TABLE t',
    'attached memory' => "ATTACH ':memory:' AS o; CREATE TABLE o.t(v)",
    'attached file' => "ATTACH '$dir/other.db' AS o; CREATE TABLE IF NOT EXISTS o.t(v)",
];

$cases = [
    'another query' => fn(PDO $db) => rows($db->query('SELECT id, n FROM a'), function () use ($db) {
        $db->query('SELECT n FROM a ORDER BY id DESC')->fetch();
    }),
    'another query, to its end' => fn(PDO $db) => rows($db->query('SELECT id, n FROM a'), function () use ($db) {
        $db->query('SELECT n FROM a ORDER BY id DESC')->fetchAll();
    }),
    'a prepared query' => function (PDO $db) {
        $one = $db->prepare('SELECT n FROM a WHERE id = ?');
        $found = '';
        $rows = rows($db->query('SELECT id, n FROM a'), function ($id) use ($one, &$found) {
            $one->execute([$id]);
            $found .= $one->fetchColumn();
            $one->closeCursor();
        });
        return "$rows $found";
    },
    'a query and a write' => fn(PDO $db) => rows($db->query('SELECT id, n FROM a'), function ($id) use ($db) {
        $db->query('SELECT n FROM a')->fetch();
        $db->exec("INSERT INTO b VALUES($id)");
    }),
    'a new table and a prepared query' => function (PDO $db) {
        $one = $db->prepare('SELECT n FROM a WHERE id = ?');
        return rows($db->query('SELECT id, n FROM a'), function ($id) use ($db, $one) {
            $db->exec("CREATE TABLE c$id(v)");
            $one->execute([$id]);
            $one->closeCursor();
        });
    },
    'a new table and a prepared write' => function (PDO $db) {
        $one = $db->prepare('INSERT INTO b VALUES(?)');
        return rows($db->query('SELECT id, n FROM a'), function ($id) use ($db, $one) {
            $db->exec("CREATE TABLE c$id(v)");
            $one->execute([$id]);
        });
    },
    'the first of two ends' => function (PDO $db) {
        $first = $db->query('SELECT id, n FROM a');
        $first->fetch();
        $second = $db->query('SELECT id, n FROM a ORDER BY id DESC');
        $second->fetch();
        $first = null;
        $db->query('SELECT n FROM a')->fetch();
        return rows($second, fn() => null);
    },
    'a query whose function writes' => function (PDO $db) {
        $db->sqliteCreateFunction('noted', function ($id) use ($db) {
            $db->query('SELECT n FROM a')->fetch();
            return $db->exec("INSERT INTO b VALUES($id)");
        });
        return rows($db->query('SELECT id, n FROM a'), function ($id) use ($db) {
            $db->query("SELECT noted(id) FROM a WHERE id >= $id")->fetchAll();
        });
    },
    'a query in a function of the first' => function (PDO $db) {
        $db->sqliteCreateFunction('other', function ($id) use ($db) {
            $db->query('SELECT n FROM a ORDER BY id DESC')->fetch();
            return $db->query("SELECT n FROM a WHERE id = $id")->fetchColumn();
        });
        return rows($db->query('SELECT id, other(id) FROM a ORDER BY +id'), fn() => null)
            . rows($db->query('SELECT id, other(id) FROM a'), fn() => null);
    },
    'a transaction, the query fails in it' => function (PDO $db) {
        $db->sqliteCreateFunction('three', fn($id) => $id < 3 ? $id : throw new Exception('three'));
        $query = $db->query('SELECT three(id), n FROM a');
        $query->fetch();
        $db->beginTransaction();
        $db->exec('INSERT INTO b VALUES(1)');
        try {
            $rows = rows($query, fn() => null);
        } catch (Exception $e) {
            $rows = $e->getMessage();
        }
        $db->exec('INSERT INTO b VALUES(2)');
        return $rows . ($db->commit() ? ', committed' : ', not committed');
    },
    'a transaction, the query ends in it' => function (PDO $db) {
        $query = $db->query('SELECT id, n FROM a');
        $query->fetch();
        $db->beginTransaction();
        $db->exec('INSERT INTO b VALUES(1)');
        $query = null;
        $db->exec('INSERT INTO b VALUES(2)');
        return $db->commit() ? 'committed' : 'not committed';
    },
    'a transaction taken back, the query ends in it' => function (PDO $db) {
        $query = $db->query('SELECT id, n FROM a');
        $query->fetch();
        $db->beginTransaction();
        $db->exec('INSERT INTO b VALUES(1)');
        $query->closeCursor();
        $db->exec('INSERT INTO b VALUES(2)');
        return $db->rollBack() ? 'taken back' : 'not taken back';
    },
    'a transaction that ends beside it' => function (PDO $db) {
        $db->beginTransaction();
        $db->exec('INSERT INTO b VALUES(1)');
        $query = $db->query('SELECT id, n FROM a');
        $query->fetch();
        $db->commit();
        $db->query('SELECT n FROM a')->fetch();
        return rows($query, fn() => null);
    },
];

$files = 0;
foreach (['memory', 'delete', 'wal'] as $mode) {
    foreach ($additions as $name => $more) {
        foreach ($cases as $case => $run) {
            $file = $mode === 'memory' ? ':memory:' : "$dir/" . ++$files . '.db';
            $db = database($file, $mode, $more);
            try {
                $said = $run($db);
            } catch (Exception $e) {
                $said = $e->getMessage();
            }
            // What another connection finds: nothing keeps an older state.
            $seen = $mode === 'memory' ? $db : new PDO("sqlite:$file");
            $db->exec('INSERT INTO b VALUES(0)');
            $count = $seen->query('SELECT count(*), (SELECT count(*) FROM a) FROM b')->fetch(PDO::FETCH_NUM);
            echo "$mode, $name, $case: $said; ", implode(' ', $count), "\n";
            $db = $seen = $e = null;
            array_map('unlink', glob("$file*"));
        }
    }
}

echo "\nAnother process writes in WAL mode\n";
foreach ($additions as $name => $more) {
    $pdo = database("$dir/one.db", 'wal', $more);
    $pdo = null;
    $db = new SQLite3("$dir/one.db");
    $db->exec(str_contains($more, 'TEMP') ? $more : 'SELECT 1');
    $query = $db->query('SELECT id, n FROM a');
    $rows = $query->fetchArray(SQLITE3_NUM)[1];
    $db->query('SELECT n FROM a')->fetchArray();
    echo "$name: ", elsewhere("$dir/one.db", "INSERT INTO a(n) VALUES('u')");
    // The state the open query reads is that of the connection.
    echo ', ', $db->querySingle('SELECT count(*) FROM a');
    while ($row = $query->fetchArray(SQLITE3_NUM)) {
        $rows .= $row[1];
    }
    $query->finalize();
    echo ", $rows, then ", $db->querySingle('SELECT count(*) FROM a'), "\n";
    $db->close();
    array_map('unlink', glob("$dir/one.db*"));
}
