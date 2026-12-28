<?php
// A query that is read goes on with all of its rows when another statement of
// the connection fails or is rolled back, in every way there is; where SQLite
// ends it, it does so with an error.
$dir = $argv[1];
const SETUP = "CREATE TABLE t(id INTEGER PRIMARY KEY, a UNIQUE, b NOT NULL DEFAULT 0, c CHECK (c < 100));
    CREATE INDEX tb ON t(b) WHERE b >= 0;
    CREATE TABLE seen(x UNIQUE); CREATE TABLE log(m); CREATE TABLE par(id INTEGER PRIMARY KEY);
    CREATE TABLE pair(k TEXT PRIMARY KEY, v) WITHOUT ROWID;
    CREATE TABLE ch(p REFERENCES par(id)); CREATE TABLE late(p REFERENCES par(id) DEFERRABLE INITIALLY DEFERRED);
    CREATE TABLE ra(x); CREATE TRIGGER ta BEFORE INSERT ON ra BEGIN INSERT INTO log VALUES('ra'); SELECT RAISE(ABORT, 'aborted') WHERE new.x > 2; END;
    CREATE TABLE rf(x); CREATE TRIGGER tf AFTER INSERT ON rf BEGIN INSERT INTO log VALUES('rf'); SELECT RAISE(FAIL, 'failed') WHERE new.x > 2; END;
    CREATE TABLE rr(x); CREATE TRIGGER tr BEFORE INSERT ON rr BEGIN INSERT INTO log VALUES('rr'); SELECT RAISE(ROLLBACK, 'rolled') WHERE new.x > 2; END;
    CREATE TRIGGER tu AFTER UPDATE ON t WHEN new.b > 900 BEGIN INSERT INTO log VALUES('tu'); END;
    INSERT INTO seen VALUES(1), (4); INSERT INTO par VALUES(1), (2), (3), (4);
    INSERT INTO t(id, a, c) VALUES(1, 1, 1), (2, 2, 2), (3, 3, 3), (4, 4, 4), (5, 5, 5), (6, 6, 6);
    INSERT INTO pair VALUES('a', 1), ('b', 2), ('c', 3), ('d', 4), ('e', 5), ('f', 6); PRAGMA foreign_keys = ON; PRAGMA synchronous = OFF";
$ways = [
    'unique' => 'INSERT INTO seen VALUES(%d)',
    'unique, second row' => 'INSERT INTO seen VALUES(%d + 10), (%1$d)',
    'not null' => 'UPDATE t SET b = NULLIF(%d, 4) WHERE id = %1$d',
    'check' => 'UPDATE t SET c = %d * 30 WHERE id >= %1$d',
    'its own table' => 'UPDATE t SET a = a + 1 WHERE id = %d',
    'its own table, new rows' => 'INSERT INTO t(id, a) SELECT id + 50, a + %d FROM t WHERE id > 3',
    'key' => 'INSERT INTO ch VALUES(%d)',
    'key, deferred' => 'INSERT INTO late VALUES(%d)',
    'key, delete' => 'INSERT INTO ch VALUES(2); DELETE FROM par WHERE id = %d',
    'raise abort' => 'INSERT INTO ra VALUES(%d)',
    'raise fail' => 'INSERT INTO rf VALUES(%d)',
    'raise rollback' => 'INSERT INTO rr VALUES(%d)',
    'or rollback' => 'INSERT OR ROLLBACK INTO seen VALUES(%d + 20), (%1$d)',
    'or fail' => 'INSERT OR FAIL INTO seen VALUES(%d + 20), (%1$d)',
    'or replace' => 'INSERT OR REPLACE INTO t(id, a) VALUES(%d, %1$d + 1)',
    'function' => 'INSERT INTO log SELECT refuse(id + %d) FROM t',
    'function, update' => 'UPDATE t SET b = refuse(id + %d)',
    'rows ahead gone' => 'DELETE FROM t WHERE id = %d + 1; INSERT INTO seen VALUES(%1$d)',
    'its rows gone' => 'DELETE FROM t WHERE id = %d; INSERT INTO seen VALUES(%1$d + 1), (4)',
    'its rows changed' => 'UPDATE t SET b = b + 1000 WHERE id = %d; INSERT INTO seen VALUES(%1$d + 1), (4)',
    'rollback' => 'BEGIN; UPDATE t SET b = b + 1 WHERE id > %d; ROLLBACK',
    'rollback, moved' => 'BEGIN; DELETE FROM t WHERE id <= %d; INSERT INTO t(id, a) VALUES(70 + %1$d, 70 + %1$d); ROLLBACK',
    'rollback of nothing' => 'BEGIN; ROLLBACK',
    'rollback after a change' => 'DELETE FROM t WHERE id = %d; BEGIN; UPDATE t SET a = a + 100; ROLLBACK',
    'rollback to' => 'SAVEPOINT s; DELETE FROM t WHERE id = %d + 1; ROLLBACK TO s; RELEASE s',
    'rollback of the schema' => 'BEGIN; CREATE TABLE new%d(x); ROLLBACK',
    'rollback of the schema to' => 'SAVEPOINT s; CREATE TABLE new%d(x); ROLLBACK TO s; RELEASE s',
    'refused commit' => 'BEGIN; INSERT INTO late VALUES(8); COMMIT; ROLLBACK',
    'create as' => 'CREATE TABLE new%d AS SELECT refuse(id + 2) FROM t',
    'create index' => 'INSERT INTO log VALUES(%d), (%1$d); CREATE UNIQUE INDEX i%1$d ON log(m)',
    'savepoint' => 'SAVEPOINT s; INSERT INTO log VALUES(%d); INSERT INTO seen VALUES(%1$d), (4); RELEASE s',
    'rollback to, nothing written' => 'SAVEPOINT s; SELECT %d; ROLLBACK TO s; ROLLBACK TO SAVEPOINT s; RELEASE s',
    'unknown savepoint' => 'ROLLBACK TO nix%d',
    'a query fails' => 'SELECT refuse(id + %d) FROM t',
    'drop' => 'DROP TABLE t; DROP INDEX tb; SELECT %d',
    'checkpoint' => 'PRAGMA wal_checkpoint; PRAGMA main.wal_checkpoint(TRUNCATE); SELECT %d',
    'vacuum' => 'VACUUM; SELECT %d',
    'returning' => 'UPDATE t SET a = a + 1 WHERE id >= %d RETURNING id',
];
$queries = [
    'SELECT id, a, b FROM t',
    'SELECT a FROM t WHERE a > 0 ORDER BY a',
    'SELECT b, id FROM t WHERE b >= 0 ORDER BY b',
    'SELECT id, b FROM t ORDER BY b + 0, id DESC',
    'SELECT t.id, par.id FROM t NOT INDEXED LEFT JOIN par ON par.id = t.id',
    'SELECT k, v FROM pair',
];

/** Both extensions by the same methods. */
abstract class Db
{
    abstract public function exec(string $sql): void;
    abstract public function rows(string $sql): Generator;
    abstract public function changes(): int;
}

final class WithPdo extends Db
{
    public Pdo\Sqlite $db;

    public function __construct(string $file, private bool $foreach)
    {
        $this->db = new Pdo\Sqlite("sqlite:$file");
        $this->db->createFunction('refuse', refuse(...));
    }

    public function exec(string $sql): void
    {
        $this->db->exec($sql);
    }

    public function rows(string $sql): Generator
    {
        $query = $this->db->query($sql, PDO::FETCH_NUM);
        if ($this->foreach) {
            yield from $query;
        } else {
            while ($row = $query->fetch()) {
                yield $row;
            }
        }
    }

    public function changes(): int
    {
        return $this->db->query('SELECT changes()')->fetchColumn();
    }
}

final class WithSqlite3 extends Db
{
    public SQLite3 $db;

    public function __construct(string $file)
    {
        $this->db = new SQLite3($file);
        $this->db->enableExceptions(true);
        $this->db->createFunction('refuse', refuse(...));
    }

    public function exec(string $sql): void
    {
        $this->db->prepare($sql)->execute();
    }

    public function rows(string $sql): Generator
    {
        $query = $this->db->query($sql);
        while ($row = $query->fetchArray(SQLITE3_NUM)) {
            yield $row;
        }
    }

    public function changes(): int
    {
        return $this->db->changes();
    }
}

function refuse(int $x): int
{
    return $x === 5 ? throw new RuntimeException('refused') : $x;
}

function text(array $row): string
{
    return implode('/', array_map(fn($v) => $v ?? 'NULL', $row));
}

function left(Db $db): string
{
    $left = [];
    foreach (['t', 'seen', 'log', 'ch', 'late', 'par', 'rf'] as $table) {
        $left[] = "$table " . text(iterator_to_array($db->rows("SELECT count(*), total(rowid), (SELECT total(b) FROM t) FROM $table"), false)[0]);
    }
    return implode(', ', $left) . ', ' . text(iterator_to_array($db->rows('PRAGMA integrity_check'), false)[0]);
}

/** What a loop over $query sees that runs $way with the number of each row. */
function loop(Db $db, string $query, string $way, bool $within): string
{
    $rows = $errors = [];
    $n = 0;
    try {
        if ($within) {
            $db->exec('BEGIN');
        }
        foreach ($db->rows($query) as $row) {
            $rows[] = text($row);
            if (++$n > 12) {
                $rows[] = 'and so on';
                break;
            }
            foreach (explode('; ', sprintf($way, $n)) as $sql) {
                try {
                    $db->exec($sql);
                } catch (Exception $e) {
                    $errors[$e->getMessage()] ??= $n;
                }
            }
        }
    } catch (Exception $e) {
        $rows[] = $e->getMessage();
    }
    try {
        // Refused within no transaction, and for a deferred key.
        $db->exec('COMMIT');
    } catch (Exception $e) {
        $errors['at the end: ' . $e->getMessage()] = 1;
    }
    return implode(' ', $rows) . ($errors ? "\n      " . implode("\n      ", array_map(fn($e, $n) => "$n: $e", array_keys($errors), $errors)) : '');
}

$kinds = [
    'pdo, foreach' => fn(string $file) => new WithPdo($file, true),
    'pdo, fetch' => fn(string $file) => new WithPdo($file, false),
    'sqlite3' => fn(string $file) => new WithSqlite3($file),
];
// Each case with another extension and another kind of database.
$turn = 0;
foreach ($ways as $way => $sql) {
    echo "$way\n";
    foreach ($queries as $query) {
        foreach ([false, true] as $within) {
            $kind = array_keys($kinds)[$turn % 3];
            $where = ['file', 'wal', 'memory'][intdiv($turn, 3) % 3];
            $turn++;
            $file = "$dir/a.db";
            array_map(fn($end) => @unlink($file . $end), ['', '-wal', '-shm', '-journal']);
            $db = $kinds[$kind]($where === 'memory' ? ':memory:' : $file);
            if ($where === 'wal') {
                iterator_to_array($db->rows('PRAGMA journal_mode = WAL'));
            }
            $db->db->exec(SETUP);
            $out = loop($db, $query, $sql, $within) . "\n      " . left($db);
            $db = null;
            // Their messages differ in what is before them.
            $out = preg_replace('/SQLSTATE\[\w+\]: [^:]*: \d+ |Unable to \w+ (statement|query): /', '', $out);
            echo "   $query", $within ? ', in a transaction' : '', " ($kind, $where)\n      $out\n";
        }
    }
}

echo "several queries at once, and what is left of them\n";
$db = new Pdo\Sqlite("sqlite:$dir/b.db");
$db->exec('PRAGMA journal_mode = WAL');
$db->exec(SETUP);
$one = $db->query('SELECT id FROM t', PDO::FETCH_COLUMN, 0);
$two = $db->query('SELECT k FROM pair', PDO::FETCH_COLUMN, 0);
$three = $db->query('SELECT t.id FROM t, par WHERE par.id = t.id ORDER BY t.a DESC', PDO::FETCH_COLUMN, 0);
$other = new Pdo\Sqlite("sqlite:$dir/b.db");
$four = $other->query('SELECT a FROM t', PDO::FETCH_COLUMN, 0);
echo $one->fetch(), $two->fetch(), $three->fetch(), $four->fetch(), "\n";
foreach (['INSERT INTO seen VALUES(50), (4)', 'BEGIN', 'DELETE FROM pair', 'UPDATE t SET a = a + 10', 'ROLLBACK'] as $sql) {
    try {
        $db->exec($sql);
    } catch (PDOException $e) {
        echo $e->getMessage(), "\n";
    }
}
echo $one->fetch(), ' ', implode($one->fetchAll()), ' ', implode($two->fetchAll()), ' ', implode($three->fetchAll()), ' ', implode($four->fetchAll()), "\n";
$one = $two = $three = $four = $other = null;
$db->exec('PRAGMA journal_mode = DELETE');

echo "a statement kept, and what it counts\n";
$insert = $db->prepare('INSERT INTO seen VALUES(?)');
$update = $db->prepare('UPDATE t SET a = a + 1, b = 7 WHERE id > ?');
$n = 0;
foreach ($db->query('SELECT id FROM t') as $row) {
    $n++;
    foreach ([$insert, $update] as $statement) {
        try {
            $statement->execute([$row['id'] + 1]);
            echo $statement->rowCount(), ' ', $db->lastInsertId(), ' ', $db->query('SELECT changes()')->fetchColumn(), ', ';
        } catch (PDOException $e) {
            echo $e->errorInfo[1], ' ', $db->lastInsertId(), ', ';
            $statement->closeCursor();
        }
    }
    if ($n === 2) {
        $db->exec('CREATE TABLE another(x)');
    }
}
echo "$n rows, ", $db->inTransaction() ? 'in a transaction' : 'no transaction', "\n";
echo implode(' ', $db->query('SELECT a FROM t')->fetchAll(PDO::FETCH_COLUMN)), ' ', $db->query('PRAGMA integrity_check')->fetchColumn(), "\n";

echo "a function that writes for each row\n";
$db->createFunction('note', function (int $x) use ($db): string {
    try {
        $db->exec("INSERT INTO seen VALUES($x + 100), (4)");
        return 'noted';
    } catch (PDOException) {
        return "not $x";
    }
});
echo implode(', ', $db->query('SELECT note(id) FROM t')->fetchAll(PDO::FETCH_COLUMN)), "\n";

echo "an attached database\n";
$db->exec("ATTACH '$dir/c.db' AS c; CREATE TABLE c.t2(x UNIQUE); INSERT INTO c.t2 VALUES(1), (2), (3); CREATE TEMP TABLE t3(x UNIQUE); INSERT INTO t3 VALUES(1), (2), (3)");
foreach (['c.t2', 't3', 't'] as $table) {
    foreach (['c.t2', 't3', 'seen'] as $to) {
        $n = 0;
        foreach ($db->query("SELECT * FROM $table") as $row) {
            $n++;
            try {
                $db->exec("INSERT INTO $to VALUES(80 + $n), (80 + $n)");
            } catch (PDOException) {
            }
            $db->exec("BEGIN; INSERT INTO $to VALUES(90); ROLLBACK");
        }
        echo "$table beside $to: $n\n";
    }
}

echo "rollbacks of several databases\n";
$ways = [
    'BEGIN; INSERT INTO TO VALUES(90); ROLLBACK',
    'SAVEPOINT s; INSERT INTO TO VALUES(90); ROLLBACK TO s; RELEASE s',
    'BEGIN; SAVEPOINT s; INSERT INTO TO VALUES(90), (1); INSERT INTO TO VALUES(91); ROLLBACK TRANSACTION TO s; INSERT INTO TO VALUES(92); COMMIT',
    'BEGIN; SAVEPOINT "a b"; SELECT * FROM TO; ROLLBACK TO "a b"; INSERT INTO TO VALUES(93); COMMIT',
    'INSERT OR ROLLBACK INTO TO VALUES(94), (1)',
];
foreach ($ways as $way) {
    foreach (['main.t1', 'c.t2', 't3'] as $to) {
        $db->exec('DROP TABLE IF EXISTS main.t1; CREATE TABLE main.t1(x UNIQUE); DELETE FROM c.t2; DELETE FROM t3');
        $open = [];
        foreach (['main.t1', 'c.t2', 't3'] as $table) {
            $db->exec("INSERT INTO $table VALUES(1), (2), (3)");
        }
        foreach (['main.t1', 'c.t2', 't3'] as $table) {
            $open[$table] = $db->query("SELECT x FROM $table", PDO::FETCH_COLUMN, 0);
            $open[$table]->fetch();
        }
        foreach (explode('; ', strtr($way, ['INTO TO' => "INTO $to", 'FROM TO' => "FROM $to"])) as $sql) {
            try {
                $db->exec($sql);
            } catch (PDOException $e) {
                echo $e->errorInfo[1], ' ';
            }
        }
        echo $to;
        foreach ($open as $table => $query) {
            echo ' ', implode(',', $query->fetchAll()), '/', implode(',', $db->query("SELECT x FROM $table ORDER BY x")->fetchAll(PDO::FETCH_COLUMN));
        }
        echo ", $way\n";
        $open = $query = null;
    }
}

echo "a query that a rollback ended, in the next transaction\n";
foreach (['ROLLBACK', 'INSERT OR ROLLBACK INTO u VALUES(1)'] as $back) {
    foreach ([false, true] as $begun) {
        $db = new PDO('sqlite::memory:');
        $db->exec('CREATE TABLE t(id INTEGER PRIMARY KEY); INSERT INTO t VALUES(1), (2), (3); CREATE TABLE u(x UNIQUE); INSERT INTO u VALUES(1)');
        $begun && $db->exec('BEGIN');
        $query = $db->query('SELECT id FROM t', PDO::FETCH_COLUMN, 0);
        echo $query->fetch();
        $begun || $db->exec('BEGIN');
        $db->exec('CREATE TABLE late(x)');
        try {
            $db->exec($back);
        } catch (PDOException) {
        }
        $db->exec('BEGIN; INSERT INTO t VALUES(8)');
        for ($i = 0; $i < 2; $i++) {
            try {
                echo ' ', json_encode($query->fetch());
            } catch (PDOException $e) {
                echo ' ', $e->errorInfo[1];
            }
        }
        $db->exec('INSERT INTO t VALUES(9)');
        $db->exec('COMMIT');
        echo ' = ', implode(',', $db->query('SELECT id FROM t')->fetchAll(PDO::FETCH_COLUMN)), ", $back\n";
        $query = null;
    }
}

echo "a write that another connection's keeps out\n";
$one = new PDO("sqlite:$dir/two.db");
$one->exec('PRAGMA journal_mode = WAL; CREATE TABLE t(id INTEGER PRIMARY KEY); INSERT INTO t VALUES(1), (2), (3), (4)');
$other = new PDO("sqlite:$dir/two.db");
foreach (['INSERT INTO t VALUES(NULL)', 'INSERT OR ROLLBACK INTO t VALUES(NULL)', 'DELETE FROM t', 'CREATE TABLE more(x)'] as $sql) {
    $n = 0;
    foreach ($one->query('SELECT id FROM t WHERE id < 5') as $row) {
        if (!$n++) {
            $other->exec('INSERT INTO t VALUES(NULL)');
        }
        try {
            $one->exec($sql);
            echo 'written ';
        } catch (PDOException $e) {
            echo $e->errorInfo[1], ' ';
        }
    }
    echo "$n rows, ", $one->query('SELECT count(*) FROM t')->fetchColumn(), ", $sql\n";
}

echo "total_changes()\n";
foreach (['BEGIN; INSERT INTO t VALUES(9); ROLLBACK', 'SAVEPOINT s; INSERT INTO t VALUES(9); ROLLBACK TO s; RELEASE s', 'INSERT INTO t VALUES(9), (1)', 'INSERT OR ROLLBACK INTO t VALUES(9), (1)', 'INSERT OR FAIL INTO t VALUES(9), (1)'] as $sql) {
    $db = new PDO('sqlite::memory:');
    $db->exec('CREATE TABLE t(id UNIQUE); INSERT INTO t VALUES(1), (2), (3)');
    foreach ($db->query('SELECT id FROM t WHERE id < 9') as $row) {
        try {
            $db->exec($sql);
        } catch (PDOException) {
        }
        echo $db->query('SELECT changes() || "/" || total_changes()')->fetchColumn(), ' ';
    }
    echo "$sql\n";
}
